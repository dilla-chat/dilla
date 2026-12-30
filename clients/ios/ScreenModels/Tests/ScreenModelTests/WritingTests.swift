import ScreenModels
import Testing

/// The rules of the field, without a screen: what the field does in the same moment as a tap, and what it tells.
struct WritingTests {
  private let mira = Person(id: RemoteId("mira"), name: "Mira", handle: "mira", initials: "MI")
  private let general = FieldPlace.channel("general")
  private func field(_ text: String = "", editing: Editing? = nil, files: [FileCard] = [], writing: Int = 0, returned: [Returned] = []) -> OpenField {
    OpenField(text: text, place: general, editing: editing, files: files, writing: writing, returned: returned)
  }
  /// What a keyboard writes at the end, one unit after the other, and where the cursor stands then.
  private func typing(_ letters: String, into writing: inout Writing) -> [FieldAction] {
    letters.map { letter in
      let text = writing.text + String(letter)
      return writing.typed(text, selection: text.utf16.count..<text.utf16.count, isMarked: false)
    }.compactMap { $0 }
  }
  private func text(of action: FieldAction?) -> String? {
    switch action {
    case .edit(let written), .send(let written), .pick(_, _, let written): written.text
    default: nil
    }
  }

  @Test func everyLetterGoesOutAsItIsTyped() {
    var writing = Writing(field())
    #expect(typing("hey", into: &writing).map(text) == ["h", "he", "hey"])
  }

  @Test func theCursorIsCountedInCodePoints() {
    var writing = Writing(field())
    let text = "🧌 å"
    let action = writing.typed(text, selection: text.utf16.count..<text.utf16.count, isMarked: false)
    #expect(action == .edit(Written(text, cursor: 3)), "a troll is one, not two")
    #expect(writing.typed(text, selection: 0..<2, isMarked: false) == .edit(Written(text, cursor: nil)), "a selection has no cursor")
    #expect(writing.typed(text, selection: 4..<4, isMarked: true) == .edit(Written(text, cursor: nil)), "nor has a marked word")
  }

  @Test func untilTheFirstLetterTheFieldShowsTheState() {
    var writing = Writing(field("draft"))
    #expect(writing.shows(field("draft that came")).changed && writing.text == "draft that came")
    _ = typing("!", into: &writing)
    #expect(!writing.shows(field("other")).changed && writing.text == "draft that came!", "a text that comes back late, shortened or changed leaves the field alone")
  }

  @Test func anotherNumberBeginsAnotherText() {
    var writing = Writing(field("draft"))
    _ = typing("!", into: &writing)
    #expect(writing.shows(field("the old message", editing: .open, writing: 1)).changed)
    #expect(writing.text == "the old message" && writing.selection == 15..<15 && writing.written.writing == 1)
  }

  @Test func sendingEmptiesTheFieldAtOnce() {
    var writing = Writing(field())
    _ = typing("hi", into: &writing)
    #expect(writing.send(at: 0) == .send(Written("hi", cursor: 2)))
    #expect(writing.text.isEmpty && writing.send(at: 0.1) == nil, "a second tap has nothing to send")
    #expect(typing("x", into: &writing).map(text) == ["x"], "what is typed next is the next message")
  }

  @Test func aChangeStaysAndIsSentOnce() {
    let changing = field("changed", editing: .open, writing: 1)
    var writing = Writing(changing)
    #expect(writing.send(at: 0) != nil && writing.text == "changed")
    #expect(writing.send(at: 0.1) == nil, "two quick taps are one")
    #expect(writing.send(at: 1) != nil, "a later tap is another")
  }

  @Test func filesAloneAreSentOnce() {
    var writing = Writing(field(files: [.upload(id: "f", name: "map.jpg", picture: nil, .ready(size: "1 MB"), details: .notKnownYet)]))
    #expect(writing.send(at: 0) != nil && writing.send(at: 0.1) == nil)
  }

  // MARK: Picking

  private func picked(_ text: String, cursor: Int? = nil, _ suggestion: Suggestion? = nil) -> (String, FieldAction?) {
    var writing = Writing(field())
    let at = cursor ?? text.utf16.count
    _ = writing.typed(text, selection: at..<at, isMarked: false)
    let action = writing.pick(suggestion ?? .someone(mira))
    return (writing.text, action)
  }

  @Test func aPickTakesOnlyTheWordWithTheSign() {
    #expect(picked("hi @mi").0 == "hi @mira ")
    #expect(picked("hi @mi there", cursor: 6).0 == "hi @mira  there", "never beyond the cursor")
    #expect(picked("(@mi").0 == "(@mira ", "after an opener")
    #expect(picked("a@b.se").0 == "a@b.se@mira ", "a sign inside a word is none: it goes in at the cursor")
    #expect(picked("#gen", .channel(id: RemoteId("g"), name: "general")).0 == "#general ")
    #expect(picked(":gg", .ofEmoji(.sign("👍", name: "thumbs"))).0 == "👍 ")
    #expect(picked(":gg", .ofEmoji(.sign("👍", name: "gg"), typed: ":gg~2: ")).0 == ":gg~2: ")
  }

  @Test func aPickSaysWhereItStandsInCodePoints() {
    #expect(picked("🧌 @mi").1 == .pick(.someone(mira), at: 2, Written("🧌 @mira ", cursor: 8)))
  }

