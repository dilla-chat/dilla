import Foundation
import ScreenModels

// A voice call on the iPhone's side (clients/phone-engine/SURFACE.md, "The platform's side"): the system's call (CallKit) and the
// audio session, each answered with the engine's calls. The engine never calls the phone; the phone calls it from these. CallKit
// and AVAudioSession themselves are the app's (App/Dilla/Voice), behind CallSystem and AudioSessionPort, so this is tested on
// fakes of both (CallTests, gate G11). Nothing here names a channel, a server or a person to the system: a call is a UUID of its
// own, and the system's call name is the app's one generic handle.

/// The engine's voice calls the platform's side makes. They block: VoiceLine makes them off the main thread.
public protocol VoiceCalls: AnyObject, Sendable {
  /// Answers once the call's media is in, or fails. `micAllowed` false joins listen-only.
  func voiceJoin(channelId: String, micAllowed: Bool) throws
  /// Ends a join still under way at once, as well as a call that runs.
  func voiceLeave() throws
  func voiceMute(on: Bool) throws
  /// The platform's hold: while true the microphone and the speaker are closed at the media.
  func voiceInterrupted(on: Bool) throws
  /// The microphone and the speaker reopen on the current default.
  func voiceRouteChanged() throws
  /// A deafened person is muted too. A moderator's deafen is not lifted by it.
  func voiceDeafen(on: Bool) throws
  /// The channel before joining it; sends nothing.
  func voicePreview(channelId: String) throws -> VoicePreviewView
  /// The room while a call joins, runs or has just ended; nil with no call. Cheap.
  func voiceRoom() -> RoomView?
  /// For this person alone: 0 to 200 %.
  func voicePersonVolume(personId: String, percent: UInt32) throws
  func voiceMuteForMe(personId: String, on: Bool) throws
}

/// What the app may note of a call: a code, nothing else (App/Dilla/Diag.swift).
public enum VoiceNote: Equatable, Sendable { case startRefused, joinFailed, leaveFailed, muteFailed, sessionFailed, interrupted, routeChanged }

/// The engine's voice calls in the order they were asked for, each after the one before it has answered, on a queue of their own:
/// a join blocks until the media is in, and nothing of the rest of the app waits behind it. A leave does not wait (`sendNow`).
@MainActor public final class VoiceLine {
  private let voice: @MainActor () -> (any VoiceCalls)?
  private let calls = Calls()
  /// For a call that may not wait behind a join: its own queue.
  private let urgent = Calls()
  private var last: Task<Bool, Never>?
  /// The urgent call asked for last: urgent ones keep their order among themselves.
  private var lastUrgent: Task<Bool, Never>?

  /// `voice`: the running client's calls, or nil without one.
  public init(_ voice: @escaping @MainActor () -> (any VoiceCalls)?) { self.voice = voice }

  /// Makes `body` after every call asked for before it, then `then` with whether it went through (false without a client).
  /// `while`: asked on the main actor just before `body` would run; false leaves out `body` and `then` both.
  @discardableResult public func send(
    _ body: @escaping @Sendable (any VoiceCalls) throws -> Void, then: @escaping @MainActor (Bool) async -> Void = { _ in },
    while live: (@MainActor @Sendable () -> Bool)? = nil
  ) -> Task<Bool, Never> {
    let (previous, voice, calls) = (last, voice, calls)
    let task = Task { @MainActor in
      _ = await previous?.value
      if let live, !live() { return false }
      return await Self.make(body, on: voice(), calls, then)
    }
    last = task
    return task
  }

  /// Makes `body` at once, beside a call under way, after the urgent ones asked before it; what is asked after it waits for it too.
  @discardableResult public func sendNow(
    _ body: @escaping @Sendable (any VoiceCalls) throws -> Void, then: @escaping @MainActor (Bool) async -> Void = { _ in }
  ) -> Task<Bool, Never> {
    let (previous, before, voice, urgent) = (last, lastUrgent, voice, urgent)
    let task = Task { @MainActor in
      _ = await before?.value
      return await Self.make(body, on: voice(), urgent, then)
    }
    lastUrgent = task
    last = Task { @MainActor in
      _ = await previous?.value
      return await task.value
    }
    return task
  }

