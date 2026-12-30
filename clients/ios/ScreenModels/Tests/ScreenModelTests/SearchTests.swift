import Foundation
import ScreenFixtures
import ScreenModels
import Testing

@Suite struct SearchTests {
  private func marked(_ text: String, _ query: String) -> [String] { matches(text, query).map { String(text[$0]) } }

  /// Words are found by how they begin, as the engine does.
  @Test func whatMatchedIsMarkedAsTheEngineFindsIt() {
    #expect(marked("maps and Maple, bitmap", "map") == ["map", "Map"])
    #expect(marked("björn or Bjorn", "BJÖR") == ["björ", "Bjor"])
    #expect(marked("the bridge-troll", "troll  bridge") == ["bridge", "troll"])
    #expect(marked("maples", "map maple") == ["maple"], "the longest")
    #expect(marked("anything", " .,").isEmpty)
    #expect(marked("한국", "하").isEmpty, "another script is not taken apart")
    #expect(marked("한국", "한") == ["한"])
    #expect(marked("scho\u{308}ner", "schön").map { Array($0.unicodeScalars) } == [Array("scho\u{308}n".unicodeScalars)], "an accent of its own sign")
    #expect(marked("में संदेश", "संदेश") == ["संदेश"])
    #expect(marked("Việt Nam", "viet") == ["Việt"])
  }

  /// Counted in another way than the engine does, a short text in Hindi is too long.
  @Test func wordsAreCountedAsTheEngineDoes() throws {
    let cases = try #require(shared("search-words")["cases"] as? [[String: Any]])
    #expect(cases.count >= 15)
    for one in cases { #expect(try wordsIn(#require(one["text"] as? String)) == #require(one["words"] as? Int), "\(one)") }
    #expect(!Fixtures.nothing(for: "हिन्दी में संदेश भेजो").isTooLong)
  }

  @Test func aTextThatIsTooLongIsKnown() {
    for long in [String(repeating: "m", count: 129), String(repeating: "ö", count: 65), "a b c d e f g h i"] { #expect(Fixtures.nothing(for: long).isTooLong) }
    for most in [String(repeating: "m", count: 128), String(repeating: "ö", count: 64), " a b c d e f g h "] { #expect(!Fixtures.nothing(for: most).isTooLong && Fixtures.nothing(for: most).foundNothing) }
  }

  /// What came for "ma" is no answer to "map", nor what came from everywhere one for a channel.
  @Test func anAnswerToAnotherQuestionIsNone() {
    var older = Fixtures.found, elsewhere = Fixtures.found, spaced = Fixtures.found
    older.query = "ma"
    elsewhere.scope = elsewhere.scopes[1]
    spaced.query = " map "
    for state in [older, elsewhere] { #expect(state.messages.hits.isEmpty && state.messages.stage == .searching && !state.foundNothing) }
    #expect(spaced.messages.hits.count == 3 && spaced.found == 5)
  }

  /// It is shown once.
  @Test func whatComesTwiceCountsOnce() {
    var state = Fixtures.found
    (state.channels, state.people) = (state.channels + state.channels, state.people + state.people)
    state.answer = SearchAnswer(query: state.query, scope: state.scope, hits: state.answer.hits + [state.answer.hits[0]], stage: .ended)
    #expect(state.found == Fixtures.found.found)
  }

  @Test func signsAloneAreNoSearch() { for query in ["?!", " ", ""] { #expect(!Fixtures.nothing(for: query).asks && !Fixtures.nothing(for: query).foundNothing) } }

  @Test func whatIsSearchedForIsNeverPrinted() {
    let state = SearchState(
      query: "zanzibar", scopes: [.channel(id: idOf("a"), name: "zanzibar")], scope: .everywhere, channels: [FoundChannel(id: idOf("b"), name: "zanzibar", server: "zanzibar")],
      answer: SearchAnswer(query: "zanzibar", scope: .everywhere, hits: [Hit(id: idOf("c"), author: .named("zanzibar"), place: .group(name: "zanzibar"), time: "1", excerpt: Fixtures.found.answer.hits[0].excerpt)], stage: .ended), since: "zanzibar")
    let printed = "\(state) \(SearchAction.search("zanzibar")) \(state.scopes[0]) \(state.answer.hits[0])"
    #expect(!printed.contains("zanzibar") && !printed.contains("saturday"), "\(printed)")
  }
}
