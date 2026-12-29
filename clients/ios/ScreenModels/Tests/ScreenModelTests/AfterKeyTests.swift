import Foundation
import Testing

import ScreenModels

/// `clients/phone-core/cases`, which the tests of both phones read. It lies outside of this package.
private func shared(_ name: String) throws -> [String: Any] {
  var folder = URL(filePath: #filePath)
  while folder.lastPathComponent != "clients" {
    folder.deleteLastPathComponent()
    try #require(folder.path != "/", "there is no folder clients")
  }
  return try #require(JSONSerialization.jsonObject(with: Data(contentsOf: folder.appending(path: "phone-core/cases/\(name).json"))) as? [String: Any])
}

/// What an answer about the account leads to, compared with the table. A word that the table has and this test does not know fails.
@Suite struct AfterKeyTests {
  private typealias Row = [String: Any]
  private let host = Host.of("chat.midgard.example")!
  private struct Unknown: Error, CustomStringConvertible { let description: String }

  private func rows(_ name: String) throws -> [Row] { try #require(shared("after-key")[name] as? [Row], "\(name)") }

  // MARK: The table's words

  /// A case by its word, or an object with one field: the word and what goes with it.
  private func word(_ value: Any?) throws -> (String, Any?) {
    if let word = value as? String { return (word, nil) }
    guard let row = value as? Row, row.count == 1, let one = row.first else { throw Unknown(description: "\(value ?? "nothing")") }
    return (one.key, one.value)
  }

  /// `unread`: the engine could not say. Every place that is asked for it names it.
  private func held(_ value: Any?) throws -> Held? {
    let word = try word(value).0
    if word == "unread" { return nil }
    guard let held = Held.allCases.first(where: { "\($0)" == word }) else { throw Unknown(description: word) }
    return held
  }

  private func refusal(_ value: Any?) throws -> Refusal? {
    guard let value else { return nil }
    guard let refusal = Refusal.allCases.first(where: { "\($0)" == value as? String }) else { throw Unknown(description: "\(value)") }
    return refusal
  }

  private func failure(_ value: Any?) throws -> AccountFailure? {
    guard let value else { return nil }
    switch try word(value) {
    case ("connectionDropped", nil): return .connectionDropped
    case ("detailsRefused", nil): return .detailsRefused
    case ("otherInstance", nil): return .otherInstance
    case ("tooManyTries", let seconds): return .tooManyTries(seconds: seconds as? Int)
    case ("failed", let code as String): return .failed(code: code)
    case (let other, _): throw Unknown(description: other)
    }
  }

  private func forget(_ value: Any?) throws -> Forget? {
    guard let value else { return nil }
    switch try word(value) {
    case ("asked", nil): return .asked
    case ("running", nil): return .running
    case ("connectionDropped", nil): return .connectionDropped
    case ("keyKept", nil): return .keyKept
    case ("failed", let code as String): return .failed(code: code)
    case (let other, _): throw Unknown(description: other)
    }
  }

  private func answer(_ value: Any?) throws -> AccountAnswer {
    switch try word(value) {
    case ("made", nil): return .made
    case ("noAccount", nil): return .noAccount
    case ("lost", nil): return .lost
    case ("notSent", nil): return .notSent
    case ("otherInstance", nil): return .otherInstance
    case ("tooManyTries", let seconds): return .tooManyTries(seconds: seconds as? Int)
    case ("failed", let code as String): return .failed(code: code)
    case ("refused", let why): return .refused(try #require(try refusal(why)))
    case (let other, _): throw Unknown(description: other)
    }
  }

  /// What is the same before and after has values of its own, so that a case that loses it is seen.
  private func state(_ value: Any?) throws -> RecoveryKeyState {
    let row = try #require(value as? Row), known: Set = ["busy", "failure", "held", "refusal", "forget"]
    guard known.isSuperset(of: row.keys) else { throw Unknown(description: "\(row.keys)") }
    return RecoveryKeyState(
      instance: host, handle: "ada", groups: [Secret("WXYZ")], saved: true, busy: row["busy"] as? Bool ?? false, failure: try failure(row["failure"]), withTerms: true,
      held: try row["held"].map { try #require(try held($0)) } ?? .keys, refusal: try refusal(row["refusal"]), forget: try forget(row["forget"]))
  }

  private func check(_ got: AfterKey, _ value: Any?, _ what: String) throws {
    let next = try #require(value as? Row), to = try #require(next["to"] as? String)
    switch to {
    case "made": #expect(got == .made, "\(what)")
    case "stays": #expect(try got == .stays(state(next["state"])), "\(what)")
    case "asks": #expect(try got == .asks(state(next["state"])), "\(what)")
    case "keyIsVoid":
      let why = try refusal(next["refusal"])
      #expect(got == .keyIsVoid(why), "\(what)")
      #expect(next["page"] as? String == (why?.leadsToInvite == true ? "join" : "account"), "\(what)")
    default: throw Unknown(description: to)
    }
  }

  // MARK: The tables

  private let kinds = ["made", "refused", "noAccount", "lost", "notSent", "tooManyTries", "otherInstance", "failed"]
  /// Each with all that can be held.
  private var everyAnswer: Set<String> { Set(kinds.flatMap { kind in (Held.allCases.map { "\($0)" } + ["unread"]).map { "\(kind) \($0)" } }) }

  @Test func everyAnswerLeadsWhereTheTableSays() throws {
    var seen: [String: Set<String>] = [:]
    for row in try rows("cases") {
      let answer = try answer(row["answer"]), held = try held(row["held"]), name = try #require(row["case"] as? String)
      try check(state(row["before"]).after(answer, held: held), row["next"], "\(name): \(answer), held \(String(describing: held))")
      seen[name, default: []].insert("\(try word(row["answer"]).0) \(held.map { "\($0)" } ?? "unread")")
    }
    // A combination that nobody has decided is a gap in the table, and not something for this phone to decide.
    let whole = seen.filter { $0.value.isSuperset(of: everyAnswer) }.keys
    #expect(whole.count == 3, "\(seen.mapValues { everyAnswer.subtracting($0).sorted() })")
    #expect(seen["the account was made, and held() cannot be read"] == Set(kinds.map { "\($0) unread" }))
  }

  @Test func whatAPressDoesFirst() throws {
    var whats: Set<String> = []
    for row in try rows("asked") {
      #expect(try state(row["before"]).asked == state(row["next"]))
      let before = try #require(row["before"] as? Row)
      whats.insert([before["held"] as? String ?? "keys", try before["failure"].map { try word($0).0 } ?? "nothing wrong", before["refusal"] == nil ? "" : "refused"].joined(separator: " ").trimmingCharacters(in: .whitespaces))
    }
    #expect(whats == ["keys nothing wrong", "keys connectionDropped", "keys otherInstance", "keys failed", "keys tooManyTries", "unsure connectionDropped refused", "unfinished tooManyTries"], "a row is missing or new")
    var seen: Set<String> = []
    for row in try rows("startOver") {
      seen.insert(try word(row["held"]).0)
      try check(state(row["before"]).startOver(held: held(row["held"])), row["next"], "start over, \(row["held"] ?? "")")
    }
    #expect(seen.count == Held.allCases.count + 1)
  }

  @Test func whatStartOverDoesAtOnce() throws {
    let all = try rows("startOverPressed")
    #expect(all.count == 5)
    for row in all {
      let next = try state(row["before"]).startingOver
      #expect(try next == state(row["next"]), "\(row)")
      #expect(!next.takes(.startOver) && !next.takes(.continue))
    }
  }

  @Test func whereAskingAgainLeads() throws {
    var seen: Set<String> = []
    for row in try rows("askAgain") {
      let wasMade = try row["before"].map { try word($0).0 == "made" } ?? false, next = try #require(row["next"] as? Row)
      seen.insert("\(wasMade ? "made " : "")\(try word(row["answer"]).0) \(try word(row["held"]).0)")
      let start = Unfinished.unknown(instance: host, isMade: wasMade, failure: .otherInstance).asked
      #expect(start == .unknown(instance: host, asking: true, isMade: wasMade))
      let got = try start.after(answer(row["answer"]), held: held(row["held"]))
      switch (next["to"] as? String, next["unfinished"] as? String) {
      case ("made", nil): #expect(got == .made, "\(row)")
      case ("start", "noAccount"): #expect(got == .shows(.noAccount), "\(row)")
      case ("start", let what?): #expect(try got == .shows(.unknown(instance: host, isMade: what == "made", failure: failure(next["failure"]))), "\(row)")
      default: Issue.record("\(row)")
      }
    }
    #expect(seen == everyAnswer.union(kinds.map { "made \($0) unread" }), "a row is missing or new")
    let asked = Unfinished.unknown(instance: host, asking: true, forget: .asked)
    #expect(asked.after(.lost, held: .unsure) == .shows(.unknown(instance: host, forget: .asked, failure: .connectionDropped)), "the question stays open")
  }

  @Test func whichCallAPressBecomes() throws {
    var seen: Set<String> = []
    for row in try rows("press") {
      let held = try held(row["held"])
      seen.insert(try word(row["held"]).0)
      #expect("\(held.toContinue)" == row["continue"] as? String)
      #expect(held.toForget.map { "\($0)" } == row["forget"] as? String)
    }
    #expect(seen.count == Held.allCases.count + 1)
  }

  @Test func whereForgettingLeads() throws {
    var seen: Set<String> = []
    for row in try rows("forgetResumed") {
      seen.insert("\(try word(row["answer"]).0) \(try word(row["held"]).0)")
      let next: Forgetting = switch row["next"] {
      case "made" as String: .made
      case "forgotten" as String: .forgotten
      default: .stays(try #require(try forget((row["next"] as? Row)?["stays"])))
      }
      #expect(try answer(row["answer"]).whileForgetting(held: held(row["held"])) == next, "\(row)")
    }
    #expect(seen == everyAnswer, "a row is missing or new")
  }

  @Test func whatTheNextStartSays() throws {
    var seen: Set<String> = []
    for row in try rows("nextStart") {
      let next: Unfinished? = switch row["unfinished"] {
      case "noAccount" as String: .noAccount
      case "unknown" as String: .unknown(instance: host)
      case "made" as String: .unknown(instance: host, isMade: true)
      default: nil
      }
      #expect((next == nil) == (row["unfinished"] is NSNull))
      let held = try #require(try held(row["held"]))
      seen.insert("\(held)")
      #expect(held.atNextStart(host) == next, "\(held)")
    }
    #expect(seen.count == Held.allCases.count)
  }

  // MARK: The codes

  /// Any other is a text that somebody else chose.
  @Test func onlyOurOwnCodesAreShown() throws {
    let codes = try #require(shared("codes")["codes"] as? [String])
    #expect(OwnCodes.all == Set(codes) && codes.count > 50)
    #expect(OwnCodes.own("E_STORE") == "E_STORE")
    for other in ["", "e_store", "E_STORE ", "E_STORE\n", "E_TEAPOT", "Call this number"] { #expect(OwnCodes.own(other) == nil) }
  }
}
