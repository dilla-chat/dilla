@testable import DillaUI
import ScreenModels
import SwiftUI
import Testing
import UIKit

/// The field has the words, and the view-model follows (part b): what the field does in the same moment as a tap, and what a reader hears.
@MainActor @Suite(.serialized) struct WritingTests {
  private let mira = Person(id: "mira", name: "Mira", handle: "mira", initials: "MI")
  private func open(_ field: OpenField, heard: Heard? = nil) async throws -> (Played<FieldState, FieldAction>, Hosted, UITextView) {
    let model = Played<FieldState, FieldAction>(.open(field))
    let page = await Hosted(Watched(model: model) { MessageField(state: $0, onAction: $1) }, heard: heard)
    let view = try #require(page.views(UITextView.self).first)
    #expect(view.becomeFirstResponder())
    return (model, page, view)
  }
  private func general(_ text: String = "", suggestions: [Suggestion] = [], editing: Editing? = nil, writing: Int = 0, returned: [Returned] = []) -> OpenField {
    OpenField(text: text, place: .channel("general"), editing: editing, suggestions: suggestions, writing: writing, returned: returned)
  }
  private func type(_ letters: String, into view: UITextView, _ page: Hosted) async {
    for letter in letters { view.insertText(String(letter)) }
    await page.settle()
  }

  @Test func eachLetterGoesOutAndTheStateDoesNotWriteOverTheField() async throws {
    let (model, page, view) = try await open(general())
    await type("hey", into: view, page)
    #expect(model.sent == ["h", "he", "hey"].map { .edit(Written($0, cursor: $0.count)) })
    // A text that comes back late, shortened or otherwise changed leaves the field and its cursor alone.
    model.state = .open(general("he"))
    await page.settle()
    #expect(view.text == "hey" && view.selectedRange == NSRange(location: 3, length: 0))
  }

  @Test func sendingEmptiesTheFieldAtOnce() async throws {
    let (model, page, view) = try await open(general())
    await type("hi", into: view, page)
    try await page.press("Send")
    // The state still says "hi": the field is empty all the same, and what is typed next is the next message.
    #expect(model.sent.last == .send(Written("hi", cursor: 2)) && view.text.isEmpty)
    await type("x", into: view, page)
    #expect(model.sent.last == .edit(Written("x", cursor: 1)))
  }

  @Test func anotherNumberBeginsAnotherText() async throws {
    let (model, page, view) = try await open(general("draft"))
    await type("!", into: view, page)
    model.state = .open(general("raid tonight", editing: .open, writing: 1))
    await page.settle()
    #expect(view.text == "raid tonight" && view.selectedRange == NSRange(location: 12, length: 0))
    await type("?", into: view, page)
    #expect(model.sent.last == .edit(Written("raid tonight?", cursor: 13, writing: 1)))
  }

  @Test func whatComesBackStandsBeforeTheWordsAndIsToldOnce() async throws {
    let (model, page, view) = try await open(general())
    await type("new", into: view, page)
    model.state = .open(general("new", returned: [Returned(2, "second"), Returned(1, "first")]))
    await page.settle()
    #expect(view.text == "first\n\nsecond\n\nnew" && view.selectedRange == NSRange(location: 18, length: 0))
    #expect(model.sent.last == .edit(Written("first\n\nsecond\n\nnew", cursor: 18, returned: 2)))
    let told = model.sent.count
    model.state = .open(general("first\n\nsecond\n\nnew", returned: [Returned(2, "second"), Returned(1, "first")]))
    await page.settle()
    #expect(model.sent.count == told && view.text == "first\n\nsecond\n\nnew", "once for each number")
  }

  /// It would break off the word that the keyboard is in the middle of, and a dictation could write it again.
  /// Drawn with what was given back already in the state: the first draw takes it in and tells it, and nothing takes it away again.
  @Test func whatWasGivenBackAsThePageOpensIsThere() async throws {
    let (model, page, view) = try await open(general(returned: [Returned(1, "old")]))
    #expect(view.text == "old" && model.sent == [.edit(Written("old", cursor: 3, returned: 1))])
    model.state = .open(general(returned: [Returned(1, "old")]))
    await page.settle()
    #expect(view.text == "old" && model.sent.count == 1)
  }

  @Test func aCursorWithinAnEmojiStandsBehindIt() async throws {
    let (model, page, view) = try await open(general())
    await type("a👍🏽", into: view, page)
    let sent = model.sent.count
    // As a finger puts it there: setting it in code tells no delegate.
    view.selectedRange = NSRange(location: 2, length: 0)
    view.delegate?.textViewDidChangeSelection?(view)
    await page.settle()
    #expect(view.selectedRange == NSRange(location: 5, length: 0) && model.sent.count == sent, "\(view.selectedRange) \(model.sent)")
  }

  @Test func whatComesBackWaitsForTheEndOfAWord() async throws {
    let (model, page, view) = try await open(general())
    view.setMarkedText("hel", selectedRange: NSRange(location: 3, length: 0))
    await page.settle()
    model.state = .open(general(returned: [Returned(1, "old")]))
    await page.settle()
    #expect(view.text == "hel")
    view.unmarkText()
    await page.settle()
    #expect(view.text == "old\n\nhel" && model.sent.last == .edit(Written("old\n\nhel", cursor: 8, returned: 1)))
  }

  @Test func aPickTakesTheWordWithTheSignAndIsToldOnce() async throws {
    let heard = Heard()
    let (model, page, view) = try await open(general(), heard: heard)
    await type("hi @mi", into: view, page)
    model.state = .open(general("hi @mi", suggestions: [.someone(mira), .everyone]))
    await page.settle()
    #expect(heard.said.filter { $0 == "2 to pick from" }.count == 1)
    model.state = .open(general("hi @mi", suggestions: [.someone(mira)]))
    await page.settle()
    #expect(heard.said.filter { $0.hasSuffix("to pick from") }.count == 1, "not again as it gets shorter")
    try await page.press("Mira · @mira")
    #expect(view.text == "hi @mira " && model.sent.last == .pick(.someone(mira), at: 3, Written("hi @mira ", cursor: 9)))
    try await page.press("Mira · @mira")
    #expect(view.text == "hi @mira ", "a list that is still there takes no other name")
  }

  @Test func aChangeThatWasNotSavedKeepsItsWords() async throws {
    let (model, page, view) = try await open(general("raid tonight", editing: .open, writing: 1))
    try await page.press("Send")
    #expect(view.text == "raid tonight", "a changed message stays until the state shows something else")
    model.state = .open(general("raid tonight", editing: .saving, writing: 1))
    await page.settle()
    view.insertText("!")
    await page.settle()
    let isOff = (try page.isOff("Send"), try page.isOff("Cancel"))
    #expect(view.text == "raid tonight" && isOff.0 && isOff.1, "while it is saved nothing can be typed, sent or cancelled")
    let heard = Heard()
    let other = await Hosted(Watched(model: model) { MessageField(state: $0, onAction: $1) }, heard: heard)
    model.state = .open(general("raid tonight", editing: .failed(code: "E_NETWORK"), writing: 1))
    await other.settle()
    #expect(other.spoken.contains("Your change was not saved (E_NETWORK)."), "\(other.spoken)")
    #expect(heard.said.contains("Your change was not saved (E_NETWORK)."), "the strip's change is told")
    #expect(try !other.isOff("Send"))
  }
}
