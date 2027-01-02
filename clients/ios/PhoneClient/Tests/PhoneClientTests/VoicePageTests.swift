import Foundation
import PhoneClient
import ScreenFixtures
import ScreenModels
import StandInEngine
import Testing

// Task I4: the engine's mute on the lock screen, deafen, a move to another room, and the voice pages of the session.
extension CallTests {
  /// A moderator's mute (or a deafen) shows on the lock screen as CallKit's mute, and the engine is not told to mute in turn: once
  /// the moderator lifts it, the person's own switch is as it was.
  @Test func theEnginesMuteShowsOnTheLockScreenAndMutesNothingMore() async throws {
    let w = World()
    await w.running()
    let call = try #require(w.system.call)
    await w.calls.engineMuted(true)
    await w.settled()
    #expect(w.system.requests.last == .mute(call, true), "CallKit shows muted")
    await w.calls.engineMuted(true)
    #expect(w.system.requests.filter { if case .mute = $0 { true } else { false } }.count == 1, "asked once")
    await w.calls.engineMuted(false)
    await w.settled()
    #expect(w.system.requests.last == .mute(call, false))
    #expect(!w.voice.said.contains { if case .mute = $0 { true } else { false } }, "the engine is told nothing: \(w.voice.said)")
  }

  /// The lock screen's own unmute after such a mute is the person's, and reaches the engine.
  @Test func theLockScreensUnmuteAfterTheEnginesMuteReachesTheEngine() async throws {
    let w = World()
    await w.running()
    let call = try #require(w.system.call)
    await w.calls.engineMuted(true)
    w.system.perform(.mute(call, false))
    await w.settled()
    #expect(w.voice.said.last == .mute(false))
    // And their mute after it is theirs too: the engine's came back and is done with.
    w.system.perform(.mute(call, true))
    await w.settled()
    #expect(w.voice.said.last == .mute(true))
  }

  /// The person unmutes on the lock screen while the engine's mute is still on its way: theirs is the one the engine hears.
  @Test func anUnmutePressedWhileTheEnginesMuteIsOnItsWayReachesTheEngine() async throws {
    let w = World()
    await w.running()
    let call = try #require(w.system.call)
    w.system.onMuteRequest = { [system = w.system] in system.onMuteRequest = {}; system.perform(.mute(call, false)) }
    await w.calls.engineMuted(true)
    await w.settled()
    #expect(w.voice.said.last == .mute(false))
  }

  /// Deafen and undeafen before CallKit took the first: the lock screen ends as the engine is, unmuted, and never says "muted" while
  /// the microphone is open.
  @Test func anEngineChangeWhileItsMuteIsOnItsWayIsShownAfterIt() async throws {
    let w = World()
    await w.running()
    let call = try #require(w.system.call)
    w.system.holdsMutes = true
    await w.calls.engineMuted(true)
    await w.calls.engineMuted(false)
    w.system.release()
    await w.settled()
    #expect(w.system.requests.last == .mute(call, false), "\(w.system.requests)")
    #expect(!w.voice.said.contains { if case .mute = $0 { true } else { false } }, "the engine is told nothing: \(w.voice.said)")
  }

  /// A system that refuses every mute is asked once per engine change, never again and again.
  @Test func aSystemThatRefusesIsNotAskedInALoop() async throws {
    let w = World()
    await w.running()
    w.system.refuses = true
    await w.calls.engineMuted(true)
    await w.settled()
    let mutes = w.system.requests.filter { if case .mute = $0 { true } else { false } }
    #expect(mutes.count == 1, "\(mutes)")
  }

  /// A lock screen left showing muted while the engine is live and unmuted says less than is true: the unmute it refused is asked
  /// once more, a while later, and no more than that (the re-review's M-1).
  @Test func aRefusedUnmuteIsAskedOnceMoreLater() async throws {
    let w = World()
    var waited: [Double] = []
    w.calls.later = { waited.append($0) }
    await w.running()
    await w.calls.engineMuted(true)
    await w.settled()
    w.system.refuses = true
    await w.calls.engineMuted(false)
    await w.settled()
    let unmutes = w.system.requests.filter { if case .mute(_, false) = $0 { true } else { false } }
    #expect(unmutes.count == 2, "\(w.system.requests)")
    #expect(waited.count == 1 && waited.allSatisfy { $0 > 0 })
  }

