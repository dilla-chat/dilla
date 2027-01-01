import Foundation
import Testing

import ScreenFixtures
import ScreenModels

@MainActor @Suite struct FixtureTests {
  @Test func everyFixtureIsOfAnIdOfItsFamily() {
    for family in Family.allCases {
      let ids = Fixtures.of(family).map(\.id)
      #expect(Set(ids).count == ids.count, "an id has two fixtures in \(family)")
      #expect(Set(ids).isSubset(of: Catalogue.of(family).map(\.id)), "a fixture of \(family) is on no list")
    }
  }

  /// A family is built whole: with its first fixture, every one of its ids needs one.
  @Test func aFamilyThatIsBegunIsWhole() {
    let begun = Family.allCases.filter { !Fixtures.of($0).isEmpty }, ids = Set(begun.flatMap { Fixtures.of($0) }.map(\.id))
    #expect(Set(begun.flatMap { Catalogue.of($0) }.map(\.id)).subtracting(ids).sorted() == Fixtures.toCome.sorted())
  }

  /// The ids that may share a state, two by two, and what else makes them another picture.
  private let meantToBeTheSame: [(ids: Set<String>, why: String)] = [
    (["Channel:call=none", "Channel:messageType=mono"], "messages are written in the one type that both show"),
    (["41-1.2", "D-1.2"], "two boards of a channel that waits for the connection"),
    (["414-1.1", "414-1.2"], "as it is, and with more contrast: the look is the phone's"),
    // Round 5's boards at other text sizes and without colour: the size and the look are the phone's, so each shows what -l shows.
    (["R5-C-markdown-l", "R5-C-markdown-xs"], "the smallest text"),
    (["R5-A-own-messages-l", "R5-A-own-messages-xs"], "the smallest text"),
    (["R5-A-own-messages-l", "R5-A-own-messages-no-colour"], "without colour"),
    (["R5-A-own-messages-xs", "R5-A-own-messages-no-colour"], "the smallest text, and without colour"),
    (["R5-B-top-of-a-conversation-l", "R5-B-top-of-a-conversation-xs"], "the smallest text"),
    (["R5-1-conversation-dark-l", "R5-1-conversation-dark-xs"], "round 5's who wrote what: the size and the contrast are the phone's"),
    (["R5-1-conversation-dark-l", "R5-1-conversation-dark-xxxl"], "round 5's who wrote what: the size and the contrast are the phone's"),
    (["R5-1-conversation-dark-l", "R5-1-conversation-hc-l"], "round 5's who wrote what: the size and the contrast are the phone's"),
    (["R5-1-conversation-dark-l", "R5-1-conversation-hc-xs"], "round 5's who wrote what: the size and the contrast are the phone's"),
    (["R5-1-conversation-dark-l", "R5-1-conversation-hc-xxxl"], "round 5's who wrote what: the size and the contrast are the phone's"),
    (["R5-1-conversation-dark-xs", "R5-1-conversation-dark-xxxl"], "round 5's who wrote what: the size and the contrast are the phone's"),
    (["R5-1-conversation-dark-xs", "R5-1-conversation-hc-l"], "round 5's who wrote what: the size and the contrast are the phone's"),
    (["R5-1-conversation-dark-xs", "R5-1-conversation-hc-xs"], "round 5's who wrote what: the size and the contrast are the phone's"),
    (["R5-1-conversation-dark-xs", "R5-1-conversation-hc-xxxl"], "round 5's who wrote what: the size and the contrast are the phone's"),
    (["R5-1-conversation-dark-xxxl", "R5-1-conversation-hc-l"], "round 5's who wrote what: the size and the contrast are the phone's"),
    (["R5-1-conversation-dark-xxxl", "R5-1-conversation-hc-xs"], "round 5's who wrote what: the size and the contrast are the phone's"),
    (["R5-1-conversation-dark-xxxl", "R5-1-conversation-hc-xxxl"], "round 5's who wrote what: the size and the contrast are the phone's"),
    (["R5-1-conversation-hc-l", "R5-1-conversation-hc-xs"], "round 5's who wrote what: the size and the contrast are the phone's"),
    (["R5-1-conversation-hc-l", "R5-1-conversation-hc-xxxl"], "round 5's who wrote what: the size and the contrast are the phone's"),
    (["R5-1-conversation-hc-xs", "R5-1-conversation-hc-xxxl"], "round 5's who wrote what: the size and the contrast are the phone's"),
    (["DMs", "R5-2-dm-list-dark-l"], "round 5's list of DMs: the size and the look are the phone's"),
    (["DMs", "R5-2-dm-list-dark-xs"], "round 5's list of DMs: the size and the look are the phone's"),
    (["DMs", "R5-2-dm-list-dark-xxxl"], "round 5's list of DMs: the size and the look are the phone's"),
    (["DMs", "R5-2-dm-list-hc-l"], "round 5's list of DMs: the size and the look are the phone's"),
    (["R5-2-dm-list-dark-l", "R5-2-dm-list-dark-xs"], "round 5's list of DMs: the size and the look are the phone's"),
    (["R5-2-dm-list-dark-l", "R5-2-dm-list-dark-xxxl"], "round 5's list of DMs: the size and the look are the phone's"),
    (["R5-2-dm-list-dark-l", "R5-2-dm-list-hc-l"], "round 5's list of DMs: the size and the look are the phone's"),
    (["R5-2-dm-list-dark-xs", "R5-2-dm-list-dark-xxxl"], "round 5's list of DMs: the size and the look are the phone's"),
    (["R5-2-dm-list-dark-xs", "R5-2-dm-list-hc-l"], "round 5's list of DMs: the size and the look are the phone's"),
    (["R5-2-dm-list-dark-xxxl", "R5-2-dm-list-hc-l"], "round 5's list of DMs: the size and the look are the phone's"),
    (["VoiceRoom:people=1", "Room1"], "a board of its own that draws the voice room's switch of that state"),
    (["VoiceRoom:people=2", "Room2"], "a board of its own that draws the voice room's switch of that state"),
    (["VoiceRoom:people=4", "VoiceRoom:stage=none"], "the voice room's switches at their first setting: the same room"),
    (["VoiceRoom:people=4", "VoiceRoom:selfcam=off"], "the voice room's switches at their first setting: the same room"),
    (["VoiceRoom:people=4", "VoiceRoom:sheet=none"], "the voice room's switches at their first setting: the same room"),
    (["VoiceRoom:people=4", "VoiceRoom:banner=none"], "the voice room's switches at their first setting: the same room"),
    (["VoiceRoom:people=4", "VoiceRoom:ended=none"], "the voice room's switches at their first setting: the same room"),
    (["VoiceRoom:people=5", "Room5"], "a board of its own that draws the voice room's switch of that state"),
    (["VoiceRoom:people=5", "RoomV1"], "a board of its own that draws the voice room's switch of that state"),
    (["VoiceRoom:people=5", "VoiceRoom:tools=none"], "the voice room's switches at their first setting: the same room"),
    (["VoiceRoom:people=14", "Room14"], "a board of its own that draws the voice room's switch of that state"),
    (["Room5", "RoomV1"], "a board of its own that draws the voice room's switch of that state"),
    (["Room5", "VoiceRoom:tools=none"], "a board of its own that draws the voice room's switch of that state"),
    (["RoomV1", "VoiceRoom:tools=none"], "a board of its own that draws the voice room's switch of that state"),
    (["VoiceRoom:stage=none", "VoiceRoom:selfcam=off"], "the voice room's switches at their first setting: the same room"),
    (["VoiceRoom:stage=none", "VoiceRoom:sheet=none"], "the voice room's switches at their first setting: the same room"),
    (["VoiceRoom:stage=none", "VoiceRoom:banner=none"], "the voice room's switches at their first setting: the same room"),
    (["VoiceRoom:stage=none", "VoiceRoom:ended=none"], "the voice room's switches at their first setting: the same room"),
    (["VoiceRoom:selfcam=off", "VoiceRoom:sheet=none"], "the voice room's switches at their first setting: the same room"),
    (["VoiceRoom:selfcam=off", "VoiceRoom:banner=none"], "the voice room's switches at their first setting: the same room"),
    (["VoiceRoom:selfcam=off", "VoiceRoom:ended=none"], "the voice room's switches at their first setting: the same room"),
    (["VoiceRoom:sheet=none", "VoiceRoom:banner=none"], "the voice room's switches at their first setting: the same room"),
    (["VoiceRoom:sheet=none", "VoiceRoom:ended=none"], "the voice room's switches at their first setting: the same room"),
    (["VoiceRoom:banner=none", "VoiceRoom:ended=none"], "the voice room's switches at their first setting: the same room"),
    (["VoiceRoom:sheet=output", "RoomOutput"], "a board of its own that draws the voice room's switch of that state"),
    (["VoiceRoom:sheet=person", "RoomPerson"], "a board of its own that draws the voice room's switch of that state"),
    (["VoiceRoom:banner=moved", "RoomMoved"], "a board of its own that draws the voice room's switch of that state"),
    (["VoiceRoom:banner=modmuted", "J-3.1"], "a board of its own that draws the voice room's switch of that state"),
    (["VoiceRoom:banner=nomic", "J-3.2"], "a board of its own that draws the voice room's switch of that state"),
    (["VoiceRoom:banner=paused", "J-3.3"], "a board of its own that draws the voice room's switch of that state"),
    (["VoiceRoom:banner=unchecked", "J-4.1"], "a board of its own that draws the voice room's switch of that state"),
    (["VoiceRoom:banner=phonecall", "J-4.2"], "a board of its own that draws the voice room's switch of that state"),
    (["VoiceRoom:ended=lost", "J-4.3"], "a board of its own that draws the voice room's switch of that state"),
    (["VoiceRoom:ended=closed", "J-5.1"], "a board of its own that draws the voice room's switch of that state"),
    (["VoiceRoom:ended=takenover", "J-5.2"], "a board of its own that draws the voice room's switch of that state"),
    (["VoiceRoom:ended=disconnected", "J-5.3"], "a board of its own that draws the voice room's switch of that state"),
  ]

