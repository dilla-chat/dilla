import ScreenFixtures
import ScreenModels
import SwiftUI
import Testing
import UIKit

@testable import DillaUI

@MainActor @Suite(.serialized) struct DmsTests {
  private let mira = idOf("dm-mira")

  private func dms(_ change: (inout DmsState) -> Void = { _ in }) -> Played<DmsState, DmsAction> {
    var state = Fixtures.conversations
    change(&state)
    return Played(state)
  }
  private func whom(_ change: (inout NewDmState) -> Void = { _ in }) -> Played<NewDmState, NewDmAction> {
    var state = Fixtures.everybody
    change(&state)
    return Played(state)
  }
  private func open(_ model: Played<DmsState, DmsAction>, size: CGSize = CGSize(width: 390, height: 844), heard: Heard? = nil) async -> Hosted { await Hosted(DmsState.screen(model), size: size, heard: heard) }
  private func open(_ model: Played<NewDmState, NewDmAction>, text: Double = 1, size: CGSize = CGSize(width: 390, height: 844), keyboard: CGFloat = 0, heard: Heard? = nil) async -> Hosted {
    await Hosted(NewDmState.screen(model), text: text, size: size, keyboard: keyboard, heard: heard)
  }
  private func row(_ name: String) -> DmRow { DmRow(id: idOf(name), people: [Person(Cast.mira)], title: name, preview: .noMessages, time: "") }

  // MARK: The conversations

  @Test func aLoadingListOfConversationsIsNotAnEmptyOne() async throws {
    let model = dms { $0.rows = .loading }, page = await open(model)
    #expect(page.spoken.contains("Loading conversations…") && !page.spoken.contains { $0.contains("0 ") || $0.contains("No direct messages") })
    for name in ["Search", "Message someone", "Home"] { try await page.press(name) }
    #expect(model.sent == [.search, .new, .tab(.home)])
    // The middle of the first disc.
    let header = try page.stop("Loading conversations…").frame.maxY + Sizes.headerHomePaddingBottom + Sizes.listPadding
    #expect(!Picture(page).places(of: Colors.surfaceHigh, in: CGRect(x: Sizes.marginRow, y: header, width: Sizes.avatarMessage, height: Sizes.skeletonRow)).isEmpty)
  }

  @Test func whatComesTwiceIsShownAndCountedOnce() async throws {
    let page = await open(dms { ($0.rows, $0.online) = (.ready([row("a"), row("a")]), 0) })
    #expect(page.spoken.contains { $0.contains("1 conversation") } && page.spoken.filter { $0.hasPrefix("a") }.count == 1, "\(page.spoken)")
    let one = Pickable(person: Person(id: idOf("p"), name: "Nr 1", handle: "nr1", initials: "N"))
    #expect(await open(whom { $0.people = .ready([one, one]) }).spoken.filter { $0.hasPrefix("Nr 1") }.count == 1)
  }

  @Test func whoHasNoConversationsIsToldHowToBegin() async throws {
    let model = dms { ($0.rows, $0.online) = (.ready([]), 0) }, page = await open(model)
    #expect(page.spoken.contains("0 conversations") && page.spoken.contains("Direct messages stay between you and the people in them."))
    let button = try #require(page.stops.last { $0.label == "Message someone" })
    _ = button.element.accessibilityActivate()
    #expect(model.sent == [.new])
  }

  @Test func aListThatDidNotComeCanBeAskedForAgain() async throws {
    let model = dms { $0.rows = .failed }, page = await open(model)
    #expect(!page.spoken.contains { $0.contains("conversations") }, "nobody has counted")
    try await page.press("Try again")
    #expect(model.sent == [.tryAgain])
  }

  @Test func theConversationsStayWithoutAConnection() async throws {
    let heard = Heard(), page = await open(dms { ($0.connection, $0.online) = (.offline, 0) }, heard: heard)
    #expect(page.spoken.contains("4 conversations") && page.spoken.contains { $0.hasPrefix("Mira · ") } && page.spoken.first?.hasPrefix("Offline") == true)
    #expect(!heard.said.isEmpty)
  }