  /// The engine's views that keep coming while the system refuses: one unmute, one more later, and none after, however many views
  /// come while it waits or after (the re-review's M-b). A mute after it is asked, and the unmute after that is tried anew.
  @Test func aRefusedUnmuteIsRetriedOnceWhateverViewsCome() async throws {
    let w = World()
    let gate = Gate()
    w.calls.later = { _ in await gate.wait() }
    await w.running()
    await w.calls.engineMuted(true)
    await w.settled()
    w.system.refuses = true
    let first = Task { await w.calls.engineMuted(false) }
    while gate.waiters == 0 { await Task.yield() }
    let more = (0..<3).map { _ in Task { await w.calls.engineMuted(false) } }
    for _ in 0..<20 { await Task.yield() }
    gate.open()
    await first.value
    for task in more { await task.value }
    await w.settled()
    for _ in 0..<3 { await w.calls.engineMuted(false) }
    await w.settled()
    let unmutes = { w.system.requests.filter { if case .mute(_, false) = $0 { true } else { false } }.count }
    #expect(unmutes() == 2, "\(w.system.requests)")
    w.system.refuses = false
    await w.calls.engineMuted(true)
    await w.calls.engineMuted(false)
    await w.settled()
    #expect(unmutes() == 3, "\(w.system.requests)")
  }

  /// A listen-only call whose mute the system refused still shows the engine's later: the refusal leaves nothing waiting (M-3).
  @Test func aRefusedListenOnlyMuteLeavesTheLockScreenFree() async throws {
    let w = World(microphone: false)
    w.system.refusesMutes = true
    await w.running()
    w.system.refusesMutes = false
    await w.calls.engineMuted(true)
    await w.settled()
    let call = try #require(w.system.call)
    #expect(w.system.requests.filter { $0 == .mute(call, true) }.count == 2, "\(w.system.requests)")
  }

  /// The person's unmute on the lock screen, taken while the engine's mute waited: the engine's value, not yet changed, is shown
  /// again once the engine's own comes back and the engine has said otherwise.
  @Test func anEngineChangeAfterThePersonsPressIsShown() async throws {
    let w = World()
    await w.running()
    let call = try #require(w.system.call)
    w.system.holdsMutes = true
    await w.calls.engineMuted(true)
    w.system.perform(.mute(call, false))
    await w.calls.engineMuted(false)
    w.system.release()
    await w.settled()
    #expect(w.system.requests.last == .mute(call, false), "\(w.system.requests)")
  }

  /// Every join tells the engine first whether the call is held, "no" included: a hold the engine kept from between two calls
  /// (one that landed as the engine ended the first) never holds the next, mic closed.
  @Test func aJoinTellsTheEngineItsHoldFirstFalseIncluded() async throws {
    let w = World()
    await w.running()
    let first = try #require(w.system.call)
    _ = w.calls.performHold(first, true)
    await w.settled()
    await w.calls.engineEnded()
    await w.running()
    let said = w.voice.said
    let second = try #require(said.lastIndex { if case .join = $0 { true } else { false } })
    #expect(said[..<second].last == .interrupted(false), "\(said)")
    #expect(said.first == .interrupted(false), "the first join too: \(said)")
  }

  /// A hold that comes while the join runs is told at once: the engine holds the call it is starting.
  @Test func aHoldDuringAJoinIsToldAtOnce() async throws {
    let w = World()
    w.voice.joinWaitsForALeave = true
    await w.calls.join(channelId: channel)
    w.calls.didActivate()
    let call = try #require(w.system.call)
    _ = w.calls.performHold(call, true)
    await w.calls.leave()
    await w.settled()
    let said = w.voice.said
    let held = try #require(said.firstIndex(of: .interrupted(true)), "\(said)")
    let left = try #require(said.firstIndex(of: .leave))
    #expect(held < left, "\(said)")
  }

  /// Without CallKit, a session that will not activate (a carrier call holds it) starts the call held, and it lifts once the
  /// session activates.
  @Test func anInAppCallWhoseSessionWillNotActivateStartsHeld() async throws {
    let w = World(route: .inApp)
    w.port.refusesActive = true
    await w.calls.join(channelId: channel)
    await w.settled()
    let said = w.voice.said
    let join = try #require(said.firstIndex { if case .join = $0 { true } else { false } })
    #expect(said[..<join].last == .interrupted(true), "\(said)")
    w.port.refusesActive = false
    w.calls.foreground()
    await w.settled()
    #expect(w.voice.said.last(where: { if case .interrupted = $0 { true } else { false } }) == .interrupted(false), "\(w.voice.said)")
  }

