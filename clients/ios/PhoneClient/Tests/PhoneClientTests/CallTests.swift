import Foundation
import PhoneClient
import StandInEngine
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
    var notes: [VoiceNote] = []
    let line: VoiceLine
    let audio: AudioSessionController
    let calls: CallKitController

    init(route: CallRoute = .callKit, microphone: Bool = true) {
      let voice = voice
      line = VoiceLine { voice }
      audio = AudioSessionController(port: port)
      calls = CallKitController(route: route, system: system, audio: audio, line: line, life: life, microphone: { microphone })
      audio.proximity = { [unowned self] in proximity.append($0) }
      calls.note = { [unowned self] in notes.append($0) }
      calls.muteActionBound = 600
      system.controller = calls
    }

    /// Lets every engine call asked for so far run, and what the controller started for itself (a mute shown after another).
    func settled() async {
      for _ in 0..<4 { await Task.yield() }
      await line.settled()
    }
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
    #expect(w.voice.said == [.interrupted(false), .join(channel, micAllowed: true)])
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
    #expect(w.voice.said == [.interrupted(false), .join(channel, micAllowed: true), .mute(true), .mute(false), .leave])
    #expect(w.life.ended == 1, "the rest of the app hears the call ended")
    #expect(w.system.ended == 0, "the system ended it itself: nothing to report")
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
    #expect(w.voice.said == [.interrupted(false), .join(channel, micAllowed: false), .mute(true)])
    #expect(w.system.requests.last == .mute(w.system.call!, true), "CallKit shows muted, as the dock does")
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

  /// Another room pressed while the first's join waits for the system: the join goes to the room pressed last, once.
  @Test func anotherRoomBeforeTheJoinGoesThereInstead() async throws {
    let w = World()
    let other = String(repeating: "d", count: 32)
    await w.calls.join(channelId: channel)
    await w.calls.join(channelId: other)
    w.calls.didActivate()
    await w.settled()
    #expect(w.voice.said.filter { if case .join = $0 { true } else { false } } == [.join(other, micAllowed: true)])
    #expect(w.system.requests.filter { if case .start = $0 { true } else { false } }.count == 1, "one system call")
  }

  /// Another room pressed while the join is under way: the engine moves there after it, as from a joined call.
  @Test func anotherRoomDuringTheJoinMovesThere() async throws {
    let w = World()
    let other = String(repeating: "d", count: 32)
    await w.calls.join(channelId: channel)
    w.calls.didActivate()
    await w.calls.join(channelId: other)
    await w.settled()
    #expect(w.voice.said.filter { if case .join = $0 { true } else { false } } == [.join(channel, micAllowed: true), .join(other, micAllowed: true)])
  }

  /// Of rooms pressed while the join is under way only the last is joined: a move waiting behind it is left out once a later room
  /// was pressed (clients/phone-core/cases/voice.json, sequence).
  @Test func ofRoomsPressedDuringTheJoinOnlyTheLastIsJoined() async throws {
    let w = World()
    let (second, third) = (String(repeating: "d", count: 32), String(repeating: "e", count: 32))
    w.voice.holdsJoin(of: channel)
    await w.calls.join(channelId: channel)
    w.calls.didActivate()
    while !w.voice.said.contains(.join(channel, micAllowed: true)) { await Task.yield() }
    await w.calls.join(channelId: second)
    await w.calls.join(channelId: third)
    w.voice.releaseJoin()
    await w.settled()
    #expect(w.voice.said.filter { if case .join = $0 { true } else { false } } == [.join(channel, micAllowed: true), .join(third, micAllowed: true)])
    #expect(w.calls.isLive)
  }

  /// A move asked for during the join never outlives the call: a leave before it runs takes it away, so the engine is never left in
  /// a room without the system's call (the re-review's C1).
  @Test func aLeaveDuringTheJoinTakesTheMoveAway() async throws {
    let w = World()
    let other = String(repeating: "d", count: 32)
    await w.calls.join(channelId: channel)
    w.calls.didActivate()
    await w.calls.join(channelId: other)
    await w.calls.leave()
    await w.settled()
    #expect(!w.voice.said.contains(.join(other, micAllowed: true)), "\(w.voice.said)")
    #expect(!w.calls.isLive)
  }

  @Test func aJoinThatFailsTakesTheMoveAway() async throws {
    let w = World()
    let other = String(repeating: "d", count: 32)
    w.voice.refusesJoin = true
    await w.calls.join(channelId: channel)
    w.calls.didActivate()
    await w.calls.join(channelId: other)
    await w.settled()
    #expect(!w.voice.said.contains(.join(other, micAllowed: true)), "\(w.voice.said)")
    #expect(!w.calls.isLive)
  }

  @Test func aLeaveTakesEveryMoveAway() async throws {
    let w = World()
    let (second, third) = (String(repeating: "d", count: 32), String(repeating: "e", count: 32))
    await w.calls.join(channelId: channel)
    w.calls.didActivate()
    await w.calls.join(channelId: second)
    await w.calls.join(channelId: third)
    await w.calls.leave()
    await w.settled()
    #expect(!w.voice.said.contains(.join(second, micAllowed: true)) && !w.voice.said.contains(.join(third, micAllowed: true)), "\(w.voice.said)")
  }

  /// The same from a joined call: two moves, then a leave.
  @Test func aLeaveTakesTheMovesOfAJoinedCallAway() async throws {
    let w = World()
    let (second, third) = (String(repeating: "d", count: 32), String(repeating: "e", count: 32))
    await w.running()
    w.voice.joinWaitsForALeave = true
    await w.calls.join(channelId: second)
    await w.calls.join(channelId: third)
    await w.calls.leave()
    await w.settled()
    #expect(!w.voice.said.contains(.join(third, micAllowed: true)), "\(w.voice.said)")
    #expect(w.voice.said.last == .leave || !w.voice.said.suffix(from: (w.voice.said.lastIndex(of: .leave) ?? 0)).contains { if case .join = $0 { true } else { false } }, "no join after the leave: \(w.voice.said)")
  }

  /// A move that the engine took just as the leave came is left again: the engine ends outside every room.
  @Test func aMoveTheEngineTookAsTheLeaveCameIsLeftAgain() async throws {
    let w = World()
    await w.running()
    w.voice.joinSucceedsAsALeaveComes = true
    let other = String(repeating: "d", count: 32)
    await w.calls.join(channelId: other)
    while !w.voice.said.contains(.join(other, micAllowed: true)) { await Task.yield() }
    await w.calls.leave()
    await w.settled()
    let said = w.voice.said, moved = try #require(said.lastIndex(of: .join(other, micAllowed: true)))
    #expect(said[moved...].contains(.leave) && said.last == .leave && said.filter { $0 == .leave }.count == 2, "\(said)")
  }

  /// A move the engine began just before the leave, and that it finishes after it, while the next call's start waits and is then
  /// refused: the engine ends outside every room (the re-review's I1).
  @Test func aLateMoveIsLeftWithTheNextCallOnItsWay() async throws {
    let w = World()
    let (moved, next) = (String(repeating: "d", count: 32), String(repeating: "e", count: 32))
    await w.running()
    w.voice.holdsJoin(of: moved)
    await w.calls.join(channelId: moved)
    while !w.voice.said.contains(.join(moved, micAllowed: true)) { await Task.yield() }
    await w.calls.leave()
    while w.calls.isLive { await Task.yield() }
    let gate = Gate()
    (w.system.startsWait, w.system.refusesStarts) = (gate, true)
    let starting = Task { await w.calls.join(channelId: next) }
    while gate.waiters == 0 { await Task.yield() }
    w.voice.releaseJoin()
    await w.line.settled()
    gate.open()
    await starting.value
    await w.settled()
    #expect(w.voice.inRoomNow == nil, "\(w.voice.said)")
    #expect(!w.calls.isLive)
  }

  /// The same, with the next call joining held: the late move's leave ends the hold with the room it ends, so the next call's hold
  /// is told again before its join.
  @Test func aLateMovesLeaveKeepsTheNextCallsHold() async throws {
    let w = World()
    let (moved, next) = (String(repeating: "d", count: 32), String(repeating: "e", count: 32))
    await w.running()
    w.voice.holdsJoin(of: moved)
    await w.calls.join(channelId: moved)
    while !w.voice.said.contains(.join(moved, micAllowed: true)) { await Task.yield() }
    await w.calls.leave()
    while w.calls.isLive { await Task.yield() }
    await w.calls.join(channelId: next)
    w.calls.didActivate()
    w.audio.interruption(began: true)
    while !w.voice.said.contains(.interrupted(true)) { await Task.yield() }
    w.voice.releaseJoin()
    await w.settled()
    let said = w.voice.said
    let left = try #require(said.lastIndex(of: .leave)), joined = try #require(said.lastIndex(of: .join(next, micAllowed: true)))
    #expect(left < joined && said[left..<joined].contains(.interrupted(true)), "\(said)")
    #expect(w.voice.inRoomNow == next)
  }

  /// Another room pressed while the microphone is being asked for: the call goes there.
  @Test func anotherRoomWhileTheMicrophoneIsAskedGoesThere() async throws {
    let gate = Gate()
    let voice = FakeVoice(), system = FakeSystem()
    let line = VoiceLine { voice }
    let calls = CallKitController(
      route: .callKit, system: system, audio: AudioSessionController(port: FakePort()), line: line, life: FakeLife(),
      microphone: { await gate.wait(); return true })
    system.controller = calls
    let other = String(repeating: "d", count: 32)
    let first = Task { await calls.join(channelId: channel) }
    while gate.waiters == 0 { await Task.yield() }
    await calls.join(channelId: other)
    gate.open()
    await first.value
    calls.didActivate()
    for _ in 0..<4 { await Task.yield() }
    await line.settled()
    #expect(voice.said.filter { if case .join = $0 { true } else { false } }.last == .join(other, micAllowed: true))
    #expect(system.requests.filter { if case .start = $0 { true } else { false } }.count == 1)
  }

  /// The speaker the person chose stays theirs: the system's activation and its own route changes (a category set, a wake)
  /// drop it, and it is asked for again. A headset put in is a choice of its own, and so is another the person picks; a call's
  /// end forgets it too.
  @Test func theSpeakerChosenIsKeptOverTheSystemsChanges() async throws {
    let w = World()
    await w.running()
    w.audio.chose(speaker: true)
    w.calls.didActivate()
    #expect(w.port.speakerAsked == [true], "after an activation")
    w.port.onSpeaker = false
    w.audio.routeChanged(.reset)
    #expect(w.port.speakerAsked == [true, true], "after the system's own change")
    w.audio.routeChanged(.reset)
    #expect(w.port.speakerAsked == [true, true], "on the speaker already: nothing asked")
    w.port.onSpeaker = false
    w.audio.routeChanged(.deviceGone)
    #expect(w.port.speakerAsked == [true, true], "a headset out goes where the system puts it")
    w.audio.routeChanged(.newDevice)
    w.audio.routeChanged(.reset)
    w.calls.didActivate()
    #expect(w.port.speakerAsked == [true, true], "a headset put in is chosen over the speaker")
  }

  /// A way the person picks outside the sheet (the system's picker, Control Center) comes as an override or a new configuration of
  /// the route: the speaker is not forced back over it (the re-review's I-a).
  @Test func aPickOutsideTheSheetIsNotUndone() async throws {
    let w = World()
    await w.running()
    w.audio.chose(speaker: true)
    w.port.onSpeaker = false
    w.audio.routeChanged(.other)
    #expect(w.port.speakerAsked.isEmpty, "the person's own pick stands")
  }

  /// A pick outside the sheet away from the speaker is the person's for good: the next activation or system reset does not put the
  /// speaker back (the re-review's M-c). One back onto the speaker from there is kept in turn.
  @Test func aPickOutsideTheSheetIsKeptOverTheSystemsChanges() async throws {
    let w = World()
    await w.running()
    w.audio.chose(speaker: true)
    w.port.onSpeaker = false
    w.audio.routeChanged(.other)
    w.calls.didActivate()
    w.audio.routeChanged(.reset)
    #expect(w.port.speakerAsked.isEmpty, "Control Center's pick stands")
    w.port.onSpeaker = true
    w.audio.routeChanged(.other)
    w.port.onSpeaker = false
    w.audio.routeChanged(.reset)
    #expect(w.port.speakerAsked == [true], "the speaker picked there is kept")
  }

  @Test func anotherOutputChosenOrTheCallsEndForgetsTheSpeaker() async throws {
    let w = World()
    await w.running()
    w.audio.chose(speaker: true)
    w.audio.chose(speaker: false)
    w.calls.didActivate()
    #expect(w.port.speakerAsked.isEmpty, "the person picked another")
    w.audio.chose(speaker: true)
    await w.calls.leave()
    await w.settled()
    await w.running()
    #expect(w.port.speakerAsked.isEmpty, "a new call starts where the system puts it")
    w.audio.routeChanged(.reset)
    #expect(w.port.speakerAsked.isEmpty)
  }

  /// Without CallKit, an interruption's end whose session will not activate again keeps the call held: it is tried once more a while
  /// later, and the app in sight again tries anew (the re-review's M-6).
  @Test func anInAppResumeThatWillNotActivateStaysHeld() async throws {
    let w = World(route: .inApp)
    var waited = 0
    w.calls.later = { _ in waited += 1 }
    await w.running()
    w.audio.interruption(began: true)
    await w.settled()
    w.port.refusesActive = true
    let asked = w.port.activationsAsked
    w.audio.interruption(began: false)
    await w.settled()
    #expect(w.voice.said.last == .interrupted(true), "still held: \(w.voice.said)")
    #expect(w.port.activationsAsked - asked == 2 && waited == 1, "tried, and once more later")
    w.port.refusesActive = false
    w.calls.foreground()
    await w.settled()
    #expect(w.voice.said.suffix(2) == [.interrupted(false), .routeChanged], "\(w.voice.said)")
  }

  /// A call without CallKit: the app's own activation keeps the speaker too.
  @Test func anInAppActivationKeepsTheSpeaker() async throws {
    let w = World(route: .inApp)
    await w.running()
    w.audio.chose(speaker: true)
    w.audio.interruption(began: true)
    w.audio.interruption(began: false)
    #expect(w.port.speakerAsked == [true])
  }

  /// Where the sound goes changes on the room's sheet whether or not a call lives: the sheet is told of each change.
  @Test func eachRouteChangeIsToldToTheRoomsSheet() {
    let w = World()
    var told = 0
    w.audio.routesChanged = { told += 1 }
    w.audio.routeChanged(.newDevice)
    w.audio.routeChanged(.reset)
    #expect(told == 2)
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
    #expect(w.voice.said == [.interrupted(false), .join(channel, micAllowed: true), .mute(true), .leave])
    #expect(w.port.active == [true, false])
    #expect(w.life.started == 1 && w.life.ended == 1)
  }

  // MARK: Ends, refusals and races

  /// providerDidReset: the system forgot every call; the engine leaves.
  @Test func aResetOfTheSystemLeaves() async throws {
    let w = World()
    await w.running()
    w.calls.providerReset()
    await w.settled()
    #expect(w.voice.said.last == .leave)
    #expect(w.life.ended == 1 && !w.calls.isLive)
  }

  /// The engine's own end (the room's `end`) is told to the system, and nothing is asked of the engine.
  @Test func theEnginesEndIsToldToTheSystem() async throws {
    let w = World()
    w.port.atTheEar = true
    await w.running()
    await w.calls.engineEnded()
    #expect(w.system.ended == 1 && w.system.failed == 0)
    #expect(w.voice.said == [.interrupted(false), .join(channel, micAllowed: true)])
    #expect(w.life.ended == 1)
    #expect(w.proximity.last == false)
  }

  /// A start the system refuses ends the call at once: the engine is asked nothing but to leave what it may still be in.
  @Test func aRefusedStartEndsTheCall() async throws {
    let w = World()
    w.system.refuses = true
    await w.calls.join(channelId: channel)
    await w.settled()
    #expect(!w.calls.isLive && w.life.started == 1 && w.life.ended == 1)
    #expect(w.voice.said == [.leave])
    #expect(w.notes.contains(.startRefused))
  }

  /// An end the system refuses: the engine leaves anyway, and the system is told the call ended, so it does not stay on screen.
  @Test func aRefusedEndStillEndsTheSystemsCall() async throws {
    let w = World()
    await w.running()
    w.system.refuses = true
    await w.calls.leave()
    await w.settled()
    #expect(w.voice.said.last == .leave)
    #expect(w.system.ended == 1 && w.system.call == nil)
    #expect(w.life.ended == 1)
  }

  /// A mute the engine does not take is put back on CallKit, once: the lock screen never shows muted with the microphone open.
  @Test func aMuteTheEngineRefusesIsPutBack() async throws {
    let w = World()
    await w.running()
    w.voice.refusesMute = true
    w.system.perform(.mute(w.system.call!, true))
    await w.settled()
    #expect(w.system.requests.filter { if case .mute = $0 { true } else { false } } == [.mute(w.system.call!, false)], "asked back, once")
    #expect(w.voice.said.suffix(2) == [.mute(true), .mute(false)])
  }

  /// Leave while the join is still under way: the engine leaves at once (beside the join, which it ends), and nothing the join
  /// answers afterwards counts: the system never hears the ended call connected.
  @Test func leavingDuringASlowJoin() async throws {
    let w = World()
    w.voice.joinWaitsForALeave = true
    await w.calls.join(channelId: channel)
    w.calls.didActivate()
    while !w.voice.said.contains(.join(channel, micAllowed: true)) { await Task.yield() }
    w.system.perform(.end(w.system.call!))
    await w.settled()
    #expect(w.voice.said.contains(.leave))
    #expect(w.voice.joinEndedByALeave, "the leave did not wait behind the join")
    #expect(w.system.connected == 0 && w.system.failed == 0)
    #expect(w.life.ended == 1 && !w.calls.isLive)
  }

  /// A join that answers "in" once a leave was already asked (the media came just before the leave): it counts for nothing, the
  /// system never hears the ended call connected, and the call ends as the leave says.
  @Test func aJoinThatAnswersAfterALeaveCountsForNothing() async throws {
    let w = World()
    w.voice.joinSucceedsAsALeaveComes = true
    await w.calls.join(channelId: channel)
    w.calls.didActivate()
    w.system.perform(.end(w.system.call!))
    await w.settled()
    #expect(w.system.connected == 0 && w.system.failed == 0)
    #expect(w.life.ended == 1 && !w.calls.isLive)
  }

  /// A deactivation while the join is under way is kept: the media closes once it is in.
  @Test func aDeactivationDuringTheJoinIsKept() async throws {
    let w = World()
    await w.calls.join(channelId: channel)
    w.calls.didActivate()
    w.calls.didDeactivate()
    await w.settled()
    // Told beside the join, in order after the join's own "not held": the engine holds the call it starts.
    let said = w.voice.said
    #expect(said.first == .interrupted(false) && said.contains(.join(channel, micAllowed: true)), "\(said)")
    #expect(said.last(where: { if case .interrupted = $0 { true } else { false } }) == .interrupted(true), "\(said)")
  }

  /// A hold and an interruption are apart: the end of one leaves the media closed while the other lasts.
  @Test func aHoldAndAnInterruptionAreApart() async throws {
    let w = World()
    await w.running()
    _ = w.calls.performHold(w.system.call!, true)
    w.audio.interruption(began: true)
    _ = w.calls.performHold(w.system.call!, false)
    await w.settled()
    #expect(w.voice.said.suffix(1) == [.interrupted(true)], "still closed: the interruption lasts")
    w.audio.interruption(began: false)
    await w.settled()
    #expect(w.voice.said.suffix(3) == [.interrupted(true), .interrupted(false), .routeChanged])
  }

  /// An interruption because the app was suspended never ends with a notification: it holds nothing. One that ends without
  /// `.shouldResume` waits until the app is in sight.
  @Test func interruptionsAsTheSystemMeansThem() async throws {
    let w = World()
    await w.running()
    w.audio.interruption(began: true, appWasSuspended: true)
    await w.settled()
    #expect(w.voice.said == [.interrupted(false), .join(channel, micAllowed: true)], "a suspension holds nothing")
    w.audio.interruption(began: true)
    w.audio.interruption(began: false, shouldResume: false)
    await w.settled()
    #expect(w.voice.said.last == .interrupted(true), "not resumed")
    w.calls.foreground()
    await w.settled()
    #expect(w.voice.said.suffix(2) == [.interrupted(false), .routeChanged])
  }

  /// Without CallKit nothing activates the session after an interruption but the app: it does before the media opens again.
  @Test func withoutCallKitAnInterruptionsEndActivatesTheSession() async throws {
    let w = World(route: .inApp)
    await w.calls.join(channelId: channel)
    await w.settled()
    w.audio.interruption(began: true)
    w.audio.interruption(began: false)
    await w.settled()
    #expect(w.port.active == [true, true])
    #expect(w.voice.said.suffix(3) == [.interrupted(true), .interrupted(false), .routeChanged])
  }

  /// A mute the engine refuses as a leave comes is not put back: the call is ending, CallKit is asked nothing more of it.
  @Test func aMuteRefusedAsTheCallEndsIsNotPutBack() async throws {
    let w = World()
    await w.running()
    w.voice.muteRefusedAsALeaveComes = true
    // The leave answers once CallKit is asked for a mute, or after half a second: a bound for what must not happen, not a wait.
    let voice = w.voice
    w.system.onMuteRequest = { voice.muteWasAsked() }
    w.system.perform(.mute(w.system.call!, true))
    w.system.perform(.end(w.system.call!))
    await w.settled()
    #expect(!w.system.requests.contains { if case .mute = $0 { true } else { false } }, "\(w.system.requests)")
  }

  /// A put-back CallKit refuses is forgotten: the next mute the engine refuses is put back again.
  @Test func aRefusedPutBackIsForgotten() async throws {
    let w = World()
    await w.running()
    let call = w.system.call!
    w.voice.refusesMute = true
    w.system.refuses = true
    w.system.perform(.mute(call, true))
    await w.settled()
    w.system.refuses = false
    w.system.perform(.mute(call, false))
    await w.settled()
    #expect(w.system.requests.last == .mute(call, true), "put back: the engine kept the microphone shut")
  }

  /// With CallKit, the system's activation ends an interruption that never said it ended (Siri on a locked phone): not silent after.
  @Test func anActivationEndsALingeringInterruption() async throws {
    let w = World()
    await w.running()
    w.audio.interruption(began: true)
    w.audio.interruption(began: false, shouldResume: false)
    w.calls.didActivate()
    await w.settled()
    #expect(w.voice.said.suffix(2) == [.interrupted(false), .routeChanged])
  }

  /// The route taken at a call's end is told, so the app lets CallKit's provider go once calls go without it.
  @Test func theRouteTakenAtTheEndIsTold() async throws {
    let w = World()
    var told: [CallRoute] = []
    w.calls.routeTaken = { told.append($0) }
    await w.running()
    w.calls.use(.inApp)
    #expect(told.isEmpty, "not while the call lives")
    await w.calls.leave()
    await w.settled()
    #expect(told == [.inApp])
    w.calls.use(.callKit)
    #expect(told == [.inApp, .callKit], "at once without a call")
  }

  /// A late action for an earlier call (CallKit answers in its own time) is failed, and nothing of it reaches the call of now.
  @Test func anActionForAnEarlierCallIsFailed() async throws {
    let w = World()
    await w.running()
    let earlier = w.system.call!
    await w.calls.leave()
    await w.settled()
    await w.running()
    let said = w.voice.said.count
    w.system.perform(.mute(earlier, true))
    w.system.perform(.hold(earlier, true))
    w.system.perform(.end(earlier))
    await w.settled()
    #expect(w.system.taken.suffix(3) == [false, false, false])
    #expect(w.voice.said.count == said, "nothing reached the engine: \(w.voice.said.suffix(3))")
    #expect(w.calls.isLive)
  }

  /// An action CallKit timed out (provider(_:timedOutPerforming:)): the engine leaves and the system is told the call ended.
  @Test func aTimedOutActionEndsTheCall() async throws {
    let w = World()
    await w.running()
    w.calls.timedOut()
    await w.settled()
    #expect(w.voice.said.last == .leave)
    #expect(w.system.ended == 1 && !w.calls.isLive && w.life.ended == 1)
  }

  /// A storefront that changes during a call changes the next one: this one ends as it began, through CallKit.
  @Test func aNewStorefrontWaitsForTheNextCall() async throws {
    let w = World()
    await w.running()
    w.calls.use(.inApp)
    #expect(w.calls.route == .callKit)
    let call = w.system.call!
    await w.calls.leave()
    await w.settled()
    #expect(w.system.requests.last == .end(call), "ended through CallKit")
    #expect(w.calls.route == .inApp, "the next call goes without it")
  }

  /// The storefront remembered: China's routes without CallKit from the start, also offline; an unknown one changes nothing.
  @Test func theStorefrontIsRemembered() {
    let memory = StorefrontRoute(RememberedInMemory())
    #expect(memory.route == .callKit)
    memory.remember("CHN")
    memory.remember(nil)
    #expect(memory.route == .inApp, "offline: still China's")
    memory.remember("SWE")
    #expect(memory.route == .callKit)
  }

  /// Whether a storefront was ever known: not before the first, nor after one StoreKit could not name (the re-review's M6).
  @Test func aStorefrontIsKnownOnceOneIsNamed() {
    let memory = StorefrontRoute(RememberedInMemory())
    #expect(!memory.known)
    memory.remember(nil)
    #expect(!memory.known, "none named")
    memory.remember("SWE")
    #expect(memory.known)
  }

  /// The first call waits for the storefront before it picks CallKit (M6): a first answer of China's, while it waits, makes the call
  /// the app's alone; nothing of CallKit is asked before.
  @Test func theFirstCallWaitsForTheStorefront() async throws {
    let w = World()
    let gate = Gate()
    w.calls.routeReady = { await gate.wait() }
    let joining = Task { await w.calls.join(channelId: String(repeating: "c", count: 32)) }
    try await turnsUntil("waiting for the storefront") { gate.waiters == 1 }
    #expect(w.system.requests.isEmpty && !w.calls.isLive, "nothing asked of CallKit, no call yet")
    w.calls.use(.inApp)
    gate.open()
    await joining.value
    await w.settled()
    #expect(w.system.requests.isEmpty, "no CXStartCallAction")
    #expect(w.calls.isLive && w.calls.route == .inApp, "the app's own call")
    await w.calls.leave()
    await w.settled()
  }

  /// The wait for the first storefront (M6): none with a storefront known, until the first answer, and never longer than its bound.
  @Test func theStorefrontsFirstAnswerIsWaitedForAWhileOnly() async throws {
    var known = false
    let bound = Gate()
    let first = FirstAnswer(known: { known }, later: { _ in await bound.wait() })
    known = true
    await first.wait()
    known = false
    let answered = Task { await first.wait() }
    try await turnsUntil("the wait under way") { bound.waiters == 1 }
    first.answered()
    await answered.value
    await first.wait()

    let never = FirstAnswer(known: { false }, later: { _ in await bound.wait() })
    let waiting = Task { await never.wait() }
    bound.open()
    await waiting.value
  }
}