  @Test func theSheetOfAConversationOffersWhatFits() async throws {
    let sheet = { (isUnread: Bool, muted: Bool) in DmSheet.actions(id: self.mira, title: "Mira", isUnread: isUnread, muted: muted) }
    let model = dms { $0.sheet = sheet(true, false) }, page = await open(model)
    #expect(page.spoken == ["Conversation actions · 3 actions", "Mira", "Mark as read", "Mute", "Notify · default"], "and nothing behind it")
    for name in ["Mark as read", "Mute", "Notify"] { try await page.press(name) }
    #expect(page.escape() && model.sent == [.markRead(id: mira), .mute(id: mira, on: true), .askNotify(id: mira), .closeSheet])
    let other = dms { $0.sheet = sheet(false, true) }, second = await open(other)
    #expect(!second.spoken.contains("Mark as read"))
    try await second.press("Unmute")
    #expect(other.sent == [.mute(id: mira, on: false)])
  }

  /// What "default" means for a conversation is the phone's own setting, not that of a server.
  @Test func aConversationNotifiesAsThePhoneDoesUntilItIsSet() async throws {
    let model = dms { $0.sheet = .notify(id: self.mira, .conversation(title: "Mira", choice: nil, phoneChoice: .mentions), failed: "E_STORE") }, page = await open(model)
    #expect(try page.stop("Notify: default").value == "mentions only" && page.stop("Notify: default").traits.contains(.selected))
    #expect(page.spoken.contains { $0.contains("E_STORE") } && !page.spoken.contains { $0.contains("channels") })
    try await page.press("Notify: nothing")
    #expect(model.sent == [.notify(id: mira, .nothing)])
  }

  /// "Notify" takes the place of the first sheet, and the reader begins there.
  @Test func aReaderBeginsAtTheTopOfTheNextSheet() async throws {
    let reader = Reader(), model = dms { $0.sheet = .actions(id: self.mira, title: "Mira", isUnread: false, muted: false) }, page = await Hosted(DmsState.screen(model), reader: reader)
    reader.moves = []
    model.state.sheet = .notify(id: mira, .conversation(title: "Mira", choice: nil, phoneChoice: .all))
    await page.settle()
    #expect(reader.moves.count == 1 && reader.moves.first == .some(nil) && page.stops.first?.label == "Notify", "\(page.spoken)")
  }

  @Test func aCallStaysInReach() async throws {
    let model = dms { $0.callBar = CallBar(place: .dm(title: "Mira"), time: "02:14", state: .connected) }, page = await open(model)
    let bar = try #require(page.stops.first { $0.label == Words.k3DmDuringVoiceConnectedCallWithName(name: "Mira") }, "\(page.spoken)")
    _ = bar.element.accessibilityActivate()
    #expect(model.sent == [.openCall])
  }

  /// At the top the newest comes into sight; further down nothing moves.
  @Test func whatIsNewComesIntoSightAtTheTopOnly() async throws {
    let many = (0..<100).map { row("Nr \($0)") }, model = dms { $0.rows = .ready(many) }, page = await open(model)
    func names() -> [String] {
      let bottom = page.free.maxY - Sizes.tabs
      return page.stops.filter { ($0.label.hasPrefix("N")) && $0.frame.minY < bottom && $0.frame.maxY > Sizes.headerHome }.map(\.label)
    }
    #expect(names().count < 15 && names().first == "Nr 0")
    model.state.rows = .ready([row("New")] + many)
    await page.settle(frames: 8)
    #expect(names().first == "New", "\(names())")
    let list = try #require(page.views(UIScrollView.self).first)
    #expect(list.contentOffset.y < 1, "all of it, and not its edge")
    // One that is in sight already has a new message.
    model.state.rows = .ready([many[3], row("New")] + many.filter { $0.id != many[3].id })
    await page.settle(frames: 8)
    #expect(names().prefix(2) == ["Nr 3", "New"], "\(names())")
    model.state.rows = .ready([row("New")] + many)
    await page.settle(frames: 8)
    for _ in 0..<8 {
      list.setContentOffset(CGPoint(x: 0, y: list.contentOffset.y + 300), animated: false)
      await page.settle()
    }
    let before = names(), at = try #require(page.stops.first { $0.label == before[3] }).frame.minY
    model.state.rows = .ready([row("Newer"), row("New")] + many)
    await page.settle(frames: 8)
    #expect(names() == before, "\(names())")
    #expect(try abs(page.stop(before[3]).frame.minY - at) < 1)
    // Back at the top it is as in the beginning.
    while list.contentOffset.y > 0 {
      list.setContentOffset(CGPoint(x: 0, y: max(0, list.contentOffset.y - 300)), animated: false)
      await page.settle()
    }
    model.state.rows = .ready([row("Newest"), row("Newer"), row("New")] + many)
    await page.settle(frames: 8)
    #expect(names().first == "Newest" && list.contentOffset.y < 1, "\(names())")
  }

