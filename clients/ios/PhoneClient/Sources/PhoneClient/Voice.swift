import Foundation

// A voice call on the iPhone's side (clients/phone-engine/SURFACE.md, "The platform's side"): the system's call (CallKit) and the
// audio session, each answered with the engine's calls. The engine never calls the phone; the phone calls it from these. CallKit
// and AVAudioSession themselves are the app's (App/Dilla/Voice), behind CallSystem and AudioSessionPort, so this is tested on
// fakes of both (CallTests, gate G11). Nothing here names a channel, a server or a person to the system: a call is a UUID of its
// own, and the system's call name is the app's one generic handle.

/// The engine's voice calls the platform's side makes. They block: VoiceLine makes them one at a time, off the main thread.
public protocol VoiceCalls: AnyObject, Sendable {
  /// Answers once the call's media is in, or fails. `micAllowed` false joins listen-only.
  func voiceJoin(channelId: String, micAllowed: Bool) throws
  func voiceLeave() throws
  func voiceMute(on: Bool) throws
  /// The platform's hold: while true the microphone and the speaker are closed at the media.
  func voiceInterrupted(on: Bool) throws
  /// The microphone and the speaker reopen on the current default.
  func voiceRouteChanged() throws
}

/// What the app may note of a call: a code, nothing else (App/Dilla/Diag.swift).
public enum VoiceNote: Equatable, Sendable { case joinFailed, leaveFailed, sessionFailed, interrupted, routeChanged }

/// The engine's voice calls in the order they were asked for, each after the one before it has answered, on a queue of their own:
/// a join blocks until the media is in, and nothing of the rest of the app waits behind it.
@MainActor public final class VoiceLine {
  private let voice: @MainActor () -> (any VoiceCalls)?
  private let calls = Calls()
  private var last: Task<Bool, Never>?

  /// `voice`: the running client's calls, or nil without one.
  public init(_ voice: @escaping @MainActor () -> (any VoiceCalls)?) { self.voice = voice }

  /// Makes `body` after every call asked for before it, then `then` with whether it went through (false without a client).
  @discardableResult public func send(
    _ body: @escaping @Sendable (any VoiceCalls) throws -> Void, then: @escaping @MainActor (Bool) async -> Void = { _ in }
  ) -> Task<Bool, Never> {
    let (previous, voice, calls) = (last, voice, calls)
    let task = Task { @MainActor in
      _ = await previous?.value
      var done = false
      if let client = voice() { done = (try? await calls.run { try body(client) }) != nil }
      await then(done)
      return done
    }
    last = task
    return task
  }

  /// Once every call asked for so far, and what followed each, has run.
  public func settled() async {
    while let task = last {
      _ = await task.value
      if task == last { return }
    }
  }
}

/// How a call is made: through CallKit, or, where the storefront has none (China's), by the app alone.
public enum CallRoute: Equatable, Sendable {
  case callKit, inApp

  /// `storefront`: the App Store storefront's country (ISO 3166-1 alpha-3), nil where none is known.
  public init(storefront: String?) { self = storefront == "CHN" ? .inApp : .callKit }
}

/// A CallKit action, by the call's own UUID and nothing else.
public enum CallAction: Equatable, Sendable { case start(UUID), mute(UUID, Bool), hold(UUID, Bool), end(UUID) }

/// CallKit as the controller uses it: CXCallController's requests, and CXProvider's reports. The provider's delegate answers a
/// request by calling the controller's `perform…` and `did…`.
@MainActor public protocol CallSystem: AnyObject {
  /// Asks the system for an action; it comes back through the provider's delegate once the system has taken it.
  func request(_ action: CallAction) async throws
  /// The call's media is in.
  func reportConnected(_ call: UUID)
  /// The call ended without an end action: a join that failed, or the engine's own end.
  func reportEnded(_ call: UUID, failed: Bool)
}

/// The rest of the app, told when a call starts and ends: the session keeps the engine running in the background while a call lives.
@MainActor public protocol CallLife: AnyObject {
  func callStarted()
  func callEnded() async
}

/// The audio session as the app sets it (AVAudioSession).
@MainActor public protocol AudioSessionPort: AnyObject {
  /// `.playAndRecord`, `.voiceChat`, Bluetooth allowed.
  func configureForCall() throws
  /// Without CallKit only: with CallKit the system activates the session.
  func setActive(_ on: Bool) throws
  /// The sound goes to the earpiece.
  var routeIsReceiver: Bool { get }
}

/// The audio session's side: its interruptions and route changes, and the screen's proximity sensor at the ear.
@MainActor public final class AudioSessionController {
  /// The proximity sensor on or off (UIDevice.isProximityMonitoringEnabled).
  public var proximity: @MainActor (Bool) -> Void = { _ in }
  public var note: @MainActor (VoiceNote) -> Void = { _ in }
  private let port: any AudioSessionPort
  private let line: VoiceLine
  private var live = false

  public init(port: any AudioSessionPort, line: VoiceLine) { (self.port, self.line) = (port, line) }

  /// An `AVAudioSession.interruptionNotification`: one that began closes the media, its end opens it again on the current route.
  public func interruption(began: Bool) {
    guard live else { return }
    note(.interrupted)
    line.send { try $0.voiceInterrupted(on: began) }
    if !began { line.send { try $0.voiceRouteChanged() } }
  }

  /// An `AVAudioSession.routeChangeNotification`.
  public func routeChanged() {
    sense()
    guard live else { return }
    note(.routeChanged)
    line.send { try $0.voiceRouteChanged() }
  }

