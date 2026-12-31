import Testing

import ScreenFixtures
import ScreenModels

@Suite struct ConversationTests {
  private let ada = Person(Cast.ada), mira = Person(Cast.mira)

  private func said(_ id: String, _ body: MessageBody? = nil, by author: Person? = nil, files: [FileCard] = [], marks: Set<MessageMark> = []) -> ConversationRow {
    let author = author ?? mira
    return .message(MessageRow(id: id, author: author, own: author.id == ada.id, time: "20:11", body: body ?? .text([.plain(id)]), files: files, marks: marks))
  }
  private func own(_ id: String, _ marks: Set<MessageMark> = []) -> ConversationRow { said(id, by: ada, marks: marks) }

  @Test func nobodyIsSeenTypingWithoutAConnection() {
    var state = Fixtures.channel
    #expect(state.seenTyping == .one(name: Cast.bjorn.name))
    state.connection = .catchingUp
    #expect(state.seenTyping == nil)
  }

  // MARK: What is told

  /// What each of these pages, one after the other, has to say.
  private func told(_ pages: [ConversationRow]...) -> [String?] {
    var hearing = Hearing()
    return pages.map { rows in
      switch hearing.after(rows) {
      case nil: nil
      case .many(let count): "\(count)"
      case .one(let author, let excerpt): if case .text(let words) = excerpt.kind { "\(author): \(words)" } else { excerpt.kind == .hidden ? "\(author): hidden" : "\(author): \(excerpt.kind)" }
      }
    }
  }

  @Test func whatWasThereIsNotNewAndWhatComesIsToldOnce() {
    let first = [said("a"), said("b")]
    #expect(told(first, first + [said("c")], first + [said("c")], first + [said("c"), said("d"), said("e")]) == [nil, "Mira: c", nil, "2"])
    #expect(told([], [said("a")]) == [nil, "Mira: a"], "the first of an empty conversation")
  }

  @Test func ownOnesAreNotToldAndDoNotHideOthers() {
    let waits = own("mine", [.waitingForConnection])
    #expect(told([said("a"), waits], [said("a"), said("b"), waits], [said("a"), said("b"), waits, own("x")]) == [nil, "Mira: b", nil])
  }

  @Test func olderOnesAndWhatIsLeftAreNotNew() {
    #expect(told([said("c"), said("d")], [said("a"), said("b"), said("c"), said("d")]) == [nil, nil], "older ones came")
    #expect(told([said("a"), said("b"), said("c")], [said("a"), said("b")]) == [nil, nil], "the last one went")
    #expect(told([own("mine")], [said("a"), own("mine")]) == [nil, nil], "older ones above one's own alone")
    #expect(told([said("a")], [said("a", .text([.plain("changed")]))]) == [nil, nil], "an edit")
  }

  /// What others wrote is known by its last 50: one more of them gone, and the one before is taken for new.
  @Test func theLastFiftyOfOthersAreKnown() {
    let sixty = (0..<60).map { said("m\($0)") }
    #expect(told(sixty, Array(sixty.prefix(11)) + [said("x")]) == [nil, "Mira: x"], "49 of the 50 newest went")
    #expect(told(sixty, Array(sixty.prefix(10)) + [said("x")]) == [nil, "11"], "all 50 went")
  }

  /// Once told, a message is not told again: an edit that hides its words, or its removal, says nothing more. What was said cannot be
  /// taken back on iOS; what comes after leaves it out.
  @Test func anEditThatHidesItsWordsSaysNothingMore() {
    let first = [said("a")], came = first + [said("b")], hidden = first + [said("b", .text([.spoiler("b")]))]
    #expect(told(first, came, hidden) == [nil, "Mira: b", nil], "hidden")
    #expect(told(first, came, first + [said("b", .deleted)], first) == [nil, "Mira: b", nil, nil], "removed, then gone")
    #expect(told(first, came, hidden, hidden + [said("c")]) == [nil, "Mira: b", nil, "Mira: c"], "what comes next is told alone")
  }