  /// Two ids with one state would show one picture twice: then one of them misses what makes it another.
  @Test func noTwoIdsOfAFamilyShowTheSame() {
    func same(_ one: any Equatable, _ other: any Equatable) -> Bool {
      func equal<Value: Equatable>(_ value: Value) -> Bool { value == other as? Value }
      return equal(one)
    }
    for family in Family.allCases {
      let states = Fixtures.of(family).map { (id: $0.id, state: $0.model().anyState) }
      let pairs = states.indices.flatMap { at in states[(at + 1)...].filter { other in same(states[at].state, other.state) && !meantToBeTheSame.contains { $0.ids == [states[at].id, other.id] } }.map { "\(states[at].id) = \($0.id)" } }
      #expect(pairs == [], "\(family)")
    }
  }

  @Test func aFixtureModelKeepsWhatWasSentAndMoves() throws {
    let fixture = Fixture("id", 1) { (state: Int, action: String) in state + action.count }
    let model = try #require(fixture.model() as? FixtureModel<Int, String>)
    model.send("two")
    model.send("x")
    #expect(model.state == 5)
    #expect(model.sent == ["two", "x"])
    #expect((fixture.model() as? FixtureModel<Int, String>)?.state == 1, "every opening starts afresh")
  }

  @Test func aFixtureWithoutAMoveOnlyListens() throws {
    let model = try #require(Fixture("id", 7, sends: String.self).model() as? FixtureModel<Int, String>)
    model.send("tap")
    #expect(model.state == 7)
    #expect(model.sent == ["tap"])
  }
}