  // MARK: Whom to write to

  @Test func aReaderHearsWhoIsTicked() async throws {
    let model = whom(), page = await open(model)
    #expect(try ["Mira", "Björn", "Sam", "Lin", "Kari"].map { try page.stop($0).traits.contains(.selected) } == [true, true, false, false, false])
    #expect(try page.stop("Sam").traits.contains(.toggleButton), "one to tick, and not one of a few")
    #expect(try page.stop("Mira").value == "@mira · online")
    try await page.press("Sam")
    try await page.press("Mira")
    #expect(model.sent == [.pick(id: Person(Cast.sam).id, on: true), .pick(id: Person(Cast.mira).id, on: false)])
  }

  @Test func theButtonSaysWhatItDoes() async throws {
    for (chosen, title) in [(0, "Message"), (1, "Message"), (2, "Start group")] {
      let model = whom { $0.chosen = chosen }, page = await open(model)
      #expect(try page.isOff(title) == (chosen == 0))
      try await page.press(title)
      #expect(model.sent == (chosen == 0 ? [] : [.start]))
    }
  }

  @Test func nobodyJoinsAGroupThatIsFull() async throws {
    let page = await open(whom { $0.chosen = 9 })
    #expect(try ["Mira", "Björn", "Sam", "Lin", "Kari"].map(page.isOff) == [false, false, true, true, true] && !page.isOff("Start group"))
  }

  @Test func aConversationIsOpenedOnce() async throws {
    let model = whom { $0.opening = true }, page = await open(model)
    #expect(try ["Mira", "Sam", "Start group"].allSatisfy(page.isOff) && page.stop("Start group").value == "checking with the server…")
    for name in ["Mira", "Start group"] { try await page.press(name) }
    #expect(model.sent.isEmpty)
    try await page.press("Back")
    #expect(model.sent == [.back])
  }

  /// The field keeps its keyboard, whatever is found, and nothing typed stands twice for a reader.
  @Test func aSearchShowsOnlyWhomItFinds() async throws {
    let heard = Heard(), model = whom(), page = await open(model, heard: heard), field = try #require(page.views(InsetField.self).first)
    #expect(page.spoken.filter { $0.contains("Search members") } == ["Search members"] && !field.hint.isHidden)
    field.becomeFirstResponder()
    field.insertText("zed")
    #expect(model.sent == [.search("zed")])
    (model.state.query, model.state.people) = ("zed", .ready([]))
    await page.settle()
    #expect(field.hint.isHidden, "it would stand under the letters")
    #expect(page.spoken.contains("No members match “zed”.") && heard.said.contains("No members match “zed”.") && page.spoken.contains("Search members · zed"))
    #expect(try field.isFirstResponder && field.window != nil && !page.isOff("Start group"), "who is ticked stays, also out of sight")
    #expect(page.spoken.contains("2 picked") && !page.spoken.contains { $0.contains("No one else") })
    _ = field.delegate?.textFieldShouldReturn?(field)
    #expect(!field.isFirstResponder)
  }

