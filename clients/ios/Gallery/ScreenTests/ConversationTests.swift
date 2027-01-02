import ScreenFixtures
import ScreenModels
import SwiftUI
import Testing
import UIKit

@testable import DillaUI
@testable import Gallery

@MainActor @Suite(.serialized) struct ConversationTests {
  typealias Model = Played<ConversationState, InConversation>
  private static let mira = Person(Cast.mira), ada = Person(Cast.ada)

  private func open(_ state: ConversationState, text: Double = 1, size: CGSize = CGSize(width: 390, height: 844), reducedMotion: Bool = true, heard: Heard? = nil, isUnmoved: Bool = false) async -> (Model, Hosted) {
    let model = Model(state, next: Fixtures.onConversation)
    let page = await Hosted(ConversationState.screen(model), text: text, size: size, reducedMotion: reducedMotion, heard: heard)
    await page.settle()
    return (model, page)
  }
  private func long(_ count: Int = 100, older: ConversationRows.Older = .none, at start: ConversationRows.StartAt = .newest) -> ConversationState { Fixtures.longConversation(count, older: older, startAt: start) }
  private func change(_ model: Model, _ page: Hosted, _ change: (inout ConversationRows) -> Void) async {
    guard case .rows(var content) = model.state.content else { return }
    change(&content)
    model.state.content = .rows(content)
    await page.settle(frames: 8)
  }
  private func row(_ id: String, by author: Person = mira, _ text: String? = nil, marks: Set<MessageMark> = []) -> ConversationRow {
    .message(MessageRow(id: id, author: author, own: author.id == Self.ada.id, time: "20:30", body: .text([.plain(text ?? "message \(id)")]), marks: marks))
  }