extension CallTests {
  /// Lets the main actor's tasks run until the condition holds, without a sleep; fails by the end of a generous number of turns.
  func turnsUntil(_ what: String, _ condition: () -> Bool) async throws {
    for _ in 0..<10_000 where !condition() { await Task.yield() }
    #expect(condition(), "never: \(what)")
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
  enum Said: Equatable { case join(String, micAllowed: Bool), leave, mute(Bool), deafen(Bool), interrupted(Bool), routeChanged }
  private let lock = NSLock()
  private var all: [Said] = []
  private var flags = (join: false, mute: false, waits: false, endedByLeave: false, inAsALeaveComes: false, muteAsALeaveComes: false)
  private let left = DispatchSemaphore(value: 0)
  private let joinAnswered = DispatchSemaphore(value: 0)
  private let muteAsked = DispatchSemaphore(value: 0)
  func muteWasAsked() { muteAsked.signal() }
  /// A mute refused just as a leave comes, and that leave answers only after it.
  var muteRefusedAsALeaveComes: Bool {
    get { lock.withLock { flags.muteAsALeaveComes } }
    set { lock.withLock { flags.muteAsALeaveComes = newValue } }
  }
  /// A join that answers "in" just as a leave comes, and that leave answers only after it.
  var joinSucceedsAsALeaveComes: Bool {
    get { lock.withLock { flags.inAsALeaveComes } }
    set { lock.withLock { flags.inAsALeaveComes = newValue } }
  }
  var said: [Said] { lock.withLock { all } }
  var refusesJoin: Bool {
    get { lock.withLock { flags.join } }
    set { lock.withLock { flags.join = newValue } }
  }
  var refusesMute: Bool {
    get { lock.withLock { flags.mute } }
    set { lock.withLock { flags.mute = newValue } }
  }
  /// A join that lasts until a leave comes, as the engine's does while the media is not in; the leave ends it (E_CANCELLED).
  var joinWaitsForALeave: Bool {
    get { lock.withLock { flags.waits } }
    set { lock.withLock { flags.waits = newValue } }
  }
  var joinEndedByALeave: Bool { lock.withLock { flags.endedByLeave } }

  private func note(_ s: Said) { lock.withLock { all.append(s) } }
  /// The room the engine is in now: a join that went through puts it there, a leave takes it out.
  var inRoomNow: String? { lock.withLock { inRoom } }
  private var inRoom: String?
  /// A join to this room holds until `releaseJoin`, and a leave meanwhile does not end it: as one the engine began on a ticket of its
  /// own, after the leave.
  private var heldRoom: String?
  private let joinReleased = DispatchSemaphore(value: 0)
  func holdsJoin(of channelId: String) { lock.withLock { heldRoom = channelId } }
  func releaseJoin() { joinReleased.signal() }

  /// Every join stays under way until `answer` (the shared sequence cases): answers go to the joins in the order they came.
  var scripted = false
  private var waiting: [DispatchSemaphore] = []
  /// Joins a leave came for while they were under way: they answer as cancelled ones, as the engine's leave abandons them.
  private var cancelled: Set<ObjectIdentifier> = []
  private var answers: [Bool] = []
  private var returned = 0
  /// The joins under way now, and how many have answered.
  var joinsUnderWay: Int { lock.withLock { waiting.count } }
  var joinsAnswered: Int { lock.withLock { returned } }
  /// The oldest join under way answers: it goes through (`ok`), or the engine refuses it.
  func answer(ok: Bool) {
    let next: DispatchSemaphore? = lock.withLock {
      guard !waiting.isEmpty else { return nil }
      answers.append(ok)
      return waiting.removeFirst()
    }
    next?.signal()
  }

  func voiceJoin(channelId: String, micAllowed: Bool) throws {
    note(.join(channelId, micAllowed: micAllowed))
    if lock.withLock({ scripted }) {
      // A join asked after a leave of it answers as a cancelled one (the shared cases' note): the same room joined before the leave.
      let cancelledOne = lock.withLock {
        let before = all.dropLast()
        guard let left = before.lastIndex(of: .leave) else { return false }
        return before[..<left].contains(.join(channelId, micAllowed: micAllowed))
      }
      if cancelledOne { throw EngineError("E_CANCELLED") }
      let mine = DispatchSemaphore(value: 0)
      lock.withLock { waiting.append(mine) }
      // The bound is the test's own failure: a case that never answers a join.
      _ = mine.wait(timeout: .now() + 5)
      let (ok, gone) = lock.withLock {
        returned += 1
        return (answers.isEmpty ? false : answers.removeFirst(), cancelled.remove(ObjectIdentifier(mine)) != nil)
      }
      if gone { throw EngineError("E_CANCELLED") }
      guard ok else { throw EngineError("E_NETWORK") }
      lock.withLock { inRoom = channelId }
      return
    }
    if refusesJoin { throw EngineError("E_NETWORK") }
    if lock.withLock({ heldRoom == channelId }) {
      _ = joinReleased.wait(timeout: .now() + 5)
      lock.withLock { inRoom = channelId }
      return
    }
    defer { lock.withLock { inRoom = channelId } }
    if joinSucceedsAsALeaveComes {
      _ = left.wait(timeout: .now() + 5)
      joinAnswered.signal()
      return
    }
    if joinWaitsForALeave {
      // The bound is the test's own failure, not a wait for something: with the leave behind the join it never comes.
      if left.wait(timeout: .now() + 5) == .success {
        lock.withLock { flags.endedByLeave = true }
        throw EngineError("E_CANCELLED")
      }
    }
  }
  func voiceLeave() throws {
    note(.leave)
    lock.withLock {
      inRoom = nil
      if leaveCancelsJoins { cancelled.formUnion(waiting.map(ObjectIdentifier.init)) }
    }
    left.signal()
    if joinSucceedsAsALeaveComes { _ = joinAnswered.wait(timeout: .now() + 5) }
    if muteRefusedAsALeaveComes { _ = muteAsked.wait(timeout: .now() + 0.5) }
  }
  func voiceMute(on: Bool) throws {
    note(.mute(on))
    if muteRefusedAsALeaveComes {
      _ = left.wait(timeout: .now() + 5)
      throw EngineError("E_NETWORK")
    }
    if refusesMute { throw EngineError("E_NETWORK") }
  }
  /// The next telling (voiceInterrupted) waits under way until `releaseTelling`: a leave can land on the join's way to the engine.
  var holdsTelling = false
  private var tellingHeld = false
  private let tellingReleased = DispatchSemaphore(value: 0)
  var isTellingHeld: Bool { lock.withLock { tellingHeld } }
  func releaseTelling() { tellingReleased.signal() }
  /// A leave cancels the joins under way (the engine's does, once it has taken them up); off, one under way goes through after it.
  var leaveCancelsJoins = true

  func voiceInterrupted(on: Bool) throws {
    note(.interrupted(on))
    let hold = lock.withLock {
      guard holdsTelling else { return false }
      (holdsTelling, tellingHeld) = (false, true)
      return true
    }
    guard hold else { return }
    _ = tellingReleased.wait(timeout: .now() + 5)
    lock.withLock { tellingHeld = false }
  }
  func voiceRouteChanged() throws { note(.routeChanged) }
  func voiceDeafen(on: Bool) throws { note(.deafen(on)) }
  func voicePreview(channelId: String) throws -> VoicePreviewView { throw EngineError("E_UNKNOWN_CHANNEL") }
  /// The room the engine answers with.
  var room: RoomView? {
    get { lock.withLock { shown } }
    set { lock.withLock { shown = newValue } }
  }
  private var shown: RoomView?
  func voiceRoom() -> RoomView? { room }
  func voicePersonVolume(personId: String, percent: UInt32) throws {}
  func voiceMuteForMe(personId: String, on: Bool) throws {}
}

/// CallKit as the controller sees it: a request is answered with the provider's perform call at once, as CXCallController does
/// once the system accepts it; the activation is the test's to give.
@MainActor final class FakeSystem: CallSystem {
  weak var controller: CallKitController?
  var requests: [CallAction] = []
  var fulfilled = 0, connected = 0, failed = 0, ended = 0
  /// Every request refused, as CXCallController does with an error.
  var refuses = false
  /// Only mutes refused.
  var refusesMutes = false
  var onMuteRequest: () -> Void = {}
  /// Whether the controller took each mute, hold and end performed (fulfilled) or not (failed).
  var taken: [Bool] = []
  /// The call the system holds: it goes with an end the system took, or a report.
  var call: UUID?