  @Test func aSecondTapOrALateListTakesNoOtherName() {
    var writing = Writing(field())
    _ = typing("hi @mi", into: &writing)
    #expect(writing.pick(.someone(mira)) != nil)
    #expect(writing.pick(.everyone) == nil && writing.text == "hi @mira ", "the list that is still there takes no name")
    _ = typing("and @", into: &writing)
    #expect(writing.pick(.everyone) != nil && writing.text == "hi @mira and @everyone ", "until the next sign")
  }

  /// The list can be older than the words: the word is the last one with a sign that the cursor was in.
  @Test func theNameIsTheLastWordTheCursorWasIn() {
    var writing = Writing(field())
    _ = typing("hi @mira are you there", into: &writing)
    #expect(writing.pick(.someone(mira)) != nil && writing.text == "hi @mira are you there", "the space behind it is there already")
    var other = Writing(field())
    _ = typing("hi @mi and", into: &other)
    #expect(other.pick(.someone(mira)) != nil && other.text == "hi @mira and")
  }

  // MARK: Given back

  @Test func whatComesBackStandsBeforeWhatIsTyped() {
    var writing = Writing(field())
    _ = typing("new", into: &writing)
    let (changed, told) = writing.shows(field(returned: [Returned(2, "second"), Returned(1, "first")]))
    #expect(changed && writing.text == "first\n\nsecond\n\nnew", "oldest first, as they were written")
    #expect(writing.selection == 18..<18, "the cursor stays where one was writing")
    #expect(told == .edit(Written("first\n\nsecond\n\nnew", cursor: 18, returned: 2)))
    #expect(!writing.shows(field(returned: [Returned(2, "second"), Returned(1, "first")])).changed, "once for each number")
  }

  @Test func whatComesBackWaitsForTheEndOfAWord() {
    var writing = Writing(field())
    _ = writing.typed("hel", selection: 3..<3, isMarked: true)
    #expect(!writing.shows(field(returned: [Returned(1, "old")])).changed && writing.text == "hel")
    #expect(writing.typed("hello", selection: 5..<5, isMarked: false) == .edit(Written("old\n\nhello", cursor: 10, returned: 1)))
  }

  @Test func whatComesBackDuringAChangeWaitsForTheDraft() {
    var writing = Writing(field("changed", editing: .open, writing: 1))
    #expect(!writing.shows(field("changed", editing: .open, writing: 1, returned: [Returned(1, "old")])).changed)
    #expect(writing.shows(field("draft", writing: 2, returned: [Returned(1, "old")])).told == .edit(Written("old\n\ndraft", cursor: 10, writing: 2, returned: 1)))
  }

  @Test func whatComesBackIntoAnEmptyFieldStandsAlone() {
    var writing = Writing(field())
    _ = writing.shows(field(returned: [Returned(1, "old")]))
    #expect(writing.text == "old")
  }

  /// The page is drawn with what was given back already there: its first look takes it in and says so, and what the state says then,
  /// before it has heard of that, does not take it away.
  @Test func whatWasGivenBackAsTheFieldOpensStaysAndIsTold() {
    let opened = field(returned: [Returned(1, "old")])
    var writing = Writing(opened)
    let first = writing.shows(opened)
    #expect(first.changed && first.told == .edit(Written("old", cursor: 3, returned: 1)))
    #expect(!writing.shows(opened).changed && writing.text == "old", "the state has not heard yet: its empty text writes nothing over it")
    #expect(writing.shows(opened).told == nil, "once for each number")
  }

  /// Its row offers to copy those words and to throw them away (f): Send must not make a new message of them.
  @Test func aChangeThatEndsWithoutAnotherNumberLeavesNoWordsToSend() {
    for editing: Editing in [.open, .failed(code: "E_NETWORK")] {
      var writing = Writing(field("raid tonight", editing: editing, writing: 1))
      _ = writing.shows(field("raid tonight", editing: editing, writing: 1))
      _ = typing("!", into: &writing)
      // The message was removed: the change goes, and the number stays.
      #expect(writing.shows(field("", writing: 1)).changed && writing.text.isEmpty, "\(editing)")
      #expect(writing.send(at: 0) == nil)
    }
  }

  /// A cursor or a selection that UIKit sets within one character, such as between the halves of an emoji, counts the whole character.
  @Test func aSelectionIsRoundedToWholeCharacters() {
    var writing = Writing(field())
    let text = "a👍🏽b" // 👍🏽 is four UTF-16 units, two code points and one character
    #expect(writing.typed(text, selection: 2..<2, isMarked: false) == .edit(Written(text, cursor: 3)))
    #expect(writing.selection == 5..<5)
    _ = writing.typed(text, selection: 3..<4, isMarked: false)
    #expect(writing.selection == 1..<5)
    _ = writing.typed(text, selection: 0..<1, isMarked: false)
    #expect(writing.selection == 0..<1)
  }

  @Test func whileAChangeIsSavedNothingIsSent() {
    #expect(!field("changed", editing: .saving).canSend && field("changed", editing: .failed(code: "E_NETWORK")).canSend && field("changed", editing: .open).canSend)
  }
}
