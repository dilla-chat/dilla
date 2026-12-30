import ScreenFixtures
import ScreenModels
import SwiftUI
import Testing
import UIKit

@testable import DillaUI
@testable import Gallery

/// What lies over a conversation (part b): the ways to attach, a file that is too large, and every emoji. The field underneath keeps its words.
@MainActor @Suite(.serialized) struct SheetsOverAConversationTests {
  typealias Model = Played<ConversationState, InConversation>

  private func open(_ id: String, _ change: (inout ConversationState) -> Void = { _ in }) async throws -> (Model, Hosted) {
    var state = try #require(Fixtures.named(id)?.model().anyState as? ConversationState)
    change(&state)
    let model = Model(state, next: Fixtures.onConversation)
    let page = await Hosted(ConversationState.screen(model))
    await page.settle()
    return (model, page)
  }
  /// What the sheet and the field said: the list says where it stands as it opens.
  private func sent(_ model: Model) -> [ConversationAction] { model.sent.map(\.action).filter { if case .atNewest = $0 { false } else { true } } }

  @Test func underASheetTheFieldKeepsItsWordsAndTakesNoLetters() async throws {
    let (model, page) = try await open("E-2.3") { $0.field = .open(OpenField(text: "half a thought", place: .dm(Cast.mira.name))) }
    let field = try #require(page.views(UITextView.self).first)
    field.insertText("!")
    await page.settle()
    #expect(field.text == "half a thought" && !sent(model).contains { if case .field = $0 { true } else { false } })
    try await page.press("Photos")
    #expect(sent(model).last == .attach(.photos) && model.state.sheet == nil)
    #expect(field.becomeFirstResponder())
    field.insertText("!")
    await page.settle()
    #expect(field.text == "half a thought!" && sent(model).last == .field(.edit(Written("half a thought!", cursor: 15))))
  }

  @Test func aRefusedCameraLeadsToTheSettings() async throws {
    let (model, page) = try await open("44-2.1")
    #expect(page.spoken.contains("Camera · The camera is blocked. Allow Dilla to use the camera in the system settings, or choose from your photos. · blocked · open Settings"), "\(page.spoken)")
    try await page.press("Camera")
    #expect(sent(model) == [.openSettings])
    let (other, open) = try await self.open("E-2.3")
    try await open.press("Camera")
    #expect(sent(other) == [.attach(.camera)])
  }

  @Test func aFileTooLargeOffersASmallerOneOnlyWhereOneCanBeMade() async throws {
    let (model, page) = try await open("E-2.2")
    try await page.press("Send a smaller version · about 18 MB")
    #expect(sent(model) == [.sendSmaller(file: "video")])
    let (none, without) = try await open("E-2.2") { $0.sheet = .tooLarge(file: "video", name: Cast.Files.tooLarge, size: "212 MB", smaller: nil) }
    #expect(without.spoken == ["troll-fight.mov is 212 MB", "Files over 25 MB can’t be sent", "Don’t send it"], "\(without.spoken)")
    try await without.press("Don’t send it")
    #expect(sent(none) == [.closeSheet])
  }

  /// The emoji for a message that cannot be reacted to any more have nothing left to be about.
  @Test func theEmojiOfAMessageThatTakesNoReactionAreNotDrawn() async throws {
    let (model, page) = try await open("E-1.3")
    #expect(page.spoken.first == "Emoji")
    // The same message, now one of those that take no reaction.
    let retry = MessageRow(id: "retry", author: Person(Cast.mira), time: "19:58", body: .text([.plain(Cast.Messages.sealedCommand)]), actions: [.copyText])
    model.state.content = .rows(ConversationRows([.day(id: "today", day: "Today"), .message(retry)]))
    await page.settle()
    #expect(!page.spoken.contains("Emoji") && page.spoken.contains("Back to messages"), "\(page.spoken)")
  }

  @Test func aReaderMakesTheEmojiSheetFullAndHalfAgain() async throws {
    let (_, page) = try await open("E-1.3")
    let search = { try page.stop("Search emoji").frame.minY }
    let half = try search()
    let size = try page.stop("Sheet size")
    #expect(size.value == "Half")
    let expand = try #require(size.element.accessibilityCustomActions?.first { $0.name == "Expand" })
    _ = expand.actionHandler?(expand)
    await page.settle()
    #expect(try page.stop("Sheet size").value == "Full" && search() < half - 100, "it grows up to the full height")
    let collapse = try #require(try page.stop("Sheet size").element.accessibilityCustomActions?.first { $0.name == "Collapse" })
    _ = collapse.actionHandler?(collapse)
    await page.settle()
    let back = try search()
    #expect(try page.stop("Sheet size").value == "Half" && abs(back - half) < 1, "with less motion it is there at once: \(half) \(back)")
  }

  @Test func whereAPictureMayStillTellWhereItWasTakenNothingSaysOtherwise() async throws {
    let cleaned = "The place it was taken and other hidden details are removed."
    // The too-large video of E-2.1 is not known to be cleaned, so the tray says nothing; without it, the two photos are.
    #expect(!(try await open("E-2.1").1.spoken.contains(cleaned)), "a too-large video is not known to be cleaned")
    let (_, page) = try await open("E-2.1") {
      guard case .open(var field) = $0.field else { return }
      field.files.remove(at: 2)
      $0.field = .open(field)
    }
    #expect(page.spoken.contains(cleaned), "\(page.spoken)")
    let (_, other) = try await open("E-2.1") {
      guard case .open(var field) = $0.field else { return }
      field.files.remove(at: 2)
      field.files[1] = .upload(id: "sunset", name: Cast.Files.sunset, picture: PictureRef(id: "sunset"), .failed(code: Cast.Technical.otherError), details: .kept)
      $0.field = .open(field)
    }
    #expect(!other.spoken.contains(cleaned), "\(other.spoken)")
    // A video, and a photo whose preview has not come yet, are not left out because they have no picture.
    for (name, details) in [(Cast.Files.video, HiddenDetails.kept), (Cast.Files.map, .notKnownYet)] {
      let (_, beside) = try await open("E-2.1") {
        guard case .open(var field) = $0.field else { return }
        field.files[2] = .upload(id: "other", name: name, picture: nil, .uploading(Progress(done: 1, total: 4)), details: details)
        $0.field = .open(field)
      }
      #expect(!beside.spoken.contains(cleaned), "\(name): \(beside.spoken)")
    }
  }
}
