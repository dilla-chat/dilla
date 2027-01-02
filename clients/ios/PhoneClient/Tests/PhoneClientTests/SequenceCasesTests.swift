import Foundation
import PhoneClient
import StandInEngine
import Testing

/// The shared table for both phones: `clients/phone-core/cases/voice.json`, sequence, one test per case. Rooms are switched while
/// the engine is slow: every join waits for the case's answer, and the system's call is CallKit's, faked.
@MainActor @Suite struct SequenceCasesTests {
  /// The cases of the system's call; those with the dock's presses run through the session (below).
  nonisolated static var names: [String] { SharedCases.cases("sequence").filter { !SharedCases.hasPresses($0.row) }.map(\.name) }

  @Test func theTableIsRead() { #expect(Self.names.count >= 10) }

  @Test(arguments: names) func aCase(_ name: String) async throws {
    let row = try #require(SharedCases.cases("sequence").first { $0.name == name }?.row)
    let events = try #require(row["events"] as? [CaseRow])
    let end = try #require(row["end"] as? CaseRow)
    let w = CallTests.World()
    w.voice.scripted = true
    let room = { (letter: String) in String(repeating: letter, count: 32) }
    for (index, event) in events.enumerated() {
      let at = "event \(index + 1)"
      if let letter = event["join"] as? String {
        let first = !w.calls.isLive
        switch event["leave"] as? String {
        case "beforeAsked": w.voice.holdsTelling = true
        case "asAsked": w.voice.leaveCancelsJoins = false
        default: break
        }
        await w.calls.join(channelId: room(letter))
        if first { w.calls.didActivate() }
        switch event["leave"] as? String {
        case "beforeAsked":
          // Leave while the telling before the join is under way, then let it return.
          try await until(at, "the telling under way") { w.voice.isTellingHeld }
          await w.calls.leave()
          w.voice.releaseTelling()
        case "asAsked":
          // Leave as the engine is asked to join, before it takes the join up: the join goes through after it.
          try await until(at, "the join asked") { w.voice.joinsUnderWay > 0 }
          await w.calls.leave()
        default: break
        }
        try await quiet(w, at)
      } else if event["leave"] as? Bool == true {
        await w.calls.leave()
        try await quiet(w, at)
      } else if let on = event["hold"] as? Bool {
        let call = try #require(w.system.call, "\(at): a call to hold")
        w.system.perform(.hold(call, on))
        try await quiet(w, at)
      } else if let told = event["told"] as? String {
        let on = told == "hold"
        #expect(w.voice.said.last { if case .interrupted = $0 { true } else { false } } == .interrupted(on), "\(at): told \(w.voice.said)")
      } else if let answer = event["answers"] as? String {
        try await until(at, "a join under way to answer") { w.voice.joinsUnderWay > 0 }
        let answered = w.voice.joinsAnswered
        w.voice.answer(ok: answer == "ok")
        try await until(at, "the join answered") { w.voice.joinsAnswered > answered }
        try await quiet(w, at)
      }
    }
    try await until("the end", "no join under way") { w.voice.joinsUnderWay == 0 }
    await w.settled()
    let said = w.voice.said
    let joins = said.compactMap { if case .join(let id, _) = $0 { id } else { nil } }
    if let all = end["joins"] as? [String] { #expect(joins == all.map(room), "joins: \(said)") }
    if let most = end["joinsAtMost"] as? [String] { #expect(most.map(room).starts(with: joins), "joins at most: \(said)") }
    if let inRoom = end["inRoom"] as? Bool { #expect((w.voice.inRoomNow != nil) == inRoom, "in a room: \(said)") }
    let lastAsked = said.last { if case .join = $0 { true } else if case .leave = $0 { true } else { false } }
    #expect((lastAsked == .leave) == (end["left"] as? Bool ?? false), "left: \(said)")
    #expect(w.calls.isLive == (end["live"] as? Bool ?? false), "live")
    // The engine's hold and microphone, as its calls leave them: a leave ends the call, and its hold with it.
    let sinceLeave = said.split(separator: .leave, omittingEmptySubsequences: false).last ?? []
    let held = sinceLeave.last { if case .interrupted = $0 { true } else { false } } == .interrupted(true)
    let muted = sinceLeave.last { if case .mute = $0 { true } else { false } } == .mute(true)
    #expect(held == (end["held"] as? Bool ?? false), "held: \(said)")
    let micOpen = w.voice.inRoomNow != nil && !held && !muted
    #expect(micOpen == (end["micOpen"] as? Bool ?? false), "micOpen: \(said)")
  }

  /// A first join the engine takes up after its leave goes through, and is left again, while the next call is already held: that
  /// call's hold is told again after the leave, as the engine ends a hold with the call it is in (the re-review's M3).
  @Test func aLateFirstJoinsLeaveKeepsTheNextCallsHold() async throws {
    let w = CallTests.World()
    w.voice.scripted = true
    w.voice.leaveCancelsJoins = false
    let (first, next) = (String(repeating: "a", count: 32), String(repeating: "b", count: 32))
    await w.calls.join(channelId: first)
    w.calls.didActivate()
    try await until("first", "the join asked") { w.voice.joinsUnderWay > 0 }
    await w.calls.leave()
    try await until("first", "the call ended") { !w.calls.isLive }
    await w.calls.join(channelId: next)
    w.calls.didActivate()
    w.audio.interruption(began: true)
    try await until("next", "its hold told") { w.voice.said.filter { $0 == .interrupted(true) }.count == 1 }
    w.voice.answer(ok: true)
    try await until("first", "left again") { w.voice.said.filter { $0 == .leave }.count == 2 }
    try await until("next", "its join asked") { w.voice.joinsUnderWay > 0 }
    let said = w.voice.said
    let left = try #require(said.lastIndex(of: .leave)), joined = try #require(said.lastIndex(of: .join(next, micAllowed: true)))
    #expect(left < joined && said[left...].contains(.interrupted(true)), "\(said)")
    w.voice.answer(ok: true)
    await w.settled()
  }

  /// Lets what the event started run, up to a join that waits for its answer.
  private func quiet(_ w: CallTests.World, _ at: String) async throws {
    var done = false
    let settling = Task { @MainActor in
      await w.settled()
      done = true
    }
    for _ in 0..<2000 where !done { await Task.yield() }
    if done { await settling.value }
  }

  /// Waits for what the case needs, bounded: a case that never gets there fails, and does not hang.
  private func until(_ at: String, _ what: String, _ condition: () -> Bool) async throws {
    for _ in 0..<200_000 where !condition() { await Task.yield() }
    try #require(condition(), "\(at): \(what)")
  }
}

/// The sequence cases with the dock's presses: through the session, its dock and CallKit's fake, on the stand-in's engine. The case's
/// first join is the lounge's; a `slow` press's CallKit action comes only at `returns`.
extension SessionTests {
  nonisolated static var pressSequences: [String] { SharedCases.cases("sequence").filter { SharedCases.hasPresses($0.row) }.map(\.name) }

  @Test func theSequenceTableHasPresses() { #expect(!Self.pressSequences.isEmpty) }

  @Test(arguments: pressSequences) func aPressSequence(_ name: String) async throws {
    let row = try #require(SharedCases.cases("sequence").first { $0.name == name }?.row)
    let events = try #require(row["events"] as? [CaseRow])
    let end = try #require(row["end"] as? CaseRow)
    let v = try await inLounge()
    let trip = Gate()
    for (index, event) in events.enumerated() {
      let at = "event \(index + 1)"
      if event["join"] != nil || event["answers"] != nil { continue }  // the lounge, joined above
      if let button = event["press"] as? String {
        v.system.mutesPerformLater = event["slow"] as? Bool == true ? trip : nil
        v.session.room?.send(button == "microphone" ? .mic : .deafen)
        // The lock screen's own catching up may wait at the same gate.
        if event["slow"] as? Bool == true { try await until("\(at): its round trip") { trip.waiters >= 1 } }
      } else if event["returns"] as? Bool == true {
        trip.open()
      } else {
        Issue.record("\(at): not a press case's event: \(event)")
      }
    }
    let want = try (end["sent"] as? [CaseRow] ?? []).map { row -> VoiceSent in
      if let on = row["mute"] as? Bool { return .mute(on) }
      if let on = row["deafen"] as? Bool { return .deafen(on) }
      throw SharedCases.Unknown(description: "\(row)")
    }
    try await until("every press taken") { v.engine.voiceSent.count >= want.count }
    for _ in 0..<50 { await Task.yield() }
    await v.line.settled()
    #expect(v.engine.voiceSent == want, "sent")
    let dock = try #require(v.engine.dock)
    if let deafened = end["deafened"] as? Bool { #expect(dock.deafened == deafened, "deafened") }
    if let micOpen = end["micOpen"] as? Bool { #expect((dock.mic == .on && !dock.deafened) == micOpen, "micOpen: \(dock)") }
    if let live = end["live"] as? Bool { #expect(v.calls.isLive == live, "live") }
  }
}
