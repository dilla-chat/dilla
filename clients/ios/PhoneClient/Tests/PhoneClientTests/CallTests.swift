import Foundation
import PhoneClient
import Testing

/// Gate G11 (the phone voice plan): the system's call (CallKit) and the audio session reach the engine as SURFACE.md's "The
/// platform's side" says, through fakes of both. The engine's calls are counted by a fake too: no network, no audio.
@MainActor @Suite struct CallTests {
  let channel = String(repeating: "c", count: 32)

  /// One call's world: the engine, the system's call, the audio session, the microphone's answer and the rest of the app.
  @MainActor final class World {
    let voice = FakeVoice()
    let system = FakeSystem()
    let port = FakePort()
    let life = FakeLife()
    var proximity: [Bool] = []
    let line: VoiceLine
    let audio: AudioSessionController
    let calls: CallKitController

    init(route: CallRoute = .callKit, microphone: Bool = true) {
      let voice = voice
      line = VoiceLine { voice }
      audio = AudioSessionController(port: port, line: line)
      calls = CallKitController(route: route, system: system, audio: audio, line: line, life: life, microphone: { microphone })
      audio.proximity = { [unowned self] in proximity.append($0) }
      system.controller = calls
    }

    /// Lets every engine call asked for so far run.
    func settled() async { await line.settled() }
  }

  // MARK: The system's call

  /// CXStartCallAction is asked for and fulfilled, and the engine joins only once the system activated the audio session.
  @Test func theAudioStartsOnlyOnceTheSystemActivatedIt() async throws {
    let w = World()
    await w.calls.join(channelId: channel)
    await w.settled()
    #expect(w.system.requests.count == 1, "a CXStartCallAction")
    #expect(w.system.fulfilled == 1, "the start is fulfilled")
    #expect(w.voice.said.isEmpty, "nothing of the engine before the activation: \(w.voice.said)")
    #expect(w.port.configured == 1, "the session set for a call before the start")
    w.calls.didActivate()
    await w.settled()
    #expect(w.voice.said == [.join(channel, micAllowed: true)])
    #expect(w.system.connected == 1, "the system is told the call connected")
    #expect(w.life.started == 1)
  }

  /// The lock screen's mute and end (CXSetMutedCallAction, CXEndCallAction) reach voiceMute and voiceLeave; a mute in the app
  /// is asked of the system as a CXSetMutedCallAction too, so both show the same.
  @Test func theSystemsMuteAndEndReachTheEngine() async throws {
    let w = World()
    await w.running()
    w.system.perform(.mute(w.system.call!, true))
    await w.settled()
    await w.calls.setMuted(false)
    await w.settled()
    #expect(w.system.requests.last == .mute(w.system.call!, false), "the app's mute goes through the system")
    w.system.perform(.end(w.system.call!))
    await w.settled()
    #expect(w.voice.said == [.join(channel, micAllowed: true), .mute(true), .mute(false), .leave])
    #expect(w.life.ended == 1, "the rest of the app hears the call ended")
    #expect(w.system.call == nil)
  }

  /// Leave in the app is a CXEndCallAction, answered as the system's own end.
  @Test func leavingInTheAppEndsTheSystemsCall() async throws {
    let w = World()
    await w.running()
    let call = w.system.call!
    await w.calls.leave()
    await w.settled()
    #expect(w.system.requests.last == .end(call))
    #expect(w.voice.said.last == .leave)
    #expect(w.life.ended == 1)
  }

  /// provider(_:didDeactivate:) closes the media (the audio unit stops with the session), and didActivate again opens it on the
  /// current route.
  @Test func aDeactivationClosesTheMediaAndAnActivationOpensItAgain() async throws {
    let w = World()
    await w.running()
    w.calls.didDeactivate()
    await w.settled()
    #expect(w.voice.said.last == .interrupted(true), "the media closes with the session")
    w.calls.didActivate()
    await w.settled()
    #expect(w.voice.said.suffix(2) == [.interrupted(false), .routeChanged], "and opens again where the sound goes now")
    #expect(w.voice.said.filter { if case .join = $0 { true } else { false } }.count == 1, "no second join")
  }

  /// CXSetHeldCallAction is the engine's hold.
  @Test func aHoldIsTheEnginesInterruption() async throws {
    let w = World()
    await w.running()
    w.system.perform(.hold(w.system.call!, true))
    await w.settled()
    w.system.perform(.hold(w.system.call!, false))
    await w.settled()
    #expect(w.voice.said.suffix(3) == [.interrupted(true), .interrupted(false), .routeChanged])
  }

  /// A join whose media never comes ends the system's call as failed, and the rest of the app hears it ended.
  @Test func aJoinThatFailsEndsTheSystemsCall() async throws {
    let w = World()
    w.voice.refusesJoin = true
    await w.calls.join(channelId: channel)
    w.calls.didActivate()
    await w.settled()
    #expect(w.system.failed == 1, "reported ended, failed")
    #expect(w.system.call == nil)
    #expect(w.life.ended == 1)
  }

  /// A second join while a call lives asks nothing of the system.
  @Test func oneCallAtATime() async throws {
    let w = World()
    await w.running()
    await w.calls.join(channelId: channel)
    #expect(w.system.requests.count == 1)
  }

  // MARK: The microphone

  /// A refused microphone joins listen-only: voiceJoin(micAllowed: false), the rest as any call.
  @Test func aRefusedMicrophoneJoinsListenOnly() async throws {
    let w = World(microphone: false)
    await w.calls.join(channelId: channel)
    w.calls.didActivate()
    await w.settled()
    #expect(w.voice.said == [.join(channel, micAllowed: false)])
  }