  func callBegins() {
    do { try port.configureForCall() } catch { note(.sessionFailed) }
    live = true
    sense()
  }

  func callEnds() {
    live = false
    sense()
  }

  func activate(_ on: Bool) {
    do { try port.setActive(on) } catch { note(.sessionFailed) }
  }

  private func sense() { proximity(live && port.routeIsReceiver) }
}

/// The system's call: Join asks CallKit for a start, and the engine joins once the system has activated the audio session (the audio
/// unit starts only then); CallKit's mute, hold and end are the engine's. Without CallKit (`CallRoute.inApp`) the app activates
/// the session itself and the same calls follow. One call at a time.
@MainActor public final class CallKitController {
  public var note: @MainActor (VoiceNote) -> Void = { _ in }
  public let route: CallRoute
  private let system: any CallSystem
  private let audio: AudioSessionController
  private let line: VoiceLine
  private weak var life: (any CallLife)?
  private let microphone: @MainActor () async -> Bool

  private struct Call {
    let id: UUID
    let channelId: String
    let micAllowed: Bool
    var joining = false
    var joined = false
  }
  private var call: Call?

  /// `microphone`: whether the microphone may be used, asked at the first join (AVAudioApplication.requestRecordPermission).
  public init(
    route: CallRoute, system: any CallSystem, audio: AudioSessionController, line: VoiceLine, life: any CallLife,
    microphone: @escaping @MainActor () async -> Bool
  ) {
    (self.route, self.system, self.audio, self.line, self.life, self.microphone) = (route, system, audio, line, life, microphone)
  }

  /// Whether a call lives: starting, joined, or held.
  public var isLive: Bool { call != nil }

  // MARK: The app's buttons

  /// Join: a refused microphone joins listen-only.
  public func join(channelId: String) async {
    guard call == nil else { return }
    let micAllowed = await microphone()
    guard call == nil else { return }
    let id = UUID()
    call = Call(id: id, channelId: channelId, micAllowed: micAllowed)
    life?.callStarted()
    audio.callBegins()
    switch route {
    case .callKit:
      do { try await system.request(.start(id)) } catch { await finish(failed: true, report: false) }
    case .inApp:
      audio.activate(true)
      joinNow()
    }
  }

  /// The app's mute: through CallKit, so its mute and the app's show the same.
  public func setMuted(_ on: Bool) async {
    guard let call else { return }
    switch route {
    case .callKit:
      do { try await system.request(.mute(call.id, on)) } catch { performMute(on) }
    case .inApp: performMute(on)
    }
  }

  /// Leave: through CallKit, as the system's own end.
  public func leave() async {
    guard let call else { return }
    switch route {
    case .callKit:
      do { try await system.request(.end(call.id)) } catch { performEnd() }
    case .inApp: performEnd()
    }
  }

  /// The engine ended the call itself (the room's `end`): the system is told, and nothing is asked of the engine.
  public func engineEnded() async { await finish(failed: false, report: true) }

  // MARK: CXProviderDelegate

  /// CXStartCallAction: fulfilled (true) when it is this call's.
  public func performStart(_ id: UUID) -> Bool { call?.id == id }

  /// provider(_:didActivate:): the first activation joins; a later one opens the media again on the current route.
  public func didActivate() {
    guard let current = call else { return }
    if current.joined {
      line.send { try $0.voiceInterrupted(on: false) }
      line.send { try $0.voiceRouteChanged() }
    } else if !current.joining {
      joinNow()
    }
  }

  /// provider(_:didDeactivate:): the media closes with the session.
  public func didDeactivate() {
    guard call?.joined == true else { return }
    line.send { try $0.voiceInterrupted(on: true) }
  }

  /// CXSetMutedCallAction.
  public func performMute(_ on: Bool) {
    guard call != nil else { return }
    line.send { try $0.voiceMute(on: on) }
  }

  /// CXSetHeldCallAction: the engine's hold; its end opens the media again on the current route.
  public func performHold(_ on: Bool) {
    guard call != nil else { return }
    line.send { try $0.voiceInterrupted(on: on) }
    if !on { line.send { try $0.voiceRouteChanged() } }
  }

  /// CXEndCallAction.
  public func performEnd() {
    guard call != nil else { return }
    line.send({ try $0.voiceLeave() }) { [weak self] done in
      if !done { self?.note(.leaveFailed) }
      await self?.finish(failed: false, report: false)
    }
  }

  /// providerDidReset: every call is gone from the system; the engine leaves too.
  public func providerReset() { performEnd() }

  // MARK: Within

  private func joinNow() {
    guard let current = call else { return }
    call?.joining = true
    let (id, channelId, micAllowed) = (current.id, current.channelId, current.micAllowed)
    line.send({ try $0.voiceJoin(channelId: channelId, micAllowed: micAllowed) }) { [weak self] done in
      guard let self, self.call?.id == id else { return }
      if done {
        self.call?.joined = true
        if self.route == .callKit { self.system.reportConnected(id) }
      } else {
        self.note(.joinFailed)
        await self.finish(failed: true, report: true)
      }
    }
  }

  private func finish(failed: Bool, report: Bool) async {
    guard let ended = call else { return }
    call = nil
    if route == .callKit, report { system.reportEnded(ended.id, failed: failed) }
    if route == .inApp { audio.activate(false) }
    audio.callEnds()
    await life?.callEnded()
  }
}