  private static func make(
    _ body: @escaping @Sendable (any VoiceCalls) throws -> Void, on client: (any VoiceCalls)?, _ calls: Calls,
    _ then: @MainActor (Bool) async -> Void
  ) async -> Bool {
    var done = false
    if let client { done = (try? await calls.run { try body(client) }) != nil }
    await then(done)
    return done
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

/// The last storefront known, remembered so a call is routed at once and offline: only whether it was China's, never cleared by
/// a storefront that is not known.
public struct StorefrontRoute {
  private static let key = "voice.storefrontHasNoCallKit"
  private static let knownKey = "voice.storefrontKnown"
  private let remembered: any Remembers

  public init(_ remembered: any Remembers) { self.remembered = remembered }

  public var route: CallRoute { remembered.bool(forKey: Self.key) ? .inApp : .callKit }
  /// Whether StoreKit ever named a storefront: before that, `route` is CallKit's only for want of one.
  public var known: Bool { remembered.bool(forKey: Self.knownKey) }

  /// A storefront's country, as StoreKit gives it; nil (none known, offline) changes nothing.
  public func remember(_ storefront: String?) {
    guard let storefront else { return }
    remembered.set(CallRoute(storefront: storefront) == .inApp, forKey: Self.key)
    remembered.set(true, forKey: Self.knownKey)
  }
}

/// The wait for the storefront's first answer, before the first call picks its route: none while one is known, and no longer
/// than `bound` seconds (StoreKit offline answers late or never), after which the call goes by what is remembered.
@MainActor public final class FirstAnswer {
  public static let bound = 2.0
  private let known: @MainActor () -> Bool
  private let later: @MainActor (Double) async -> Void
  private var isAnswered = false
  private var waiting: [CheckedContinuation<Void, Never>] = []

  public init(known: @escaping @MainActor () -> Bool, later: @escaping @MainActor (Double) async -> Void = { try? await Task.sleep(for: .seconds($0)) }) {
    (self.known, self.later) = (known, later)
  }

  /// StoreKit answered, with a storefront or none: every wait ends.
  public func answered() {
    isAnswered = true
    release()
  }

  public func wait() async {
    guard !isAnswered, !known() else { return }
    let bound = Task { [weak self, later] in
      await later(Self.bound)
      self?.release()
    }
    await withCheckedContinuation { waiting.append($0) }
    bound.cancel()
  }

  private func release() {
    let ready = waiting
    waiting = []
    ready.forEach { $0.resume() }
  }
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
  /// The call ended without an end action the system took: a join that failed, an end it refused, the engine's own end.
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
  /// The sound goes to the speaker.
  var routeIsSpeaker: Bool { get }
  /// The speaker over the route the system picked, or that route again (overrideOutputAudioPort).
  func setSpeaker(_ on: Bool) throws
}

/// Why the route changed, as `AVAudioSession.routeChangeNotification` says: a headset in, a headset out, the system's own reset of
/// the route (a category set, a wake from sleep), or anything else (an override, a way picked in the system's picker or Control
/// Center, a new configuration).
public enum RouteChange: Sendable { case newDevice, deviceGone, reset, other }

/// The audio session's side: its notifications, handed to the call (CallKitController), and the screen's proximity sensor at the ear.
@MainActor public final class AudioSessionController {
  /// The proximity sensor on or off (UIDevice.isProximityMonitoringEnabled).
  public var proximity: @MainActor (Bool) -> Void = { _ in }
  public var note: @MainActor (VoiceNote) -> Void = { _ in }
  var interrupted: @MainActor (_ began: Bool, _ shouldResume: Bool) -> Void = { _, _ in }
  var rerouted: @MainActor () -> Void = {}
  /// Each route change, a call or none: the room's Outputs sheet shows where the sound goes now.
  public var routesChanged: @MainActor () -> Void = {}
  private let port: any AudioSessionPort
  private var live = false
  /// The person chose the speaker in this call: the system's activation and its own route changes drop it, and it is asked again.
  private var speaker = false

  public init(port: any AudioSessionPort) { self.port = port }

  /// An `AVAudioSession.interruptionNotification`. One that began because the app was suspended (`.appWasSuspended`) never ends
  /// with a notification, and holds nothing. An end without `.shouldResume` leaves the call held until the app is in sight again.
  public func interruption(began: Bool, shouldResume: Bool = true, appWasSuspended: Bool = false) {
    guard live, !(began && appWasSuspended) else { return }
    note(.interrupted)
    interrupted(began, shouldResume)
  }

  /// An `AVAudioSession.routeChangeNotification`. A headset put in is the person's choice over the speaker; a headset taken out
  /// leaves the sound where the system puts it. Only the system's own reset drops the speaker the person picked: a way picked
  /// outside the sheet (Control Center, the system's picker) is theirs too, and stays, the speaker or not, over later resets.
  public func routeChanged(_ why: RouteChange = .other) {
    if why == .newDevice { speaker = false }
    if why == .other { speaker = live && port.routeIsSpeaker }
    if why == .reset { keepSpeaker() }
    sense()
    routesChanged()
    guard live else { return }
    note(.routeChanged)
    rerouted()
  }

  /// The person picked where the sound goes: the speaker (`true`), or anything else.
  public func chose(speaker: Bool) { self.speaker = live && speaker }

  /// The session is active again (CallKit's activation, or the app's own): the speaker chosen is asked for again.
  func activated() { keepSpeaker() }

  private func keepSpeaker() {
    guard live, speaker, !port.routeIsSpeaker else { return }
    do { try port.setSpeaker(true) } catch { note(.sessionFailed) }
  }

  func callBegins() {
    do { try port.configureForCall() } catch { note(.sessionFailed) }
    live = true
    sense()
  }

  func callEnds() {
    (live, speaker) = (false, false)
    sense()
  }

  /// Whether the session is as asked: false where the system refused it.
  @discardableResult func activate(_ on: Bool) -> Bool {
    do { try port.setActive(on) } catch {
      note(.sessionFailed)
      return false
    }
    if on { activated() }
    return true
  }

  private func sense() { proximity(live && port.routeIsReceiver) }
}

/// The system's call: Join asks CallKit for a start, and the engine joins once the system has activated the audio session (the audio
/// unit starts only then); CallKit's mute, hold and end are the engine's. Without CallKit (`CallRoute.inApp`) the app activates
/// the session itself and the same calls follow. One call at a time.
/// Where the sound goes, the phone's own (AVAudioSession): never the engine's.
@MainActor public protocol AudioRoutes: AnyObject {
  /// The kind in use, for the dock.
  var current: OutputKind { get }
  /// What the sound can go to now, the one in use marked; `more`: the system's picker has others.
  func outputs() -> OutputState
  func choose(_ id: String)
  /// The system's own picker (AVRoutePickerView); false where it could not be opened.
  func more() -> Bool
}

/// The call as the pages drive it: CallKitController, and the tests' own.
@MainActor public protocol PhoneCall: AnyObject {
  var isLive: Bool { get }
  func join(channelId: String) async
  func setMuted(_ on: Bool) async
  /// Returns once the engine has taken it, as setMuted does.
  func setDeafened(_ on: Bool) async
  func leave() async
  func engineEnded() async
  func engineMuted(_ on: Bool) async
  /// Told of a mute the system performed of its own (the lock screen), not one the app asked for.
  var systemMuted: (@MainActor (Bool) -> Void)? { get set }
}

extension CallKitController: PhoneCall {}

@MainActor public final class CallKitController {
  public var note: @MainActor (VoiceNote) -> Void = { _ in }
  /// Lets seconds pass: a test has a clock of its own.
  public var later: @MainActor (Double) async -> Void = { try? await Task.sleep(for: .seconds($0)) }
  /// The route calls are made by from now on: told once no call lives (the app lets CallKit's provider go without it).
  public var routeTaken: @MainActor (CallRoute) -> Void = { _ in }
  /// How the next call is made (`use`).
  public private(set) var route: CallRoute
  private let system: any CallSystem
  private let audio: AudioSessionController
  private let line: VoiceLine
  private weak var life: (any CallLife)?
  private let microphone: @MainActor () async -> Bool

  /// Why the media is closed while the call goes on: each its own, so the end of one leaves the others.
  private enum Pause: Hashable { case hold, deactivated, interruption }

  private struct Call {
    let id: UUID
    var channelId: String
    let micAllowed: Bool
    var joining = false
    var joined = false
    /// A leave was asked for: nothing the join answers after it counts.
    var ending = false
    var pauses: Set<Pause> = []
    /// The mute CallKit is asked for to put back what the engine did not take: it is not put back in turn.
    var restoring: Bool?
    /// What CallKit shows: muted or not.
    var shownMuted = false
    /// The mute CallKit is asked for to show the engine's (a moderator's mute, a deafen): the engine is not told it again.
    var showing: Bool?
    /// The engine's latest, also what came while `showing` was on its way: shown once that is done.
    var wanted: Bool?
    /// The room the engine was last sent to (the join, or a move about to run): a move there is left out.
    var sentChannel: String?
    /// A refused unmute waits to be asked once more: the views that come meanwhile ask nothing of their own.
    var retrying = false
    /// The unmute was refused twice: not asked again until the engine mutes once more.
    var unmuteRefused = false
  }
  private var call: Call?
  private var nextRoute: CallRoute?
  /// The app's mutes CallKit was asked for and has not performed yet, in order: a request can be answered before its action comes.
  /// A performed mute that is none of them is the system's own (the lock screen, a headset's button).
  private var mutesAsked = 0
  private var mutesOnTheirWay: [(number: Int, on: Bool)] = []
  private var waitingForMutes: [(number: Int, go: CheckedContinuation<Void, Never>)] = []
  /// A mute the system performed of its own: the dock drops a press it was waiting to show (Session).
  public var systemMuted: (@MainActor (Bool) -> Void)?
  /// The room pressed last, while the microphone is asked for: the call goes there.
  private var pressed: String?

  /// `microphone`: whether the microphone may be used, asked at the join (AVAudioApplication.requestRecordPermission).
  public init(
    route: CallRoute, system: any CallSystem, audio: AudioSessionController, line: VoiceLine, life: any CallLife,
    microphone: @escaping @MainActor () async -> Bool
  ) {
    (self.route, self.system, self.audio, self.line, self.life, self.microphone) = (route, system, audio, line, life, microphone)
    audio.interrupted = { [weak self] began, shouldResume in self?.interruption(began: began, shouldResume: shouldResume) }
    audio.rerouted = { [weak self] in self?.routeChanged() }
  }

  /// Whether a call lives: starting, joined, or held.
  public var isLive: Bool { call != nil }

  /// Waited for before a call picks its route: the first storefront's answer, for a while (FirstAnswer). Nothing by default.
  public var routeReady: @MainActor () async -> Void = {}

  /// How calls are made from the next one on (the storefront changed): a call that lives ends as it began.
  public func use(_ route: CallRoute) {
    guard call == nil else { nextRoute = route; return }
    self.route = route
    routeTaken(route)
  }

  // MARK: The app's buttons

  /// Join: a refused microphone joins listen-only. In a call already, the engine moves to the other channel (it leaves the first
  /// itself) and the system's call stays the same. The room pressed last wins: one pressed before the join is sent takes its
  /// place, one pressed while it is under way moves the engine there after it, and of several only the last.
  public func join(channelId: String) async {
    if let current = call {
      guard !current.ending, current.channelId != channelId else { return }
      call?.channelId = channelId
      guard current.joined || current.joining else { return }
      let micAllowed = current.micAllowed
      // A move waits behind the join and the moves before it: it is left out once its call is over or ending, so the engine is never
      // sent into a room without the system's call. One that reached the engine all the same is left again, whatever call came
      // since, and before anything asked after it runs (the next call's join waits for this): a leave can land before the engine
      // begins the move, and the move then ends in the room.
      let live: @MainActor @Sendable () -> Bool = { [weak self] in self?.call.map { $0.id == current.id && !$0.ending } ?? false }
      line.send(
        { try $0.voiceJoin(channelId: channelId, micAllowed: micAllowed) },
        then: { [weak self] done in
          guard let self else { return }
          guard live() else {
            guard done else { return }
            _ = await self.line.sendNow { try $0.voiceLeave() }.value
            // The hold the next call told is that call's: a leave between ends it with the call the engine was in, so it is told again.
            if let next = self.call, next.id != current.id, next.joining || next.joined {
              let held = !next.pauses.isEmpty
              _ = await self.line.sendNow { try $0.voiceInterrupted(on: held) }.value
            }
            return
          }
          guard !done else { return }
          self.note(.joinFailed)
          self.end(report: true)
        },
        // A later room pressed meanwhile takes this one's place: only the last pressed is joined.
        while: { [weak self] in
          guard let self, live(), self.call?.channelId == channelId, self.call?.sentChannel != channelId else { return false }
          self.call?.sentChannel = channelId
          return true
        })
      return
    }
    guard pressed == nil else {
      pressed = channelId
      return
    }
    pressed = channelId
    let micAllowed = await microphone()
    // The route the call goes by, CallKit's or the app's, as the storefront says once it is known (M6).
    await routeReady()
    let channelId = pressed ?? channelId
    pressed = nil
    guard call == nil else { return }
    let id = UUID()
    call = Call(id: id, channelId: channelId, micAllowed: micAllowed)
    life?.callStarted()
    audio.callBegins()
    switch route {
    case .callKit:
      do { try await system.request(.start(id)) } catch {
        note(.startRefused)
        // Whatever the engine was left in before (a move it finished late) goes with the call that did not start.
        _ = await line.sendNow { try $0.voiceLeave() }.value
        await finish(failed: true, report: false)
      }
    case .inApp:
      // A session the system will not give (a carrier call holds it): the call starts held, and lifts once it activates.
      if !audio.activate(true) { call?.pauses.insert(.interruption) }
      joinNow()
    }
  }

  /// The app's mute: through CallKit, so its mute and the app's show the same. Where CallKit refuses, a mute still closes the
  /// microphone (the room's dock shows the engine's state), and an unmute does nothing.
  /// Returns once the engine has taken what it asked (or refused it): a room read after this shows the engine's answer.
  public func setMuted(_ on: Bool) async {
    guard let call else { return }
    switch route {
    case .callKit:
      mutesAsked += 1
      let mine = mutesAsked
      mutesOnTheirWay.append((mine, on))
      do {
        try await system.request(.mute(call.id, on))
        // Taken: its action may still be on its way (CallKit's round trip). The engine hears it before this returns.
        if mutesOnTheirWay.contains(where: { $0.number == mine }), self.call?.id == call.id {
          // Bounded: CallKit may never deliver an action (one equal to what it shows); the presses after this one still go.
          let bound = Task { [weak self] in
            guard let bound = self?.muteActionBound else { return }
            await self?.later(bound)
            guard !Task.isCancelled else { return }
            self?.tookMute(mine)
          }
          await withCheckedContinuation { waitingForMutes.append((mine, $0)) }
          bound.cancel()
        }
      } catch {
        tookMute(mine)
        note(.muteFailed)
        if on { mute(true) }
      }
    case .inApp: mute(on)
    }
    await line.settled()
  }

  /// The person's deafen: CallKit has none of its own; the lock screen shows it as muted (`engineMuted`).
  public func setDeafened(_ on: Bool) async {
    guard let current = call, !current.ending else { return }
    _ = await line.send { try $0.voiceDeafen(on: on) }.value
  }

  /// What the engine says of the microphone (any but on, or deafened): CallKit is asked to show the same, and the engine is not
  /// told it again, so a moderator's mute lifted leaves the person's own switch as it was.
  public func engineMuted(_ on: Bool) async {
    guard route == .callKit, call?.joined == true else { return }
    call?.wanted = on
    if on { call?.unmuteRefused = false }
    await show()
  }

  /// The engine's latest on the lock screen, one request at a time. A refused mute is not asked again as it was, so a system that
  /// refuses is not asked in a loop. A refused unmute is asked once more a while later (`retried`): a lock screen left muted while
  /// the engine is live says less than is true. Once per refusal, whatever views come (`retrying`, `unmuteRefused`).
  private func show(refused: Bool? = nil, retried: Bool = false) async {
    guard let current = call, !current.ending, current.restoring == nil, current.showing == nil, !current.retrying,
      let on = current.wanted, current.shownMuted != on, on != refused, on || !current.unmuteRefused
    else { return }
    call?.showing = on
    do { try await system.request(.mute(current.id, on)) } catch {
      guard call?.id == current.id else { return }
      call?.showing = nil
      if !on, !retried {
        call?.retrying = true
        await later(Self.retryAfter)
        guard call?.id == current.id else { return }
        call?.retrying = false
        return await show(retried: true)
      }
      if !on { call?.unmuteRefused = true }
      await show(refused: on, retried: retried)
    }
  }

  /// Seconds before a refused unmute is asked once more.
  static let retryAfter = 2.0
  /// Seconds the app's mute waits for CallKit's action before it counts as taken (a test holding the action longer raises it).
  public var muteActionBound = 3.0

  /// Leave: through CallKit, as the system's own end. Where CallKit refuses, the engine leaves and the system is told the call ended.
  public func leave() async {
    guard let call else { return }
    switch route {
    case .callKit:
      do { try await system.request(.end(call.id)) } catch { end(report: true) }
    case .inApp: end(report: false)
    }
  }

  /// The engine ended the call itself (the room's `end`): the system is told, and nothing is asked of the engine.
  public func engineEnded() async { await finish(failed: false, report: true) }

  /// The app is in sight again: an interruption that ended without `.shouldResume` is over now.
  public func foreground() { resume() }

  // MARK: CXProviderDelegate

  /// CXStartCallAction: fulfilled (true) when it is this call's.
  public func performStart(_ id: UUID) -> Bool { call?.id == id }

  /// provider(_:didActivate:): the first activation joins; a later one opens the media again on the current route.
  public func didActivate() {
    guard let current = call else { return }
    audio.activated()
    if !current.joined, !current.joining { joinNow() }
    // The system's activation also ends an interruption that never said it ended (Siri on a locked phone).
    pause(.interruption, false)
    pause(.deactivated, false)
  }

  /// provider(_:didDeactivate:): the media closes with the session, also while the join is under way.
  public func didDeactivate() { pause(.deactivated, true) }

  /// CXSetMutedCallAction, answered with whether it was this call's (fulfil) or an earlier one's (fail).
  public func performMute(_ id: UUID, _ on: Bool) -> Bool {
    guard let current = call, current.id == id else { return false }
    call?.shownMuted = on
    // The engine's own, come back: nothing to tell it. Any other is the person's, and the engine's stays awaited, even behind theirs.
    if current.showing == on {
      call?.showing = nil
      // What the engine said while this was on its way.
      Task { await show() }
      return true
    }
    // The person's: the engine takes it, and says so in its next view.
    call?.wanted = on
    mute(on)
    // The app's own, in the order asked (CallKit performs them so), or the system's.
    if let first = mutesOnTheirWay.first, first.on == on { tookMute(first.number) } else { systemMuted?(on) }
    return true
  }

  /// The app's mute `number` performed, refused, or the call gone (nil: all of them): what waited for it goes on.
  private func tookMute(_ number: Int?) {
    let done = number ?? mutesAsked
    mutesOnTheirWay.removeAll { $0.number <= done }
    let ready = waitingForMutes.filter { $0.number <= done }
    waitingForMutes.removeAll { $0.number <= done }
    ready.forEach { $0.go.resume() }
  }

  /// CXSetHeldCallAction: the engine's hold; its end opens the media again on the current route.
  public func performHold(_ id: UUID, _ on: Bool) -> Bool {
    guard call?.id == id else { return false }
    pause(.hold, on)
    return true
  }

  /// CXEndCallAction.
  public func performEnd(_ id: UUID) -> Bool {
    guard call?.id == id else { return false }
    end(report: false)
    return true
  }

  /// provider(_:timedOutPerforming:): CallKit gave up on an action; the engine leaves and the system is told the call ended.
  public func timedOut() { end(report: true) }

  /// A mute: where the engine does not take it, CallKit is asked for the opposite, so the lock screen never shows muted while
  /// the microphone is open.
  private func mute(_ on: Bool) {
    guard let current = call else { return }
    let restores = current.restoring == on
    if restores { call?.restoring = nil }
    let (id, route) = (current.id, route)
    line.send({ try $0.voiceMute(on: on) }) { [weak self] done in
      guard !done, let self else { return }
      self.note(.muteFailed)
      guard !restores, route == .callKit, let now = self.call, now.id == id, !now.ending else { return }
      self.call?.restoring = !on
      // A put-back CallKit refuses is forgotten: the next refused mute is put back again.
      do { try await self.system.request(.mute(id, !on)) } catch { if self.call?.id == id { self.call?.restoring = nil } }
    }
  }

  /// providerDidReset: every call is gone from the system; the engine leaves too.
  public func providerReset() { end(report: false) }

  // MARK: Within

  private func interruption(began: Bool, shouldResume: Bool) {
    if began { pause(.interruption, true) } else if shouldResume { resume() }
  }

  /// The interruption is over. Without CallKit nothing activates the session again but the app: where it will not, the call stays
  /// held, and it is tried once more a while later (`retried`); the app in sight again tries anew.
  private func resume(retried: Bool = false) {
    guard let current = call, current.pauses.contains(.interruption) else { return }
    if route == .inApp, !audio.activate(true) {
      guard !retried else { return }
      Task { [weak self] in
        guard let self else { return }
        await self.later(Self.retryAfter)
        if self.call?.id == current.id { self.resume(retried: true) }
      }
      return
    }
    pause(.interruption, false)
  }

  private func routeChanged() {
    guard let current = call, current.joined, current.pauses.isEmpty, !current.ending else { return }
    line.send { try $0.voiceRouteChanged() }
  }

  /// One reason of a pause on or off; the engine hears when the media closes (the first) or opens (the last), once joined.
  private func pause(_ reason: Pause, _ on: Bool) {
    guard var current = call else { return }
    let was = !current.pauses.isEmpty
    if on { current.pauses.insert(reason) } else { current.pauses.remove(reason) }
    call = current
    let now = !current.pauses.isEmpty
    guard current.joined || current.joining, !current.ending, now != was else { return }
    // At once, beside a join or a move under way: the engine holds the call it is starting or moving (the shared sequence cases).
    line.sendNow { try $0.voiceInterrupted(on: now) }
    if !now, current.joined { line.send { try $0.voiceRouteChanged() } }
  }

  private func joinNow() {
    guard let current = call else { return }
    call?.joining = true
    let (id, channelId, micAllowed, held) = (current.id, current.channelId, current.micAllowed, !current.pauses.isEmpty)
    // First whether it is held, "no" included: a hold the engine kept from between two calls is the next call's otherwise. On the
    // urgent queue, where a hold told during the join follows it in order; the join waits for it.
    line.sendNow { try $0.voiceInterrupted(on: held) }
    call?.sentChannel = channelId
    let live: @MainActor @Sendable () -> Bool = { [weak self] in self?.call.map { $0.id == id && !$0.ending } ?? false }
    line.send({ try $0.voiceJoin(channelId: channelId, micAllowed: micAllowed) }, then: { [weak self] done in
      // A leave asked for while the join was under way ends the call: nothing the join answers counts, and a join the engine took
      // up after the leave (its ticket is its own) is left again, awaited, so what follows finds it left.
      guard let self else { return }
      guard live(), self.call != nil else {
        guard done else { return }
        _ = await self.line.sendNow { try $0.voiceLeave() }.value
        // The hold the next call told is that call's: the leave ended it with this one, so it is told again (as after a late move).
        if let next = self.call, next.id != id, next.joining || next.joined {
          let held = !next.pauses.isEmpty
          _ = await self.line.sendNow { try $0.voiceInterrupted(on: held) }.value
        }
        return
      }
      guard done else {
        self.note(.joinFailed)
        // The engine is asked to leave before the system hears the call ended: a join it refused may leave a call of its running.
        self.call?.ending = true
        _ = await self.line.sendNow { try $0.voiceLeave() }.value
        await self.finish(failed: true, report: true)
        return
      }
      self.call?.joined = true
      if self.route == .callKit { self.system.reportConnected(id) }
      // Listen-only: CallKit shows muted, as the dock does.
      if !micAllowed, self.route == .callKit {
        self.call?.restoring = true
        // Refused, nothing waits for it: the lock screen shows the engine's from then on.
        do { try await self.system.request(.mute(id, true)) } catch { if self.call?.id == id { self.call?.restoring = nil } }
      }
    },
    // A leave that landed before the engine is asked: the join is never asked.
    while: live)
  }

  /// The engine leaves at once, beside a join still under way (the engine ends that join), and the call is over.
  private func end(report: Bool) {
    guard let current = call, !current.ending else { return }
    call?.ending = true
    let id = current.id
    line.sendNow({ try $0.voiceLeave() }) { [weak self] done in
      guard let self, self.call?.id == id else { return }
      if !done { self.note(.leaveFailed) }
      await self.finish(failed: false, report: report)
    }
  }

  private func finish(failed: Bool, report: Bool) async {
    guard let ended = call else { return }
    call = nil
    tookMute(nil)
    if route == .callKit, report { system.reportEnded(ended.id, failed: failed) }
    if route == .inApp { audio.activate(false) }
    audio.callEnds()
    if let nextRoute {
      (route, self.nextRoute) = (nextRoute, nil)
      routeTaken(route)
    }
    await life?.callEnded()
  }
}