  /// Nobody starts a group without knowing with whom.
  @Test func whoIsPickedOutOfSightIsCounted() async throws {
    #expect(await !open(whom()).spoken.contains { $0.contains("picked") })
    guard case .ready(let people) = Fixtures.everybody.people else { return }
    #expect(await open(whom { ($0.query, $0.people) = ("mi", .ready([people[0]])) }).spoken.contains("2 picked"))
  }

  @Test func nobodyToWriteToIsSaid() async throws {
    let alone = whom { ($0.people, $0.chosen) = (.ready([]), 0) }, page = await open(alone)
    #expect(page.spoken == ["Back", "Message someone", "No one else is in this server yet. Invite people first, then message them here."] && page.views(UITextField.self).isEmpty)
    let nowhere = await open(whom { ($0.people, $0.chosen, $0.hasServer) = (.ready([]), 0, false) })
    #expect(!nowhere.spoken.contains { $0.contains("this server") })
    // Also before anybody knows who is there.
    #expect(await !open(whom { ($0.people, $0.chosen, $0.hasServer) = (.loading, 0, false) }).spoken.contains { $0.contains("oading") })
    let failed = whom { ($0.people, $0.chosen) = (.failed, 0) }, second = await open(failed)
    try await second.press("Try again")
    #expect(failed.sent == [.tryAgain])
  }

  /// "Try again" stands only where that can help, and no words of the server's stand anywhere.
  @Test func whatWentWrongIsSaidForWhoWasPicked() async throws {
    let one = "The person you picked cannot receive messages. Pick somebody else.", more = "One of the people you picked cannot receive messages. Pick somebody else."
    let lost = "No answer yet. Dilla does not know whether the group was made. Look in your conversations before you start it again."
    let all: [(Int, NewDmFailure, String, Bool)] = [
      (1, .cannotReceive, one, true), (2, .cannotReceive, more, true), (2, .tooMany, "The group is too large. Pick fewer people.", true), (2, .noAnswer, lost, false), (1, .noAnswer, "Couldn’t reach the server. Try again.", false),
      (2, .failed(code: "E_INTERNAL"), Words.shellBannerCommandError(code: "E_INTERNAL"), false), (2, .failed(code: "Call this number"), "That didn’t work. Try again.", false),
    ]
    for (chosen, failure, words, isOff) in all {
      let heard = Heard(), page = await open(whom { ($0.chosen, $0.failure) = (chosen, failure) }, heard: heard)
      #expect(page.spoken.contains(words) && heard.said.contains(words), "\(page.spoken)")
      #expect(try page.isOff(chosen == 1 ? "Message" : "Start group") == isOff, "\(failure)")
    }
  }