  private func list(_ page: Hosted) throws -> UIScrollView { try #require(page.views(UIScrollView.self).first { !($0 is UITextView) }) }
  private func scroll(_ page: Hosted, by way: CGFloat) async throws {
    let list = try list(page)
    // As by a finger: of one that is moved at once SwiftUI does not know that somebody has scrolled.
    // The list is drawn upside down: up, to older ones, is further into the scroll view.
    var left = -way
    for _ in 0..<40 where abs(left) > 0.5 {
      let top = -list.adjustedContentInset.top, from = list.contentOffset.y, end = min(max(top, from + left), max(top, list.contentSize.height + list.adjustedContentInset.bottom - list.bounds.height))
      if abs(end - from) <= 0.5 { break }
      list.setContentOffset(CGPoint(x: 0, y: end), animated: true)
      await page.settle(frames: 24)
      left -= list.contentOffset.y - from
    }
    await page.settle(frames: 8)
  }
  /// How much of the list is below what is seen.
  private func below(_ page: Hosted) throws -> CGFloat {
    let list = try list(page)
    return list.contentOffset.y + list.adjustedContentInset.top
  }
  /// The messages as they are drawn, without what floats over their lower end. A reader's tree says of rows that were just made where they stood before.
  private func drawn(_ page: Hosted) throws -> (Picture, CGRect) {
    let list = try list(page), shown = list.convert(list.bounds, to: nil)
    // Not the scroll bar, which shows for a moment after each change.
    return (Picture(page), CGRect(x: shown.minX, y: shown.minY, width: shown.width - 12, height: shown.height - 110))
  }
  private func expectMoved(_ before: (Picture, CGRect), _ page: Hosted, by way: CGFloat = 0, _ why: Comment = "") throws {
    let now = Picture(page), share = try #require(now.share(of: before.0, in: before.1, movedBy: way), why)
    #expect(share >= 0.98, why)
  }
  private let jump = "viewing older messages · jump to present"

  // MARK: Where it opens

  @Test(arguments: [1, 40, 1000]) func itOpensAtTheNewest(count: Int) async throws {
    let (_, page) = await open(long(count))
    #expect(try abs(below(page)) <= 1)
    let field = try page.stop("Message #general").frame, drawn = Picture(page)
    #expect(drawn.share(of: drawn, in: CGRect(x: 0, y: field.minY - 80, width: 390, height: 66)) != nil, "few rows stand at the bottom too")
    #expect(!page.spoken.contains(jump))
  }

  @Test func itOpensAtTheLineOfTheNewMessages() async throws {
    var state = long()
    guard case .rows(var content) = state.content else { return }
    content.startAt = .new
    content.rows.insert(.new, at: 60)
    state.content = .rows(content)
    let (_, page) = await open(state), list = try list(page), shown = list.convert(list.bounds, to: nil)
    let line = try page.stop("New messages").frame
    #expect(line.minY >= shown.minY && line.maxY < shown.minY + shown.height / 3, "\(line) in \(shown)")
    // Less than a page is new: then the newest is at the bottom.
    content.rows.removeAll { $0 == .new }
    content.rows.insert(.new, at: content.rows.count - 2)
    state.content = .rows(content)
    let (_, other) = await open(state)
    #expect(try abs(below(other)) <= 1 && other.spoken.contains("New messages"))
  }

  @Test func itOpensAtAMessageAndTintsItForAMoment() async throws {
    let model = Model(long(at: .message(id: "m40"))), ends = Gate()
    let page = await Hosted(ConversationState.screen(model).environment(\.pause) { _ in await ends.wait() })
    await page.settle()
    let list = try list(page), shown = list.convert(list.bounds, to: nil)
    func ground() -> Bool { !Picture(page).places(of: Colors.ground.mix(with: Color(.sRGB, red: 90 / 255, green: 168 / 255, blue: 230 / 255), by: 0.22, in: .device), in: CGRect(x: 0, y: shown.midY - 10, width: 8, height: 20), within: 3).isEmpty }
    #expect(ground(), "it is in the middle, and tinted")
    ends.open()
    await page.settle(frames: 8)
    #expect(!ground())
    #expect(model.actions.contains(.atNewest(isThere: false)))
  }

  @Test func aMessageThatIsNotThereOpensAtTheNewest() async throws {
    let (_, page) = await open(long(at: .message(id: "nobody"))), (_, other) = await open(long(at: .new))
    #expect(try abs(below(page)) <= 1 && abs(below(other)) <= 1)
  }

  /// Led to a message that is not there, it is waited for while older ones may bring it. Once all of them have come it never comes: that is
  /// said once, over the foot of the list, for the time of a toast.
  @Test func aMessageThatNeverComesIsSaidOnce() async throws {
    let heard = Heard(), over = Gate(), gone = "That message is no longer available"
    let model = Model(long(older: .offered, at: .message(id: "nobody")))
    let page = await Hosted(ConversationState.screen(model).environment(\.pause) { _ in await over.wait() }, heard: heard)
    await page.settle()
    #expect(!heard.said.contains(gone) && !page.spoken.contains(gone), "older ones may still bring it")
    await change(model, page) { $0.older = .none }
    #expect(heard.said.filter { $0 == gone }.count == 1 && page.spoken.contains(gone))
    await change(model, page) { $0.rows.append(row("other")) }
    #expect(heard.said.filter { $0 == gone }.count == 1, "once")
    over.open()
    await page.settle(frames: 8)
    #expect(!page.spoken.contains(gone), "for the time of a toast")
    // Whoever has looked around meanwhile has given it up.
    let (other, reading) = await open(long(older: .offered, at: .message(id: "nobody")), heard: heard)
    try await scroll(reading, by: -600)
    await change(other, reading) { $0.older = .none }
    #expect(heard.said.filter { $0 == gone }.count == 1)
  }

  /// Another `number` leads to the same message again, wherever the reader is, and tints it again.
  @Test func anotherNumberLeadsThereAgain() async throws {
    let model = Model(long(at: .message(id: "m40"))), ends = Gate()
    let page = await Hosted(ConversationState.screen(model).environment(\.pause) { _ in await ends.wait() })
    await page.settle()
    let list = try list(page), shown = list.convert(list.bounds, to: nil)
    func tinted() -> Bool { !Picture(page).places(of: Colors.ground.mix(with: Color(.sRGB, red: 90 / 255, green: 168 / 255, blue: 230 / 255), by: 0.22, in: .device), in: CGRect(x: 0, y: shown.midY - 10, width: 8, height: 20), within: 3).isEmpty }
    ends.open()
    await page.settle(frames: 8)
    try await scroll(page, by: -1500)
    #expect(!tinted())
    let before = try drawn(page)
    await change(model, page) { $0.rows.append(row("new")) }
    try expectMoved(before, page, "a new message leads nowhere")
    let away = try below(page)
    ends.close()
    await change(model, page) { $0.startAt = .message(id: "m40", number: 1) }
    #expect(tinted(), "tinted again")
    #expect(try abs(below(page) - away) > 1000, "back down, in the middle")
    ends.open()
  }

  /// A search, a pin or a notification leads to it, and the rows around it come later.
  @Test func aMessageThatComesLateIsStillGoneTo() async throws {
    let late = row("late", "the one that was looked for")
    func come(_ model: Model, _ page: Hosted) async throws -> Bool {
      await change(model, page) { $0.rows.insert(late, at: 40) }
      return page.spoken.contains("Mira, 20:30 · the one that was looked for")
    }
    let (model, page) = await open(long(older: .offered, at: .message(id: "late")))
    #expect(try abs(below(page)) <= 1)
    #expect(try await come(model, page))
    let list = try list(page), shown = list.convert(list.bounds, to: nil)
    #expect(try abs(page.stop("Mira, 20:30").frame.midY - shown.midY) < 60, "in the middle")
    // Whoever has begun to write, or has looked around, stays.
    let (written, writing) = await open(long(older: .offered, at: .message(id: "late")))
    let field = try #require(writing.views(UITextView.self).first)
    field.becomeFirstResponder()
    field.insertText("a")
    await writing.settle()
    #expect(try await !come(written, writing) && abs(below(writing)) <= 1)
    let (other, reading) = await open(long(older: .offered, at: .message(id: "late")))
    let moved = try self.list(reading)
    moved.setContentOffset(CGPoint(x: 0, y: moved.contentOffset.y + 600), animated: true)
    for _ in 0..<60 { await reading.settle(frames: 1) }
    #expect(try await !come(other, reading) && abs(below(reading)) > 400)
  }

  /// A page draws only what the state holds, and keeps no words of its own.
  @Test func whatIsRemovedOrChangedLeavesTheOpenPage() async throws {
    let (model, page) = await open(ConversationState(id: Fixtures.channel.id, place: Fixtures.channel.place, content: .rows(ConversationRows([row("one", "a secret"), row("two", "before")])), field: Fixtures.channel.field))
    #expect(page.spoken.contains { $0.contains("a secret") } && page.spoken.contains { $0.contains("before") })
    await change(model, page) { $0.rows = [.message(MessageRow(id: "one", author: Self.mira, time: "20:30", body: .deleted)), self.row("two", "after")] }
    #expect(!page.spoken.contains { $0.contains("a secret") || $0.contains("before") } && page.spoken.contains { $0.contains("after") }, "\(page.spoken)")
  }

  /// Two people can have the same name. The page of the second begins anew, and says for which one something is meant.
  @Test func anotherConversationBeginsAnew() async throws {
    let heard = Heard(), (model, page) = await open(long(), heard: heard)
    try await scroll(page, by: -3000)
    #expect(page.spoken.contains(jump))
    model.sent = []
    model.state.id = idOf("another")
    guard case .rows(var content) = model.state.content else { return }
    content.rows.append(row("theirs"))
    model.state.content = .rows(content)
    await page.settle(frames: 8)
    #expect(try abs(below(page)) <= 1 && !page.spoken.contains(jump))
    #expect(heard.said == [], "what was there as it opened is not new")
    #expect(model.sent == [InConversation(idOf("another"), .atNewest(isThere: true))])
  }

  // MARK: What moves, and what does not

  @Test func nothingMovesWhenOlderOnesCome() async throws {
    let (model, page) = await open(long(older: .offered))
    try await scroll(page, by: -20_000)
    // Not the line that says that more are on their way: at the very top it gives way to them.
    let before = try drawn(page).0, area = try drawn(page).1.insetBy(dx: 0, dy: Sizes.olderLine).offsetBy(dx: 0, dy: Sizes.olderLine / 2)
    await change(model, page) { $0.older = .loading }
    try expectMoved((before, area), page, "loading")
    await change(model, page) { $0 = ConversationRows((0..<100).map { row("older\($0)", $0 % 3 == 0 ? String(repeating: "long ", count: 30) : nil) } + $0.rows, older: .offered) }
    try expectMoved((before, area), page, "they are there")
    await change(model, page) { $0.older = .none }
    try expectMoved((before, area), page, "nothing is older")
  }

  @Test func whoIsAtTheBottomSeesWhatComes() async throws {
    let (model, page) = await open(long())
    await change(model, page) { $0.rows.append(row("one")) }
    #expect(try abs(below(page)) <= 1 && page.spoken.contains("Mira, 20:30 · message one"))
    await change(model, page) { $0.rows += (0..<5).map { row("more\($0)", String(repeating: "long ", count: 30)) } }
    #expect(try abs(below(page)) <= 1)
    try await scroll(page, by: -30)
    await change(model, page) { $0.rows.append(row("near")) }
    #expect(try abs(below(page)) <= 1, "within one touch target of it")
    #expect(!page.spoken.contains(jump))
  }

  @Test(arguments: [80.0, 700, 3000]) func whoHasGoneUpStaysWhereTheyAre(way: Double) async throws {
    let (model, page) = await open(long())
    try await scroll(page, by: -way)
    let before = try drawn(page)
    await change(model, page) { $0.rows.append(row("one", String(repeating: "long ", count: 30))) }
    try expectMoved(before, page, "another one came")
    #expect(page.spoken.contains(jump))
    await change(model, page) { $0.rows.append(row("mine", by: Self.ada)) }
    try expectMoved(before, page, "their own, from another device")
    await change(model, page) { $0.rows.removeLast() }
    try expectMoved(before, page, "one was removed")
  }

  /// After a long time away hundreds come at once, and the oldest leave the page meanwhile: the row in sight is found by its key wherever
  /// it now is.
  @Test(arguments: [700.0, 3000]) func hundredsAtOnceMoveNobody(way: Double) async throws {
    let (model, page) = await open(long(600))
    try await scroll(page, by: -way)
    let before = try drawn(page)
    await change(model, page) { content in content.rows.append(contentsOf: (0..<300).map { row("many-\($0)", "one of many") }) }
    try expectMoved(before, page, "300 came")
    await change(model, page) { content in content.rows.removeFirst(150) }
    try expectMoved(before, page, "150 of the oldest left")
    await change(model, page) { content in
      content.rows.append(contentsOf: (900..<1200).map { row("many-\($0)", "one of many") })
      content.rows.removeFirst(30)
    }
    try expectMoved(before, page, "300 came and 30 of the oldest left")
    await change(model, page) { content in
      content.rows.append(contentsOf: (300..<600).map { row("many-\($0)", "one of many") })
      content.rows.removeFirst(40)
    }
    try expectMoved(before, page, "again")
  }

  @Test func whatWasSentFromHereIsSeen() async throws {
    let (model, page) = await open(long())
    try await scroll(page, by: -3000)
    await change(model, page) { $0.rows.append(row("mine", by: Self.ada, marks: [.sending])) }
    #expect(try abs(below(page)) <= 1 && page.spoken.contains { $0.contains("message mine") })
    await change(model, page) { $0.rows.append(row("next", by: Self.ada, marks: [.notSent])) }
    try await scroll(page, by: -3000)
    let before = try drawn(page)
    await change(model, page) { $0.rows.removeLast() }
    try expectMoved(before, page, "the last was discarded, and the one before is no new one")
    await change(model, page) { content in content.rows[content.rows.count - 1] = row("mine", by: Self.ada) }
    try expectMoved(before, page, "it was sent")
  }

  @Test func theKeyboardTakesItsRoomFromTheTop() async throws {
    for way in [0.0, 1500] {
      let (_, page) = await open(long())
      try await scroll(page, by: -way)
      let before = try drawn(page)
      // As the keyboard comes: the newest stays in sight all the way, with no jump.
      UIView.animate(withDuration: 0.25) {
        page.host.additionalSafeAreaInsets.bottom = 336
        page.host.view.layoutIfNeeded()
      }
      for _ in 0..<20 {
        await page.settle(frames: 1)
        #expect(try abs(below(page) - way) <= 1, "on the way")
      }
      await page.settle(frames: 8)
      // With it, the newest stands right on the field, whose own room below changes too.
      let raised = try list(page).convert(try list(page).bounds, to: nil).maxY - before.1.maxY - 110
      #expect(raised < -300)
      try expectMoved(before, page, by: raised, "\(way) up")
    }
  }

  /// The list gives the line its room, so whoever is at the newest message still sees it, and nobody else sees anything move.
  @Test(arguments: [0.0, 700]) func whoTypesHasALineBelowTheList(way: Double) async throws {
    let heard = Heard(), (model, page) = await open(long(), heard: heard)
    try await scroll(page, by: -way)
    let before = try drawn(page), high = try list(page).bounds.height
    model.sent = []
    for (typing, words) in [(Typing.one(name: Cast.bjorn.name), "Björn is typing…"), (.many, "Several people are typing…")] {
      model.state.typing = typing
      await page.settle(frames: 8)
      let line = try page.stop(words).frame, field = try page.stop("Message #general").frame, scroller = try list(page), list = scroller.convert(scroller.bounds, to: nil)
      #expect(abs(high - list.height - Sizes.typingLineHeight) <= 0.5 && line.minY >= list.maxY && line.maxY <= field.minY, "\(line) \(list) \(high)")
      if way == 0 { #expect(try abs(below(page)) <= 1) } else { try expectMoved(before, page, "somebody types") }
    }
    model.state.connection = .offline
    await page.settle(frames: 8)
    #expect(!page.spoken.contains { $0.contains("typing") }, "without a connection nobody is seen")
    model.state.connection = nil
    model.state.typing = nil
    await page.settle(frames: 8)
    if way == 0 { #expect(try abs(below(page)) <= 1) } else { try expectMoved(before, page, "nobody types") }
    #expect(model.sent.isEmpty && !heard.said.contains { $0.contains("typing") }, "\(model.sent)")
    let (_, empty) = await open(ConversationState(id: model.state.id, place: model.state.place, content: .rows(ConversationRows([])), field: model.state.field, typing: .many))
    #expect(empty.spoken.contains("Several people are typing…"))
  }

  @Test func aLongNameLeavesTheWordsInTheirLine() async throws {
    var state = long(3)
    state.typing = .one(name: String(repeating: "w", count: 60))
    let (_, page) = await open(state)
    #expect(page.spoken.contains("\(String(repeating: "w", count: 24))… is typing…"), "\(page.spoken)")
  }

  // MARK: The two ends

  @Test func olderOnesAreAskedForOnceForEachOldest() async throws {
    let heard = Heard(), (model, page) = await open(long(older: .offered), heard: heard)
    func asked() -> Int { model.actions.filter { $0 == .loadOlder }.count }
    #expect(asked() == 0, "they are far")
    try await scroll(page, by: -20_000)
    #expect(asked() == 1)
    try await scroll(page, by: 200)
    try await scroll(page, by: -200)
    #expect(asked() == 1)
    await change(model, page) { $0.older = .loading }
    await change(model, page) { $0.older = .offered }
    #expect(asked() == 2, "the answer brought none")
    let told = heard.said.count
    await change(model, page) { $0.older = .failed }
    #expect(asked() == 2, "a failure never leads straight back to it")
    #expect(page.spoken.contains("Older messages could not be loaded.") && heard.said.count == told + 1)
    try await page.press("Try again")
    #expect(asked() == 3)
    try await scroll(page, by: 1500)
    #expect(asked() == 3)
    try await scroll(page, by: -1500)
    #expect(asked() == 4, "it was out of sight and came back")
  }

  @Test func aShortPageAsksAtOnce() async throws {
    let (model, _) = await open(long(5, older: .offered))
    #expect(model.actions.filter { $0 == .loadOlder }.count == 1)
  }

  @Test func whetherSomebodyIsAtTheEndIsToldOnceAndAtEachChange() async throws {
    let (model, page) = await open(long())
    func told() -> [ConversationAction] { model.actions.filter { if case .atNewest = $0 { true } else { false } } }
    #expect(told() == [.atNewest(isThere: true)])
    try await scroll(page, by: -40)
    #expect(told().count == 1)
    try await scroll(page, by: -900)
    #expect(told() == [.atNewest(isThere: true), .atNewest(isThere: false)])
    try await page.press(jump)
    await page.settle(frames: 8)
    #expect(told() == [.atNewest(isThere: true), .atNewest(isThere: false), .atNewest(isThere: true)])
    #expect(try abs(below(page)) <= 1 && !page.spoken.contains(jump))
  }

  @Test func theWayBackIsThereFromThreeRowsUp() async throws {
    let (model, page) = await open(long())
    try await scroll(page, by: -60)
    #expect(!page.spoken.contains(jump), "a little up, and nothing came")
    try await scroll(page, by: -400)
    let at = try #require(page.spoken.firstIndex(of: jump)), first = try #require(page.spoken.firstIndex { $0.contains("20:11") })
    #expect(at < first, "before the messages")
    try await scroll(page, by: 400)
    #expect(!page.spoken.contains(jump))
    await change(model, page) { $0.rows.append(row("one")) }
    #expect(page.spoken.contains(jump), "something came that is not in sight")
  }

  // MARK: Drawn upside down, read and moved the right way up

  /// As the three fingers of someone who hears the page: on the message they are at, and else on what holds it.
  private func scrollByEar(_ page: Hosted, _ direction: UIAccessibilityScrollDirection) async throws -> Bool {
    var node: NSObject? = try #require(page.stops.last { $0.spoken.contains("20:11") }).element
    while let at = node {
      if at.accessibilityScroll(direction) {
        await page.settle(frames: 24)
        return true
      }
      node = (at as? UIView)?.superview ?? (at.responds(to: NSSelectorFromString("accessibilityContainer")) ? at.value(forKey: "accessibilityContainer") as? NSObject : nil)
    }
    return false
  }

  @Test func whoHearsThePageReadsTheOldestFirstAndGoesUpToOlderOnes() async throws {
    let (model, page) = await open(long())
    await change(model, page) { $0.rows += [self.row("earlier", "the earlier words"), self.row("later", "the later words")] }
    let earlier = try #require(page.spoken.firstIndex { $0.contains("the earlier words") }), later = try #require(page.spoken.firstIndex { $0.contains("the later words") })
    #expect(earlier < later, "oldest to newest, as they are seen")
    #expect(page.spoken.first == "Back to Midgard Crew", "it begins where every page begins: \(page.spoken.prefix(3))")
    #expect(try await scrollByEar(page, .up) && below(page) > 300, "up is to older ones")
    let up = try below(page)
    #expect(try await scrollByEar(page, .up) && below(page) > up + 300)
    #expect(try await scrollByEar(page, .down) && below(page) < up + 1, "and down again to the newer ones")
  }

  /// A row in the list is drawn as the same message is drawn on its own: the right way up.
  @Test func eachRowStandsTheRightWayUp() async throws {
    let message = MessageRow(id: "one", author: Self.mira, time: "20:30", body: .text([.plain("these words stand the right way up")]))
    let (_, page) = await open(ConversationState(id: Fixtures.channel.id, place: Fixtures.channel.place, content: .rows(ConversationRows([.message(message)])), field: Fixtures.channel.field))
    let alone = await Hosted(VStack { MessageView(message: message) { _ in }; Spacer() })
    let inList = try #require(page.stops.first { $0.spoken.contains("these words") }).frame, itself = try #require(alone.stops.first { $0.spoken.contains("these words") }).frame
    let drawn = Picture(page), best = stride(from: -6.0, through: 6, by: 0.5).compactMap { drawn.shapes(of: Picture(alone), in: itself.insetBy(dx: 0, dy: -4), movedBy: inList.minY - itself.minY + $0) }.max() ?? 0
    // The list's row stands at another fraction of a point, so some lines are smoothed otherwise: it matches at about 0.85. A row
    // upside down matches almost none (about 0.03).
    #expect(best >= 0.75, "\(best)")
  }

  @Test func theScrollBarStandsRightAndGoesTheRightWay() async throws {
    let (_, page) = await open(long())
    let list = try list(page), shown = list.convert(list.bounds, to: nil)
    func bar() async throws -> CGRect {
      list.flashScrollIndicators()
      await page.settle(frames: 2)
      let bars = list.subviews.filter { !$0.isHidden && $0.alpha > 0 && $0.bounds.height > $0.bounds.width * 2 && $0.bounds.width < 12 }
      return try #require(bars.first).convert(try #require(bars.first).bounds, to: nil)
    }
    let atNewest = try await bar()
    #expect(atNewest.maxX > shown.maxX - 12 && atNewest.midY > shown.midY, "at the newest, below on the right: \(atNewest) in \(shown)")
    try await scroll(page, by: -20_000)
    let atOldest = try await bar()
    #expect(atOldest.maxX > shown.maxX - 12 && atOldest.midY < shown.midY, "at the oldest, above on the right: \(atOldest) in \(shown)")
  }

  @Test func olderOnesComeAtTheTopAndTheWayBackIsAtTheBottom() async throws {
    let (_, page) = await open(long(older: .failed))
    try await scroll(page, by: -20_000)
    let shown = try list(page).convert(try list(page).bounds, to: nil), failed = try #require(page.stops.first { $0.traits.contains(.button) && $0.frame.minY >= shown.minY && $0.frame.maxY < shown.minY + 120 && !$0.spoken.contains("20:11") }, "\(page.spoken.prefix(6))").frame
    #expect(failed.minY >= shown.minY && failed.maxY < shown.minY + 120, "older ones are asked for at the top: \(failed)")
    let jump = try #require(page.stops.first { $0.spoken == self.jump }).frame, field = try page.stop("Message #general").frame
    #expect(jump.maxY <= field.minY && jump.minY > shown.maxY - 120, "the way back stands over the field: \(jump)")
  }

  @Test func onlyWhatIsNearIsBuilt() async throws {
    let (_, page) = await open(long(1000))
    #expect(page.stops.filter { $0.spoken.contains("20:11") }.count < 60)
  }

  // MARK: What is heard

  @Test func whatOthersWriteIsToldOnce() async throws {
    let heard = Heard(), (model, page) = await open(long(20), heard: heard)
    #expect(heard.said == [])
    await change(model, page) { $0.rows.append(row("one", "hello")) }
    await change(model, page) { $0.rows += [row("two"), row("three"), row("mine", by: Self.ada, marks: [.sending])] }
    #expect(heard.said == ["Mira: hello", "2 new messages"])
  }

  @Test func theFirstMessageOfAnEmptyPageIsTold() async throws {
    let heard = Heard(), (model, page) = await open(ConversationState(id: Fixtures.channel.id, place: Fixtures.channel.place, content: .rows(ConversationRows([])), field: Fixtures.channel.field), heard: heard)
    await change(model, page) { $0.rows.append(row("one", "hello")) }
    #expect(heard.said == ["Mira: hello"])
  }

  @Test func whatFailsIsTold() async throws {
    let heard = Heard(), (model, page) = await open(long(3), heard: heard)
    await change(model, page) { $0.rows += [row("a", by: Self.ada, marks: [.sending]), row("b", by: Self.ada, marks: [.sending]), row("c", by: Self.ada, marks: [.sending])] }
    #expect(heard.said == [])
    await change(model, page) { $0.rows[$0.rows.count - 3] = row("a", by: Self.ada, marks: [.notSent]) }
    #expect(heard.said == ["not sent"])
    await change(model, page) { $0.rows.replaceSubrange(($0.rows.count - 2)..., with: [row("b", by: Self.ada, marks: [.notSent]), row("c", by: Self.ada, marks: [.notSent])]) }
    #expect(heard.said == ["not sent", "2 failed"])
  }

  @Test func aPhoneThatIsLetBackInIsToldOnce() async throws {
    let heard = Heard()
    var state = long(3)
    let field = state.field
    state.field = .closed(.waitsToBeLetIn)
    let (model, page) = await open(state, heard: heard), waits = "This phone is waiting to be let back into this conversation."
    #expect(heard.said == ["\(waits) It rejoins by itself. Nobody has to add it."])
    let at = try #require(page.spoken.firstIndex { $0.hasPrefix(waits) }), last = try #require(page.spoken.lastIndex { $0.contains("20:11") })
    #expect(at > last && page.spoken.last == "You can write here again when this phone is back in.", "\(page.spoken)")
    model.state.field = field
    await page.settle()
    #expect(heard.said.count == 2 && heard.said.last == "This phone is back in. You can write here again." && !page.spoken.contains { $0.hasPrefix(waits) })
    model.state.field = .closed(.timedOut(until: "21:30"))
    await page.settle()
    model.state.field = field
    await page.settle()
    #expect(heard.said.count == 2, "it was stopped, and not out")
  }

  @Test func aSlowStartIsTold() async throws {
    let heard = Heard()
    var state = long(3)
    let there = state.content
    state.content = .loading(slow: false)
    let (model, page) = await open(state, heard: heard)
    #expect(heard.said == ["loading messages…"] && page.spoken.contains("loading messages…") && page.spoken.contains("Message #general"), "one can write already")
    model.state.content = .loading(slow: true)
    await page.settle()
    #expect(heard.said == ["loading messages…", "checking with the server…"])
    model.state.content = there
    await page.settle()
    #expect(heard.said.count == 2, "what was on the phone is not new")
  }

  // MARK: News

  @Test func theNewsLeadThereAndGoByThemselves() async throws {
    let heard = Heard(), over = Gate()
    var state = long()
    let model = Model(state)
    let page = await Hosted(ConversationState.screen(model).environment(\.pause) { _ in await over.wait() }, heard: heard)
    state.news = News(id: "1", person: Self.mira, title: "Mira", place: .channel(name: "loot", server: "Midgard Crew"), time: "now")
    model.state = state
    await page.settle(frames: 8)
    #expect(heard.said == ["Mira · #loot · Midgard Crew"])
    let line = "Mira · #loot · Midgard Crew · now", at = try #require(page.spoken.firstIndex(of: line)), first = try #require(page.spoken.firstIndex { $0.contains("20:11") })
    #expect(at < first)
    model.sent = []
    try await page.press(line)
    #expect(model.actions == [.openNews(id: "1")])
    // No action of their own, as in the list of the design: they go by themselves, or by a reader's two-finger scrub.
    #expect(try page.stop(line).element.accessibilityCustomActions?.isEmpty != false)
    #expect(try page.stop(line).element.accessibilityPerformEscape())
    over.open()
    await page.settle(frames: 8)
    #expect(model.actions == [.openNews(id: "1"), .newsGone(id: "1"), .newsGone(id: "1")])
  }

  /// The oldest row can be pulled out from under them.
  @Test(arguments: [1, 3.1]) func theNewsHideNothingForGood(text: Double) async throws {
    var state = long()
    state.news = News(id: "1", person: Self.mira, title: "Mira", place: .dm, time: "now")
    let (_, page) = await open(state, text: text)
    try await scroll(page, by: -60_000)
    let news = try #require(page.stops.first { $0.spoken.hasPrefix("Mira · Direct message") }).frame, first = try page.stop("Today").frame
    #expect(first.minY >= news.maxY, "\(first) under \(news)")
  }

  // MARK: Rows and bars

  @Test func aMessageOfAnUnknownKindSaysSo() async throws {
    let heard = Heard(), (model, page) = await open(long(3), heard: heard)
    await change(model, page) { $0.rows.append(.message(MessageRow(id: "x", author: Self.mira, time: "20:30", body: .text([])))) }
    #expect(page.spoken.contains("Mira, 20:30 · something this app cannot show") && heard.said == ["Mira: something this app cannot show"], "\(page.spoken)")
  }

  @Test func whatIsMissingIsNotDeletedAndLeadsNowhere() async throws {
    let message = MessageRow(id: "x", author: Self.mira, time: "20:30", body: .text([.plain("yes")]), replyTo: .missing, marks: [.fromArchive])
    let page = await Hosted(MessageView(message: message, onAction: { _ in })), stop = try #require(page.stops.first)
    #expect(stop.spoken == "Mira, 20:30 · yes · From your archive · the original message cannot be shown here", "\(stop.spoken)")
    #expect(stop.element.accessibilityCustomActions?.isEmpty != false)
  }

  @Test func whatIsOnThePageLeadsWhereItSays() async throws {
    let (model, page) = await open(Fixtures.channel)
    model.sent = []
    for name in ["Back to Midgard Crew", "Threads", "Channel info and members"] { try await page.press(name) }
    #expect(model.actions == [.back, .openThreads, .openInfo])
    let (other, dm) = await open(Fixtures.miraDm)
    other.sent = []
    for name in ["Back to messages", "Call Mira", "Conversation info"] { try await dm.press(name) }
    #expect(other.actions == [.back, .call, .openInfo])
  }

  /// Whatever the app still has of how they are.
  @Test func whoHasLeftIsNotCalledAndNotSeen() async throws {
    var state = Fixtures.miraDm
    #expect(await open(state).1.spoken.contains("Mira · @mira · online"))
    state.field = .closed(.hasLeft(name: "Mira"))
    let (_, page) = await open(state)
    #expect(page.spoken.contains("Mira · @mira") && !page.spoken.contains("Call Mira") && page.spoken.contains("Conversation info"), "\(page.spoken)")
  }

  /// With large letters the title has the header for itself. A reader has all of it.
  @Test func aLargeTitleStandsAlone() async throws {
    for state in [Fixtures.channel, Fixtures.miraDm] {
      let (_, page) = await open(state, text: 3.1), (_, other) = await open(state, text: 1.4), title = state.id == Fixtures.channel.id ? "general · Midgard Crew · 4 members" : "Mira · @mira · online"
      #expect(page.spoken.contains(title) && other.spoken.contains(title), "\(page.spoken)")
      let list = try list(page), top = list.convert(list.bounds, to: nil).minY - page.host.view.safeAreaInsets.top
      #expect(abs(top - 64) <= 1, "\(top)")
    }
  }

  @Test func aWaitingPageSaysThatOneMayWriteOnlyWhereOneMay() async throws {
    var state = long(1)
    state.content = .waitsForConnection
    let (model, page) = await open(state)
    #expect(page.spoken.contains { $0.contains("You can write now") })
    model.state.field = .closed(.mayNotWrite(channel: "x"))
    await page.settle()
    #expect(!page.spoken.contains { $0.contains("You can write now") } && page.spoken.contains { $0.hasPrefix("Messages show as soon as") })
  }

  /// A page that could not be shown says why, never as empty and never as waiting; Try again only where it may help, and the field
  /// only where something can be written (round 5's states).
  @Test func aFailedPageSaysWhyAndOffersOnlyWhatMayHelp() async throws {
    let (model, page) = await open(ConversationState(id: Fixtures.channel.id, place: Fixtures.channel.place, content: .failed(.couldNotLoad(canTryAgain: true)), field: Fixtures.channel.field))
    #expect(page.spoken.contains("The messages could not be loaded.") && page.spoken.contains("You can write now; it is sent later."), "\(page.spoken)")
    #expect(!page.spoken.contains { $0.contains("nothing here yet") || $0.contains("Checking with the server") }, "\(page.spoken)")
    #expect(page.spoken.contains("Message #general"), "the field stays")
    try await page.press("Try again")
    #expect(model.actions.contains(.tryAgain))
    model.state.content = .failed(.couldNotLoad(canTryAgain: false))
    await page.settle()
    #expect(!page.spoken.contains("Try again"), "\(page.spoken)")

    model.state.content = .failed(.refused)
    await page.settle()
    #expect(page.spoken.contains { $0.hasSuffix("refused this channel’s messages.") } && page.spoken.contains { $0.hasPrefix("Trying again does not change that.") }, "\(page.spoken)")
    #expect(!page.spoken.contains("Try again") && !page.spoken.contains("Contact the host") && !page.spoken.contains("Message #general"), "nothing to press: \(page.spoken)")

    model.state.content = .failed(.didNotPass)
    await page.settle()
    #expect(page.spoken.contains("These messages did not pass Dilla’s check.") && !page.spoken.contains("Message #general"), "\(page.spoken)")
    try await page.press("Contact the host")
    #expect(model.actions.last == .openInfo)
  }

  /// A phone that waits to be let back in, with nothing of the conversation on it, says so in its place, and the field says when.
  @Test func aPhoneThatWaitsToBeLetBackInSaysSo() async throws {
    let (_, page) = await open(ConversationState(id: Fixtures.channel.id, place: Fixtures.channel.place, content: .rows(ConversationRows([])), field: .closed(.waitsToBeLetIn)))
    #expect(page.spoken.contains("This phone is waiting to be let back into this conversation."), "\(page.spoken)")
    #expect(page.spoken.contains { $0.hasSuffix("Messages show when it is back in.") }, "\(page.spoken)")
    #expect(page.spoken.contains { $0.hasPrefix("You can write here again") }, "\(page.spoken)")
    #expect(page.spoken.filter { $0.contains("This phone is waiting to be let back") }.count == 1, "said once: \(page.spoken)")
  }

  @Test func anEmptyPageSaysWhatItKnows() async throws {
    let (model, page) = await open(ConversationState(id: Fixtures.channel.id, place: Fixtures.channel.place, content: .rows(ConversationRows([])), field: Fixtures.channel.field))
    #expect(page.spoken.contains("Messages sent before this device joined are not shown."))
    await change(model, page) { $0.joinedLater = false }
    #expect(page.spoken.contains { $0.contains("Welcome to") && $0.contains("This is where the channel begins.") && $0.contains("nothing here yet.") }, "\(page.spoken)")
    let before = try #require(page.stops.first { $0.spoken.contains("Welcome to") }).frame, field = try page.stop("Message #general").frame
    #expect(before.maxY < field.minY && before.maxY > field.minY - 60, "at the foot")
    await change(model, page) { $0.rows = [.beginning, self.row("one", "hello")] }
    let after = try #require(page.stops.first { $0.spoken.contains("Welcome to") })
    #expect(try !after.spoken.contains("nothing here yet.") && page.stop("Mira, 20:30").frame.minY >= after.frame.maxY)
    let (_, person) = await open(ConversationState(id: Fixtures.miraDm.id, place: Fixtures.miraDm.place, content: .rows(ConversationRows([], joinedLater: false)), field: Fixtures.miraDm.field))
    #expect(person.spoken.contains { $0.contains("Mira") && $0.contains("@mira") && $0.contains("This is the start of your conversation.") }, "\(person.spoken)")
  }

  /// A phone on its side leaves more to the messages. A keyboard does not make a window low.
  @Test func aLowWindowHasLowBars() async throws {
    var state = Fixtures.channel
    state.callBar = CallBar(place: .room(name: "Lounge", server: "Midgard Crew"), state: .connected)
    func shown(_ size: CGSize, keyboard: CGFloat = 0, text: Double = 1) async throws -> CGFloat {
      let page = await Hosted(ConversationState.screen(Model(state)), text: text, size: size, keyboard: keyboard)
      await page.settle()
      return try list(page).bounds.height
    }
    let low = try await shown(CGSize(width: 844, height: 390)), high = try await shown(CGSize(width: 844, height: 501))
    #expect(low == 390 - 2 * 44 - (501 - high - (Sizes.header + Sizes.callBar)), "\(low) and \(high)")
    let phone = try await shown(CGSize(width: 390, height: 640)), typing = try await shown(CGSize(width: 390, height: 640), keyboard: 260)
    #expect(phone - typing == 260)
  }

  /// No line is longer than 72 letters.
  @Test func aLineIsNotTooLongToRead() async throws {
    var state = long(1)
    state.content = .rows(ConversationRows([row("x", String(repeating: "m", count: 72) + " " + String(repeating: "n", count: 72))]))
    let (_, page) = await open(state, size: CGSize(width: 1000, height: 700))
    let places = Picture(page).places(of: Colors.textBody, in: CGRect(x: 0, y: 300, width: 1000, height: 300), within: 40).map(\.x)
    #expect(try #require(places.max()) <= Sizes.railIndent + 72 * 0.6 * DillaUI.`Type`.messageBody.size + 1)
  }
}

extension Played where Action == InConversation {
  var actions: [ConversationAction] { sent.map(\.action) }
}

/// Seconds that pass when a test says so.
@MainActor final class Gate {
  private var isOpen = false
  private var waiting: [CheckedContinuation<Void, Never>] = []
  func wait() async { if !isOpen { await withCheckedContinuation { waiting.append($0) } } }
  func open() {
    isOpen = true
    waiting.forEach { $0.resume() }
    waiting = []
  }
  /// Those that wait from now on wait again.
  func close() { isOpen = false }
}