  /// Mutes asked for wait here, unperformed, while `holdsMutes`: as CallKit's do before it calls the delegate.
  var holdsMutes = false
  var held: [CallAction] = []

  /// Starts wait here until it opens, and are then refused where `refusesStarts`.
  var startsWait: Gate?
  var refusesStarts = false
  /// Mutes wait here, the request not yet answered, until it opens.
  var mutesWait: Gate?
  /// CallKit's round trip: a mute's request is answered at once, and its action comes once this opens.
  var mutesPerformLater: Gate?

  func request(_ action: CallAction) async throws {
    requests.append(action)
    if case .start = action, let startsWait {
      await startsWait.wait()
      if refusesStarts { throw CocoaError(.featureUnsupported) }
    }
    if case .mute = action, let mutesWait { await mutesWait.wait() }
    if case .mute = action, let later = mutesPerformLater {
      Task { @MainActor in
        await later.wait()
        self.perform(action)
      }
      return
    }
    if case .mute = action { onMuteRequest() }
    if refuses { throw CocoaError(.featureUnsupported) }
    if refusesMutes, case .mute = action { throw CocoaError(.featureUnsupported) }
    if holdsMutes, case .mute = action { held.append(action); return }
    perform(action)
    if case .end = action { call = nil }
  }

  /// The held mutes performed, in their order.
  func release() {
    holdsMutes = false
    let now = held
    held = []
    for action in now { perform(action) }
  }