@Suite struct AvatarRuleTests {
  private struct Example: Decodable {
    let name: String
    let ground: Int
    let initials: String
  }

  /// The examples come from the desktop's rule, so one person looks the same everywhere.
  @Test func aNameHasTheDesktopsGroundAndInitials() throws {
    let file = URL(filePath: #filePath).appending(path: "../../../../../phone-core/design/avatars.json").standardized
    let examples = try JSONDecoder().decode([Example].self, from: Data(contentsOf: file))
    #expect(examples.count > 20)
    for example in examples {
      #expect(AvatarRule.ground(of: example.name, among: 7) == example.ground, "\(example.name)")
      // Scalar by scalar: two strings are equal in Swift when they only look the same.
      #expect(Array(AvatarRule.initials(of: example.name).unicodeScalars) == Array(example.initials.unicodeScalars), "\(example.name)")
    }
  }

  @Test func aNameOfNothingHasNoInitials() {
    #expect(AvatarRule.initials(of: " ").isEmpty)
    #expect(AvatarRule.initials(of: "").isEmpty)
  }
}

/// The gallery's pages with a sheet keep it whatever is pressed: a sweep's drag may lift on a button. So which actions close a sheet over a
/// conversation is held here, on what the conversation does with them.
@MainActor @Suite struct SheetsCloseTests {
  private func state(_ id: String) throws -> ConversationState { try #require(Fixtures.named(id)?.model().anyState as? ConversationState) }

  @Test func whatIsChosenInASheetClosesItAndWhatLooksInItDoesNot() throws {
    let closing: [ConversationAction] = [.closeSheet, .attach(.photos), .attach(.camera), .attach(.files), .openSettings, .sendSmaller(file: "video"), .ofEmoji(.choose(.sign("👍", name: "👍")))]
    for id in ["DM:start=attach", "E-1.3", "E-2.2", "E-2.3", "44-2.1"] {
      let state = try state(id)
      #expect(state.sheet != nil, "\(id)")
      for action in closing { #expect(Fixtures.onConversation(state, InConversation(state.id, action)).sheet == nil, "\(id): \(action)") }
      #expect(Fixtures.onConversation(state, InConversation("other", .closeSheet)).sheet == state.sheet, "\(id): another conversation's")
      // The page itself keeps it, so that the sweep sees it whole.
      let page = try #require(Fixtures.named(id)?.model() as? FixtureModel<ConversationState, InConversation>)
      for action in closing { page.send(InConversation(state.id, action)) }
      #expect(page.state.sheet == state.sheet, "\(id)")
    }
    let picker = try state("E-1.3")
    for action in [EmojiAction.search("tr"), .tab(.all)] {
      #expect(Fixtures.onConversation(picker, InConversation(picker.id, .ofEmoji(action))).sheet != nil, "\(action)")
    }
  }
}
