import Foundation
import PhoneClient
import Testing

/// The shared table for both phones: `clients/phone-core/cases/voice.json`, sequence, one test per case. Rooms are switched while
/// the engine is slow: every join waits for the case's answer, and the system's call is CallKit's, faked.
@MainActor @Suite struct SequenceCasesTests {
  nonisolated static var names: [String] { SharedCases.cases("sequence").map(\.name) }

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
        await w.calls.join(channelId: room(letter))
        if first { w.calls.didActivate() }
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
    #expect(joins == (end["joins"] as? [String] ?? []).map(room), "joins: \(said)")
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