  /// The provider's delegate, as CallKit calls it.
  func perform(_ action: CallAction) {
    guard let controller else { return }
    switch action {
    case .start(let id):
      if controller.performStart(id) { call = id; fulfilled += 1 }
    case .mute(let id, let on): taken.append(controller.performMute(id, on))
    case .hold(let id, let on): taken.append(controller.performHold(id, on))
    case .end(let id): taken.append(controller.performEnd(id))
    }
  }

  func reportConnected(_ call: UUID) { connected += 1 }
  func reportEnded(_ call: UUID, failed: Bool) {
    if failed { self.failed += 1 } else { ended += 1 }
    self.call = nil
  }
}

@MainActor final class FakePort: AudioSessionPort {
  var configured = 0
  var active: [Bool] = []
  var atTheEar = false
  func configureForCall() throws { configured += 1 }
  /// An activation the system refuses (a carrier call holds the session).
  var refusesActive = false
  /// Each activation asked for, taken or refused.
  var activationsAsked = 0
  func setActive(_ on: Bool) throws {
    if on { activationsAsked += 1 }
    if on, refusesActive { throw CocoaError(.featureUnsupported) }
    active.append(on)
  }
  var routeIsReceiver: Bool { atTheEar }
  /// The speaker as the route has it now, and each time the controller asked for it.
  var onSpeaker = false
  var speakerAsked: [Bool] = []
  func setSpeaker(_ on: Bool) throws {
    speakerAsked.append(on)
    onSpeaker = on
  }
  var routeIsSpeaker: Bool { onSpeaker }
}

@MainActor final class FakeLife: CallLife {
  var started = 0, ended = 0
  func callStarted() { started += 1 }
  func callEnded() async { ended += 1 }
}

/// Holds whoever waits until it opens: the microphone's question, answered when a test says.
@MainActor final class Gate {
  private var isOpen = false
  private var waiting: [CheckedContinuation<Void, Never>] = []
  var waiters: Int { waiting.count }
  func wait() async { if !isOpen { await withCheckedContinuation { waiting.append($0) } } }
  func open() {
    isOpen = true
    waiting.forEach { $0.resume() }
    waiting = []
  }
}