  @Test func whatHasNothingToSayIsNotTold() {
    let first = [said("a")], picture = FileCard.picture(id: "p", PictureRef(id: "p"), .ready)
    func says(_ body: MessageBody, _ files: [FileCard] = []) -> String? { told(first, first + [said("b", body, files: files)])[1] }
    #expect(says(.deleted) == nil && says(.unreadable) == nil && says(.blocked(shown: nil)) == nil)
    #expect(says(.text([.plain("the "), .spoiler("boss")])) == "Mira: hidden")
    #expect(says(.text([]), [picture, picture])?.contains("pictures") == true && says(.text([]))?.contains("other") == true)
    #expect(told(first, first + [said("b", .deleted), said("c")])[1] == "Mira: c", "one of two has something to say")
  }

  // MARK: Without a text

  @Test func aMessageWithNothingInItIsUnknown() throws {
    func row(_ body: MessageBody, files: [FileCard] = [], preview: LinkPreview? = nil) -> MessageRow { MessageRow(id: "1", author: mira, time: "", body: body, files: files, preview: preview) }
    let file = FileCard.file(id: "f", name: "x", about: "", .ready), picture = FileCard.picture(id: "p", PictureRef(id: "p"), .ready), link = try #require(Link.of("https://maps.midgard.example"))
    for body in [MessageBody.text([]), .text([.plain(" \n")]), .blocked(shown: [])] { #expect(row(body).isUnknown) }
    for known in [row(.text([.plain("x")])), row(.text([]), files: [file]), row(.text([]), preview: LinkPreview(link: link, title: "x")), row(.deleted), row(.unreadable), row(.blocked(shown: nil))] { #expect(!known.isUnknown) }
    #expect(row(.text([])).holds == .other && row(.text([]), files: [picture, picture]).holds == .pictures(2) && row(.text([]), files: [picture, file]).holds == .files(2))
    #expect(row(.deleted).holds == nil && row(.unreadable).holds == nil)
  }

  @Test func onlyWhatWasWrittenHereAndIsLastIsOnItsWay() {
    #expect([own("a", [.sending]), said("b"), own("c", [.notSent]), own("d", [.sending])].onTheirWay == ["d", "c"])
    #expect([own("a", [.sending]), own("b")].onTheirWay == [])
    #expect([own("a", [.sending]), said("b", marks: [.sending])].onTheirWay == [])
  }

  /// A name ends after so many code points, and not in the middle of what is left.
  @Test func aLongNameIsCut() {
    #expect(String(repeating: "a", count: 24).cut(to: 24).count == 24)
    #expect(String(repeating: "a", count: 25).cut(to: 24) == String(repeating: "a", count: 24) + "…")
    #expect("abc def".cut(to: 4) == "abc…")
    #expect(String(repeating: "👩‍👩‍👧", count: 10).cut(to: 24).unicodeScalars.count <= 25)
  }

  @Test func aFailureIsToldOnceAndAgainAfterAnotherTry() {
    func rows(_ marks: [String: MessageMark]) -> [ConversationRow] {
      ["a", "b", "c", "d"].map { .message(MessageRow(id: $0, author: Person(Cast.ada), own: true, time: "20:00", body: .text([.plain("x")]), marks: marks[$0].map { [$0] } ?? [])) }
    }
    var failing = Failing()
    #expect(failing.after(rows(["a": .notSent])) == 0, "it had failed before")
    #expect(failing.after(rows(["a": .notSent, "b": .sending])) == 0)
    #expect(failing.after(rows(["a": .notSent, "b": .notSent])) == 1)
    #expect(failing.after(rows(["a": .notSent, "b": .notSent])) == 0)
    #expect(failing.after(rows(["a": .sending, "b": .notSent])) == 0)
    #expect(failing.after(rows(["a": .notSent, "b": .notSent, "c": .notSent])) == 2)
    let older = ConversationRow.message(MessageRow(id: "0", author: Person(Cast.ada), own: true, time: "19:00", body: .text([.plain("x")]), marks: [.notSent]))
    #expect(failing.after([older] + rows(["a": .notSent, "b": .notSent, "c": .notSent])) == 0, "it was loaded")
  }
}