  /// Without CallKit there is no lock screen to show it on.
  @Test func withoutCallKitTheEnginesMuteAsksNothing() async throws {
    let w = World(route: .inApp)
    await w.running()
    await w.calls.engineMuted(true)
    #expect(w.system.requests.isEmpty)
  }

  @Test func deafenReachesTheEngine() async throws {
    let w = World()
    await w.running()
    await w.calls.setDeafened(true)
    await w.settled()
    #expect(w.voice.said.last == .deafen(true))
  }

  /// Joining another room in a call: the engine moves (it leaves the first itself) and the system's call stays the one it was.
  @Test func anotherRoomIsJoinedInTheSameSystemCall() async throws {
    let w = World()
    await w.running()
    let other = String(repeating: "d", count: 32)
    await w.calls.join(channelId: other)
    await w.settled()
    #expect(w.voice.said.last == .join(other, micAllowed: true))
    #expect(w.system.requests.filter { if case .start = $0 { true } else { false } }.count == 1, "one system call")
    #expect(w.calls.isLive)
  }
}

extension SessionTests {
  /// A session with a voice channel, and its call through CallKit's fake.
  @MainActor final class Voice {
    let keys = KeysInMemory()
    let engine: StandIn
    let session: Session
    let system = FakeSystem()
    let calls: CallKitController
    /// The engine's calls, in order: settled once every call asked so far has run.
    let line: VoiceLine

    init(_ make: (StandIn) -> Session) {
      engine = StandIn(keys: keys, answerAfter: nil)
      engine.hasVoice = true
      session = make(engine)
      let line = VoiceLine { [weak session] in session?.voice }
      self.line = line
      calls = CallKitController(
        route: .callKit, system: system, audio: AudioSessionController(port: FakePort()), line: line, life: session, microphone: { true })
      // The tests hold CallKit's actions as long as they need; the bound's own test makes it fire at once.
      calls.muteActionBound = 600
      system.controller = calls
      session.phoneCall = calls
    }

    var lounge: RemoteId? {
      guard case .ready(let rows) = session.home.state.rows else { return nil }
      return rows.lazy.compactMap { if case .voice(let row) = $0 { row.id } else { nil } }.first
    }
  }