  // MARK: The audio session

  /// An interruption that began (another app's call, an alarm) closes the media; its end opens it again on the current route.
  @Test func anInterruptionIsTheEnginesHold() async throws {
    let w = World()
    await w.running()
    w.audio.interruption(began: true)
    await w.settled()
    w.audio.interruption(began: false)
    await w.settled()
    #expect(w.voice.said.suffix(3) == [.interrupted(true), .interrupted(false), .routeChanged])
  }

  /// A route change (a headset in or out, Bluetooth) reopens the media where the sound goes now; without a call it asks nothing.
  @Test func aRouteChangeReopensTheMedia() async throws {
    let w = World()
    w.audio.routeChanged()
    await w.settled()
    #expect(w.voice.said.isEmpty, "no call, nothing to reopen")
    await w.running()
    w.audio.routeChanged()
    await w.settled()
    #expect(w.voice.said.last == .routeChanged)
  }

  /// The screen goes dark at the ear: proximity only on the receiver (earpiece) route, and only while a call lives.
  @Test func proximityOnlyAtTheEarDuringACall() async throws {
    let w = World()
    w.port.atTheEar = true
    await w.running()
    #expect(w.proximity.last == true)
    w.port.atTheEar = false
    w.audio.routeChanged()
    #expect(w.proximity.last == false, "the speaker: no proximity")
    w.port.atTheEar = true
    w.audio.routeChanged()
    #expect(w.proximity.last == true)
    await w.calls.leave()
    await w.settled()
    #expect(w.proximity.last == false, "the call over: no proximity")
  }

  // MARK: Without CallKit

  /// The storefront decides: in China's there is no CallKit.
  @Test func chinasStorefrontHasNoCallKit() {
    #expect(CallRoute(storefront: "CHN") == .inApp)
    #expect(CallRoute(storefront: "SWE") == .callKit)
    #expect(CallRoute(storefront: nil) == .callKit, "no storefront known: CallKit")
  }

  /// Without CallKit, Join activates the session itself and joins; mute is the app's alone; Leave leaves and lets the session go.
  @Test func withoutCallKitTheAppRunsTheSession() async throws {
    let w = World(route: .inApp)
    await w.calls.join(channelId: channel)
    await w.settled()
    #expect(w.system.requests.isEmpty, "nothing asked of CallKit")
    #expect(w.port.active == [true])
    await w.calls.setMuted(true)
    await w.settled()
    await w.calls.leave()
    await w.settled()
    #expect(w.voice.said == [.join(channel, micAllowed: true), .mute(true), .leave])
    #expect(w.port.active == [true, false])
    #expect(w.life.started == 1 && w.life.ended == 1)
  }
}

extension CallTests.World {
  /// A call that runs: joined, activated, connected.
  func running() async {
    await calls.join(channelId: String(repeating: "c", count: 32))
    calls.didActivate()
    await settled()
  }
}

// MARK: The fakes

/// The engine's voice calls, as said.
final class FakeVoice: VoiceCalls, @unchecked Sendable {
  enum Said: Equatable { case join(String, micAllowed: Bool), leave, mute(Bool), interrupted(Bool), routeChanged }
  private let lock = NSLock()
  private var all: [Said] = []
  private var refuses = false
  var said: [Said] { lock.withLock { all } }
  var refusesJoin: Bool {
    get { lock.withLock { refuses } }
    set { lock.withLock { refuses = newValue } }
  }

  private func note(_ s: Said) { lock.withLock { all.append(s) } }
  func voiceJoin(channelId: String, micAllowed: Bool) throws {
    note(.join(channelId, micAllowed: micAllowed))
    if refusesJoin { throw EngineError("E_NETWORK") }
  }
  func voiceLeave() throws { note(.leave) }
  func voiceMute(on: Bool) throws { note(.mute(on)) }
  func voiceInterrupted(on: Bool) throws { note(.interrupted(on)) }
  func voiceRouteChanged() throws { note(.routeChanged) }
}

/// CallKit as the controller sees it: a request is answered with the provider's perform call at once, as CXCallController does
/// once the system accepts it; the activation is the test's to give.
@MainActor final class FakeSystem: CallSystem {
  weak var controller: CallKitController?
  var requests: [CallAction] = []
  var fulfilled = 0, connected = 0, failed = 0
  /// The call the system holds.
  var call: UUID?

  func request(_ action: CallAction) async throws {
    requests.append(action)
    perform(action)
  }

  /// The provider's delegate, as CallKit calls it.
  func perform(_ action: CallAction) {
    guard let controller else { return }
    switch action {
    case .start(let id):
      if controller.performStart(id) { call = id; fulfilled += 1 }
    case .mute(_, let on): controller.performMute(on)
    case .hold(_, let on): controller.performHold(on)
    case .end: controller.performEnd(); call = nil
    }
  }

  func reportConnected(_ call: UUID) { connected += 1 }
  func reportEnded(_ call: UUID, failed: Bool) {
    if failed { self.failed += 1 }
    self.call = nil
  }
}

@MainActor final class FakePort: AudioSessionPort {
  var configured = 0
  var active: [Bool] = []
  var atTheEar = false
  func configureForCall() throws { configured += 1 }
  func setActive(_ on: Bool) throws { active.append(on) }
  var routeIsReceiver: Bool { atTheEar }
}

@MainActor final class FakeLife: CallLife {
  var started = 0, ended = 0
  func callStarted() { started += 1 }
  func callEnded() async { ended += 1 }
}