  /// What went wrong makes the foot higher, so that it may move from under the list into it. It is seen wherever it comes to stand, and
  /// where both have no room, the sentence begins at the top. A page that opens with it shows it too.
  @Test(arguments: [(360.0, 640.0, 0.0), (360, 640, 260), (640, 360, 0), (640, 360, 180), (390, 844, 336)], [1.0, 3.1]) func whatWentWrongIsInSight(phone: (Double, Double, Double), text: Double) async throws {
    guard case .ready(let few) = Fixtures.everybody.people else { return }
    let many = few + (0..<30).map { Pickable(person: Person(id: idOf("p-\($0)"), name: "Nr \($0)", handle: "nr\($0)", initials: "N")) }
    for isThereAtOnce in [false, true] {
      let model = whom { ($0.people, $0.failure) = (.ready(many), isThereAtOnce ? .noAnswer : nil) }, page = await open(model, text: text, size: CGSize(width: phone.0, height: phone.1), keyboard: phone.2)
      model.state.failure = .noAnswer
      await page.settle(frames: 12)
      let list = try #require(page.views(UIScrollView.self).first), field = try #require(page.views(UITextField.self).first)
      let shown = CGRect(x: 0, y: list.convert(list.bounds, to: nil).minY, width: phone.0, height: page.free.maxY - list.convert(list.bounds, to: nil).minY).insetBy(dx: 0, dy: -1)
      let words = try #require(page.stops.first { $0.label.hasPrefix("No answer yet.") }, "\(page.spoken)").frame, button = try page.stop("Start group").frame
      if button.maxY - words.minY <= shown.height { #expect(shown.contains(words) && shown.contains(button), "\(words) and \(button) in \(shown)") } else { #expect(shown.contains(CGPoint(x: words.midX, y: words.minY)) && words.minY < shown.minY + Sizes.touchTarget, "\(words) in \(shown)") }
      #expect(page.free.insetBy(dx: 0, dy: -1).contains(field.convert(field.bounds, to: nil)))
    }
  }

  /// Whoever then looks for somebody else sees who is found, and is not sent back to what went wrong: also not as "2 picked" comes over
  /// the button.
  @Test func aSearchAfterAFailureStaysAtItsResults() async throws {
    guard case .ready(let few) = Fixtures.everybody.people else { return }
    let many = few + (0..<30).map { Pickable(person: Person(id: idOf("p-\($0)"), name: "Nr \($0)", handle: "nr\($0)", initials: "N")) }
    let model = whom { $0.people = .ready(many) }, page = await open(model, size: CGSize(width: 360, height: 640), keyboard: 260)
    let list = try #require(page.views(UIScrollView.self).first)
    for query in ["n", "nr"] { // and once more
      model.state.failure = .noAnswer
      await page.settle(frames: 12)
      #expect(list.contentOffset.y > 0)
      (model.state.query, model.state.people) = (query, .ready(Array(many.dropFirst(5))))
      await page.settle(frames: 12)
      #expect(list.contentOffset.y < 1, "\(list.contentOffset.y)")
      model.state.failure = nil
      await page.settle()
    }
  }

  /// The button is never lost: it stands under the list, or as its last row; and there is always room to tick somebody.
  @Test(arguments: [(360.0, 640.0, 0.0), (360, 640, 260), (640, 360, 0), (640, 360, 180), (390, 844, 336)], [1.0, 3.1]) func theWayOnIsInReachOnASmallPhone(phone: (Double, Double, Double), text: Double) async throws {
    let page = await open(whom(), text: text, size: CGSize(width: phone.0, height: phone.1), keyboard: phone.2)
    let list = try #require(page.views(UIScrollView.self).first), shown = list.convert(list.bounds, to: nil).intersection(page.free), field = try #require(page.views(UITextField.self).first)
    #expect(shown.height >= Sizes.touchTarget, "\(shown.height)")
    #expect(page.free.insetBy(dx: 0, dy: -0.5).contains(field.convert(field.bounds, to: nil)), "the field stays in sight")
    var seen: Set<String> = []
    for step in 0..<60 {
      for stop in page.stops where stop.frame.midY > (stop.label == "Start group" && !shown.contains(stop.frame) ? 0 : shown.minY) && page.free.insetBy(dx: 0, dy: -0.5).contains(CGPoint(x: stop.frame.midX, y: stop.frame.midY)) { seen.insert(stop.label) }
      if list.contentOffset.y >= list.contentSize.height + list.adjustedContentInset.bottom - list.bounds.height - 1 { break }
      #expect(step < 59)
      list.setContentOffset(CGPoint(x: 0, y: min(list.contentOffset.y + shown.height / 2, list.contentSize.height + list.adjustedContentInset.bottom - list.bounds.height)), animated: false)
      await page.settle()
    }
    #expect(seen.isSuperset(of: ["Mira", "Björn", "Sam", "Lin", "Kari", "Start group"]), "\(seen)")
  }

  /// What is under a title is a sentence here, and wraps.
  @Test func aSentenceUnderATitleIsNeverCut() async throws {
    let small = await open(whom(), size: CGSize(width: 360, height: 640)), large = await open(whom(), text: 3.1, size: CGSize(width: 360, height: 640))
    func height(_ page: Hosted) throws -> CGFloat { try #require(page.stops.first { $0.label == "Message someone" }).frame.height }
    #expect(try height(large) > height(small) * 2)
  }
}