  func inLounge() async throws -> Voice {
    let v = Voice(session)
    try await signIn(v.session)
    try await until("the voice channel on Home") { v.lounge != nil }
    v.session.home.send(.openVoice(id: try #require(v.lounge)))
    try await until("the preview, with Mira") { v.session.place == .voicePreview && v.session.preview?.state.people?.count == 1 }
    v.session.preview?.send(.join)
    try await until("the system's call") { v.system.call != nil }
    v.calls.didActivate()
    try await until("the room, with both") { v.session.place == .room && v.session.room?.state.people.count == 2 }
    return v
  }

  /// Join, mute and unmute, leave: from the pages to the engine and back, the room and the call's bar as the engine has them.
  @Test func aCallIsJoinedMutedAndLeftFromThePages() async throws {
    let v = try await inLounge()
    let session = v.session
    #expect(session.home.state.callBar?.state == .connected, "Home's call bar")
    session.room?.send(.mic)
    try await until("muted") { session.room?.state.dock.mic == .muted && v.engine.dock?.mic == .muted }
    try await until("Home's bar muted") { session.home.state.callBar?.state == .muted }
    session.room?.send(.magicTap)
    try await until("Magic Tap unmutes") { session.room?.state.dock.mic == .on }
    session.room?.send(.deafen)
    try await until("deafened") { session.room?.state.dock.deafened == true }
    session.room?.send(.leave)
    try await until("Home, with no call") { session.place == .home && session.room == nil && session.home.state.callBar == nil }
    try await until("the engine left") { v.engine.dock == nil }
    #expect(!v.calls.isLive)
  }

  /// A deafened person's microphone unmutes and undeafens them, whatever it shows, as the desktop's does
  /// (clients/phone-core/cases/voice.json, toggle).
  @Test func theMicrophoneOfADeafenedPersonUnmutesAndUndeafens() async throws {
    let v = try await inLounge()
    let session = v.session
    session.room?.send(.deafen)
    try await until("deafened, the microphone shown muted") {
      session.room?.state.dock.deafened == true && session.room?.state.dock.mic == .muted && v.engine.dock?.deafened == true
        && v.system.requests.contains { if case .mute(_, true) = $0 { true } else { false } }
    }
    session.room?.send(.mic)
    try await until("heard again") {
      session.room?.state.dock.deafened == false && session.room?.state.dock.mic == .on && v.engine.dock?.deafened == false && v.engine.dock?.mic == .on
    }
    #expect(v.system.requests.contains { if case .mute(_, false) = $0 { true } else { false } }, "the lock screen shows the unmute")
  }

  /// A deafen pressed, then an unmute from the lock screen: the room's Mute mutes. The engine shows a deafened person muted, so the
  /// press is matched by what its switches ask, not by its fields, and never stands in for the room (the Android review's privacy bug).
  @Test func aPressAnsweredNeverStandsInForTheRoom() async throws {
    let v = try await inLounge()
    let session = v.session
    let call = try #require(v.system.call)
    session.room?.send(.deafen)
    try await until("deafened") { session.room?.state.dock.deafened == true && v.engine.dock?.deafened == true }
    v.system.perform(.mute(call, false))
    try await until("heard again, from the lock screen") { session.room?.state.dock.mic == .on && session.room?.state.dock.deafened == false }
    session.room?.send(.mic)
    try await until("muted by the room's Mute") { v.engine.dock?.mic == .muted }
    #expect(session.room?.state.dock.micPress == false, "the room shows muted")
  }

  /// An unmute the system refused is never shown: the press is forgotten with the next view, and the next press asks what the room
  /// shows (unmute), not the press's turn around.
  @Test func aPressTheRoomNeverShowsIsForgotten() async throws {
    let v = try await inLounge()
    let session = v.session
    session.room?.send(.mic)
    try await until("muted") { session.room?.state.dock.mic == .muted && v.engine.dock?.mic == .muted }
    v.system.refuses = true
    session.room?.send(.mic)
    try await until("the unmute asked and refused") { v.system.requests.filter { if case .mute(_, false) = $0 { true } else { false } }.count == 1 }
    v.system.refuses = false
    v.engine.miraSpeaks(true)
    try await until("a view after it") { session.room?.state.people.contains { $0.speaking } == true }
    session.room?.send(.mic)
    try await until("unmuted, as the room's Unmute says") { v.engine.dock?.mic == .on }
  }

  /// A press is drawn at once, and stays drawn over the views that come before the call has taken it: a second tap sees what the
  /// first asked for, not the switch as it was (the re-review's M-a).
  @Test func aPressIsDrawnUntilTheCallTakesIt() async throws {
    let v = try await inLounge()
    let session = v.session
    v.system.startsWait = nil
    let gate = Gate()
    v.system.mutesWait = gate
    session.room?.send(.mic)
    #expect(session.room?.state.dock.mic == .muted, "drawn at once")
    v.engine.miraSpeaks(true)
    try await until("a view while the press waits") { session.room?.state.people.contains { $0.speaking } == true }
    #expect(session.room?.state.dock.mic == .muted, "still drawn over the engine's view")
    gate.open()
    try await until("the engine's mute") { v.engine.dock?.mic == .muted && session.room?.state.dock.mic == .muted }
  }

  /// A mute the engine refused: the room goes back to the open microphone once the engine has answered, and the next Mute mutes,
  /// all through the app's own refresh (the Android re-review's finding, checked here).
  @Test func aMuteTheEngineRefusedIsMutedByTheNextPress() async throws {
    let v = try await inLounge()
    let session = v.session
    v.engine.refusesMute = true
    session.room?.send(.mic)
    try await until("refused: the room shows the open microphone") {
      v.system.requests.contains { if case .mute(_, true) = $0 { true } else { false } } && session.room?.state.dock.mic == .on
        && v.engine.dock?.mic == .on
    }
    session.room?.send(.mic)
    try await until("the next Mute mutes") { v.engine.dock?.mic == .muted }
    #expect(session.room?.state.dock.micPress == false)
  }

  /// Deafened, the Microphone (an unmute, through CallKit's round trip), then the Headset before that trip is over: the engine
  /// hears them in the order pressed, and ends deafened, the microphone closed (the re-review's I1).
  @Test func pressesReachTheEngineInTheOrderPressed() async throws {
    let v = try await inLounge()
    let session = v.session
    session.room?.send(.deafen)
    try await until("deafened") { v.engine.dock?.deafened == true && session.room?.state.dock.deafened == true }
    try await until("the press answered") { session.room?.state.dock.micPress == false }
    let trip = Gate()
    v.system.mutesPerformLater = trip
    session.room?.send(.mic)
    try await until("the unmute asked, its action on its way") { trip.waiters == 1 }
    session.room?.send(.deafen)
    #expect(session.room?.state.dock.deafened == true, "the last press is drawn")
    trip.open()
    // The round trip's end runs on the main actor: its mute is on the line after these, and the line then drains.
    for _ in 0..<50 { await Task.yield() }
    await v.line.settled()
    #expect(v.engine.dock?.deafened == true && v.engine.dock?.mic == .muted, "\(String(describing: v.engine.dock))")
  }

  /// A mute pressed in the app, its CallKit action on its way, and an unmute from the lock screen meanwhile: the dock shows the
  /// lock screen's, not the press it was waiting for (the re-review's M5).
  @Test func aLockScreenChangeWhileAPressWaitsIsDrawn() async throws {
    let v = try await inLounge()
    let session = v.session
    let call = try #require(v.system.call)
    let trip = Gate()
    v.system.mutesPerformLater = trip
    session.room?.send(.mic)
    try await until("the mute asked, its action on its way") { trip.waiters >= 1 }
    #expect(session.room?.state.dock.mic == .muted, "the press is drawn")
    v.system.mutesPerformLater = nil
    v.system.perform(.mute(call, false))
    v.engine.miraSpeaks(true)
    try await until("the lock screen's unmute drawn") { session.room?.state.dock.mic == .on && v.engine.dock?.mic == .on }
    // The app's mute is still on its way: a press now waits for it, and reaches the engine after it.
    session.room?.send(.deafen)
    for _ in 0..<50 { await Task.yield() }
    await v.line.settled()
    #expect(!v.engine.voiceSent.contains(.deafen(true)), "the deafen went before the mute it follows: \(v.engine.voiceSent)")
    trip.open()
    try await until("both, in order") { v.engine.voiceSent.suffix(2) == [.mute(true), .deafen(true)] }
  }

  /// A mute whose CallKit action never comes (one equal to what the lock screen shows, say): after a while it counts as taken, so the
  /// presses after it still reach the engine (the re-review's M1).
  @Test func aMuteCallKitNeverPerformsHoldsNoPressBack() async throws {
    let v = try await inLounge()
    let session = v.session
    v.calls.later = { _ in }
    v.system.mutesPerformLater = Gate()
    session.room?.send(.mic)
    session.room?.send(.deafen)
    try await until("the deafen reached the engine") { v.engine.voiceSent.contains(.deafen(true)) && v.engine.dock?.deafened == true }
  }

  /// Two presses before the room shows the first: the second turns the first around, and the call ends where it began.
  @Test func twoPressesBeforeTheRoomShowsTheFirstTurnItAround() async throws {
    let v = try await inLounge()
    let session = v.session
    session.room?.send(.mic)
    session.room?.send(.magicTap)
    try await until("both reach the system") { v.system.requests.filter { if case .mute = $0 { true } else { false } }.count >= 2 }
    // The presses, in order; a view of the engine's from between them may have the lock screen catch up after, without the engine.
    #expect(v.system.requests.compactMap { if case .mute(_, let on) = $0 { on } else { nil } }.prefix(2) == [true, false])
    try await until("on again") { session.room?.state.dock.mic == .on && v.engine.dock?.mic == .on }
  }

  /// The system's own picker that will not open leaves the sheet open without its More: the press is not lost without a word.
  @Test func aPickerThatWillNotOpenLeavesTheSheetWithoutMore() async throws {
    let v = try await inLounge()
    let routes = FakeRoutes()
    v.session.routes = routes
    v.session.room?.send(.outputs)
    #expect(v.session.room?.state.sheet == .outputs(routes.outputs()))
    routes.opens = true
    v.session.room?.send(.moreOutputs)
    #expect(v.session.room?.state.sheet == nil, "the system's picker is over the room")
    v.session.room?.send(.outputs)
    routes.opens = false
    v.session.room?.send(.moreOutputs)
    #expect(routes.asked == 2)
    #expect(v.session.room?.state.sheet == .outputs(OutputState(outputs: routes.outputs().outputs, more: false)))
  }

  /// A moderator's mute reaches the lock screen, and the room's mute button cannot lift it.
  @Test func aModeratorsMuteShowsOnTheLockScreen() async throws {
    let v = try await inLounge()
    let call = try #require(v.system.call)
    v.engine.moderatorMutes(true)
    try await until("the room says so") { v.session.room?.state.dock.mic == .mutedByModerator }
    try await until("CallKit shows muted") { v.system.requests.last == .mute(call, true) }
    v.session.room?.send(.mic)
    await v.session.refresh()
    #expect(v.session.room?.state.dock.mic == .mutedByModerator)
    #expect(v.engine.client?.asked.contains("voiceMute") == false, "nothing of the person's own switch")
  }

  /// The engine ends the call while the room is not in sight: the system is told, and Home offers to join again.
  @Test func aLostCallEndsTheSystemsCallAndHomeOffersItAgain() async throws {
    let v = try await inLounge()
    v.session.room?.send(.back)
    #expect(v.session.place == .home)
    v.engine.callEnds(.lost)
    try await until("Home's notice") { v.session.home.state.callLost == CallLost(room: Cast.Rooms.lounge, dropped: true) }
    #expect(!v.calls.isLive, "the system's call ended with the engine's")
    #expect(v.system.ended == 1)
    v.session.home.send(.rejoin)
    try await until("a call again") { v.system.call != nil }
    v.calls.didActivate()
    try await until("the call's bar again") { v.session.home.state.callBar != nil && v.session.home.state.callLost == nil }
  }

  /// The room's own end is shown until it is closed, and the system's call goes at once.
  @Test func anEndInSightIsShownUntilClosed() async throws {
    let v = try await inLounge()
    v.engine.callEnds(.closed)
    try await until("why") { v.session.room?.state.end == .closed }
    #expect(!v.calls.isLive)
    v.session.room?.send(.close)
    #expect(v.session.place == .home && v.session.room == nil)
    await v.session.refresh()
    #expect(v.session.room == nil, "what the engine still says of it does not open it again")
  }

  /// This phone taken off the account: the call ends with the client, and the system's with it.
  @Test func aRemovedPhoneEndsTheCall() async throws {
    let v = try await inLounge()
    v.engine.client?.revoke()
    try await until("the start") { v.session.place == .start }
    #expect(!v.calls.isLive)
    #expect(v.session.room == nil && v.session.preview == nil)
  }

  /// The person sheet: volume and mute for me reach the engine, and the sheet keeps them for the call.
  @Test func thePersonSheetTunesOnePerson() async throws {
    let v = try await inLounge()
    let room = try #require(v.session.room)
    let mira = try #require(room.state.people.first { !$0.you }).id
    room.send(.openPerson(mira))
    room.send(.volume(mira, percent: 250))
    room.send(.muteForMe(mira, on: true))
    #expect(room.state.sheet == .personMenu(person: room.state.people.first { $0.id == mira }!, volume: 200, mutedForMe: true))
    room.send(.closeSheet)
    room.send(.openPerson(mira))
    if case .personMenu(_, let volume, let muted) = room.state.sheet { #expect(volume == 200 && muted) } else { Issue.record("no sheet") }
    try await until("the engine heard both") { v.engine.client?.asked.contains("voiceMuteForMe") == true && v.engine.client?.asked.contains("voicePersonVolume") == true }
  }
}

/// Where the sound goes, as the tests say: the speaker and the earpiece, and a system picker that opens or not.
@MainActor final class FakeRoutes: AudioRoutes {
  var opens = true
  var asked = 0
  var current: OutputKind { .speaker }
  func outputs() -> OutputState {
    OutputState(outputs: [Output(id: OutputList.speaker, way: .speaker, inUse: true), Output(id: OutputList.earpiece, way: .earpiece)], more: true)
  }
  func choose(_ id: String) {}
  func more() -> Bool {
    asked += 1
    return opens
  }
}
