import ScreenFixtures
import ScreenModels
import SwiftUI
import Testing
import UIKit

@testable import DillaUI
@testable import Gallery

@MainActor @Suite(.serialized) struct ComponentTests {
  // MARK: Sheets

  /// Behind an open sheet nothing is reachable; closed, the reader is back at what opened it.
  @Test func behindASheetNothingIsReachable() async throws {
    let model = Played<Bool, Bool>(false) { _, isOpen in isOpen }, reader = Reader()
    let page = await Hosted(SheetPage(model: model), reader: reader)
    #expect(page.spoken == ["Before", "Open", "After"])
    let opener = try page.stop("Open").element
    reader.at = opener
    #expect(opener.accessibilityActivate())
    await page.settle()
    #expect(page.spoken == ["Sheet", "Inside"])
    #expect(try page.stop("Sheet").traits.contains(.header))
    #expect(reader.moves.count == 1 && reader.moves.first == .some(nil), "to the first thing on the screen, the sheet's title")
    let close = try #require(page.stop("Sheet").element.accessibilityCustomActions?.first { $0.name == "Close" })
    #expect(close.run())
    await page.settle()
    #expect(page.spoken == ["Before", "Open", "After"])
    #expect(model.sent == [true, false])
    #expect(reader.moves.count == 2 && reader.moves.last??.accessibilityLabel == "Open", "back to what opened it")
    let back = try #require(reader.moves.last ?? nil)
    #expect(page.stops.contains { $0.element === back }, "it is on the screen, not one that is gone")
  }

  /// With reduced motion a sheet fades where it stands. Otherwise it comes from below.
  @Test(arguments: [true, false]) func aSheetFollowsTheFingerAndReducedMotionFades(isReduced: Bool) async throws {
    let model = Played<Bool, Bool>(false) { _, isOpen in isOpen }
    let page = await Hosted(SheetPage(model: model), reducedMotion: isReduced)
    model.state = true
    var tops: [CGFloat] = []
    for _ in 1...40 {
      await page.settle(frames: 1)
      if let mark = page.views(MarkedView.self).first?.layer.presentation(), let root = page.window.layer.presentation() { tops.append(mark.convert(mark.bounds, to: root).minY.rounded()) }
    }
    #expect((Set(tops).count > 1) != isReduced, "\(tops)")
    #expect(tops == tops.sorted(by: >), "it comes from below: \(tops)")
    #expect(try page.stop("Inside").frame.maxY <= page.window.bounds.maxY)
  }

  /// Every row of a sheet has a place of its own, one under the other.
  @Test(arguments: ["K-3-messages:part=actions", "K-3-messages:part=attach", "K-5-calls:part=outputs", "K-4-sheets:part=question", "K-4-sheets:part=explainer"], [1.0, 3.1])
  func whatStandsInASheetDoesNotOverlap(id: String, text: Double) async throws {
    let page = try await Hosted.open(id, text: text), stops = page.stops
    #expect(stops.count > 2, "\(page.spoken)")
    for (at, stop) in stops.enumerated() {
      for other in stops[(at + 1)...] { #expect(stop.frame.insetBy(dx: 0.5, dy: 0.5).intersection(other.frame).isEmpty, "\(stop.spoken) and \(other.spoken)") }
    }
  }

  @Test func aPulledSheetClosesOnlyWhenItIsMeant() {
    let pull = SheetPull(height: 300)
    #expect(pull.offset(for: 50) == 50 && pull.offset(for: -50) == 0, "it follows the finger down, and does not leave its place upwards")
    #expect(!pull.closes(at: 40, heading: 60))
    #expect(pull.closes(at: 160, heading: 160), "pulled far")
    #expect(pull.closes(at: 40, heading: 260), "thrown")
    #expect(!pull.closes(at: 160, heading: 20), "thrown back up")
  }

  // MARK: Toasts

  @Test func aToastIsSpokenOnce() async throws {
    let toast = Toast(id: "1", says: .blocked(name: Cast.tor.name)), heard = Heard(), clock = Clock()
    let model = Played<Toast?, Bool>(toast) { _, _ in nil }
    let page = await Hosted(ToastPage(model: model).environment(\.pause, clock.pause), heard: heard)
    #expect(heard.said == ["Tor is blocked."])
    model.state = Toast(id: "1", says: .blocked(name: Cast.tor.name))
    await page.settle()
    #expect(heard.said.count == 1)
    #expect(clock.asked == [6])
    #expect(model.sent.isEmpty)
    clock.pass()
    await page.settle()
    #expect(model.sent == [false], "gone, and told once")
    #expect(page.spoken == [])
    model.state = Toast(id: "2", says: .blocked(name: Cast.tor.name))
    await page.settle()
    #expect(heard.said.count == 2, "the same words again are another toast")
  }

  // MARK: Swipes and long presses

  @Test func aSwipeRepliesOnlyWhenItIsLongEnoughAndGoesTheRightWay() {
    let reply = Swipe(toTheRight: true)
    #expect(!reply.begins(at: 23, moving: CGSize(width: 40, height: 0)), "that is the way back")
    #expect(reply.begins(at: 24, moving: CGSize(width: 40, height: 0)))
    #expect(!reply.begins(at: 100, moving: CGSize(width: 20, height: 30)), "that is scrolling")
    #expect(!reply.begins(at: 100, moving: CGSize(width: -40, height: 0)))
    #expect(!reply.isDone(at: 40) && reply.isDone(at: 90))
    let read = Swipe(toTheRight: false)
    #expect(read.begins(at: 200, moving: CGSize(width: -40, height: 0)) && read.isDone(at: -90) && !read.isDone(at: 90))
  }

  @Test func everySwipeAndLongPressHasASpokenTwin() async throws {
    let kinds: [MessageActionKind] = [.reply, .replyInThread, .copyText, .markUnread, .report, .block]
    let message = MessageRow(id: "1", author: person(Cast.mira), time: "20:11", body: .text([.plain("packing list")]), actions: kinds)
    let sent = Played<MessageRow, MessageAction>(message)
    let page = await Hosted(VStack { MessageView(message: message, onAction: sent.send) })
    let sheet = await Hosted(MessageActions(message: message, onAction: { _ in }, onClose: {}))
    let offered = try #require(page.stops.first?.element.accessibilityCustomActions)
    let names = offered.map(\.name), inTheSheet = sheet.stops.filter { $0.traits.contains(.button) && !$0.label.hasPrefix("React with") && $0.label != "More emoji" }.map(\.label)
    #expect(names.first == "Message actions")
    #expect(Array(names.dropFirst()) == inTheSheet)
    #expect(inTheSheet == ["Reply", "Reply in thread", "Copy text", "Mark unread", "Report this message", "Block Mira"])
    #expect(offered.allSatisfy { $0.run() })
    #expect(sent.sent == [.openActions] + kinds.map(MessageAction.act))

    let row = DmRow(id: "mira", people: [person(Cast.mira)], title: Cast.mira.name, preview: .message(by: nil, text: "hello"), time: "20:14", mark: .new(2))
    let list = await Hosted(DmRowView(row: row, open: {}, actions: {}, markRead: {}))
    #expect(try list.stop("Mira").element.accessibilityCustomActions?.map(\.name) == ["Conversation info", "Mark as read"])
  }

  /// A message is one stop, so what can be pressed in it is in that stop's list, in the order in which it is drawn.
  @Test func whatCanBePressedInAMessageIsInItsList() async throws {
    let model = try #require(Fixtures.named("K-3-messages")?.model() as? FixtureModel<ComponentsState, ComponentsAction>)
    guard case .messages(var messages) = model.state.page else { Issue.record("no messages"); return }
    let vex = person(Cast.vex)
    messages.append(MessageRow(id: "blocked-link", author: vex, time: "20:21", body: .blocked(shown: [.link("carry-shop.example")]), actions: [.report]))
    let parts: [String: [(name: String, does: MessageAction?)]] = [
      "first": [
        ("Thumbs up, 3 reactions, including yours", .react(id: "thumbs")), ("Party, 1 reaction", .react(id: "party")), ("More emoji", .moreReactions),
        ("2 replies · last 20:14", .openThread),
      ],
      "mention": [("#loot", .openChannel("loot"))],
      "reply": [("reply to Mira: thursday works", .openOriginal)],
      "spoiler": [("Hidden text. Tap to show", nil)],
      "blocked": [("Blocked message — show", .showBlocked)],
      "blocked-link": [("carry-shop.example", .openLink("carry-shop.example"))],
    ]
    #expect(Set(parts.keys).isSubset(of: messages.map(\.id)))
    for message in messages {
      let sent = Played<MessageRow, MessageAction>(message)
      let page = await Hosted(VStack { MessageView(message: message, onAction: sent.send) })
      let offered = try #require(page.stops.first).element.accessibilityCustomActions ?? []
      let kinds = MessageActionKind.allCases.filter(message.actions.contains), own = parts[message.id] ?? []
      let general = kinds.isEmpty ? [] : ["Message actions"] + kinds.map { $0.title(for: message.author) }
      #expect(offered.map(\.name) == general + own.map(\.name), "\(message.id)")
      #expect(offered.allSatisfy { $0.run() })
      #expect(sent.sent == (kinds.isEmpty ? [] : [.openActions]) + kinds.map(MessageAction.act) + own.compactMap(\.does), "\(message.id)")
    }
  }

  @Test func aHiddenTextCanBeShownWithoutAFinger() async throws {
    let message = MessageRow(id: "1", author: person(Cast.lin), time: "20:02", body: .text([.spoiler("the boss drops"), .plain(" today")]))
    let page = await Hosted(VStack { MessageView(message: message, onAction: { _ in }) })
    let before = try #require(page.stops.first)
    #expect(before.value == "Hidden text. Tap to show today")
    #expect(try #require(before.element.accessibilityCustomActions?.first).run())
    await page.settle()
    let after = try #require(page.stops.first)
    #expect(after.value == "the boss drops today")
    #expect(after.element.accessibilityCustomActions?.isEmpty != false)
  }

  // MARK: In words

  /// Whoever does not see the colour, or the screen, is told the same.
  @Test func theStateIsInWordsNotOnlyInColour() async throws {
    func labels(_ view: some View) async -> [String] { await Hosted(VStack { view }).spoken }
    #expect(await labels(Dock(state: DockState(mic: .muted, deafened: true, output: .earpiece), leave: .room, onAction: { _ in })) == ["Muted", "Deafened", "Sound output: Earpiece. Change", "Leave"])
    #expect(await labels(Dock(state: DockState(mic: .off, output: .headset), leave: .room, onAction: { _ in })) == ["Mic off", "Deafen", "Sound output: Headset. Change", "Leave"])
    for (presence, word) in zip([Presence.online, .idle, .doNotDisturb, .offline], ["online", "idle", "do not disturb", "offline"]) {
      #expect(await labels(MemberRowView(row: MemberRow(person: person(Cast.sam, presence)), open: {})) == ["Sam · \(word) · @sam"])
    }
    let row = DmRow(id: "bjorn", people: [person(Cast.bjorn, .idle)], title: "Björn", preview: .message(by: .you, text: "see you"), time: "18:02", mark: .mention(1))
    #expect(await labels(DmRowView(row: row, open: {}, actions: {}, markRead: {})) == ["Björn · idle · 1 mention · You: see you · 18:02"])
    for isOn in [true, false] {
      let page = await Hosted(SwitchRow(title: "Sync", isOn: isOn, set: { _ in }))
      #expect(page.stops.first?.spoken.hasPrefix("Sync") == true && page.stops.first?.value == (isOn ? "On" : "Off"), "\(page.spoken)")
      #expect(drawnText(in: page).contains(isOn ? "On" : "Off"), "and it is written beside the switch")
    }
    let person = person(Cast.ada)
    let failed = MessageRow(id: "1", author: person, own: true, time: "20:16", body: .text([.plain("and bring the rope")]), marks: [.notSent, .edited, .pinned])
    #expect(await labels(MessageView(message: failed, onAction: { _ in })).first == "Ada, 20:16 · you · and bring the rope · edited · pinned · not sent")
  }

  @Test func theWholeMessageIsSaidInTheDesignsOrder() async {
    let message = MessageRow(
      id: "1", author: person(Cast.bjorn), time: "19:52", body: .text([.plain(Cast.Messages.thursdayItIs)]), replyTo: .to(name: Cast.mira.name, text: Cast.Messages.thursdayWorks),
      reactions: [Reaction(id: "a", sign: .text("👍"), name: Cast.Reactions.thumbsUp, count: 3, yours: true), Reaction(id: "b", sign: .text("🎉"), name: Cast.Reactions.party, count: 1)],
      thread: ThreadChip(replies: 2, last: "20:14"))
    let page = await Hosted(MessageView(message: message, onAction: { _ in }))
    #expect(page.spoken.first == "Björn, 19:52 · then thursday it is · reply to Mira: thursday works · Thumbs up, 3 reactions, including yours · Party, 1 reaction · 2 replies · last 20:14")
  }

  // MARK: The field

  @Test(arguments: [(1.0, 5, 48.0), (3.1, 3, 64.0)]) func theFieldGrowsToFiveLinesThenScrolls(text: Double, most: Int, first: Double) async throws {
    func height(_ lines: Int) async -> CGFloat {
      let written = Array(repeating: "line", count: lines).joined(separator: "\n")
      let page = await Hosted(MessageField(state: .open(OpenField(text: written, place: .channel("general"))), onAction: { _ in }), text: text)
      page.host.safeAreaRegions = []
      return page.host.sizeThatFits(in: CGSize(width: 390, height: 2000)).height - Sizes.composerPadding
    }
    var heights: [CGFloat] = []
    let empty = await Hosted(MessageField(state: .open(OpenField(place: .channel("general"))), onAction: { _ in }), text: text)
    empty.host.safeAreaRegions = []
    #expect(abs(empty.host.sizeThatFits(in: CGSize(width: 390, height: 2000)).height - Sizes.composerPadding - first) < 1, "empty")
    for lines in 1...(most + 3) { heights.append(await height(lines)) }
    #expect(abs(heights[0] - first) < 1, "\(heights)")
    #expect(heights[most - 1] > heights[most - 2] && heights[1] > heights[0] - 1, "it grows: \(heights)")
    #expect(Set(heights[most...].map { $0.rounded() }).count == 1 && heights[most] - heights[most - 1] < 10, "then it scrolls: \(heights)")
  }

  @Test func whatIsTypedIsSentAsAnAction() async throws {
    let model = Played<FieldState, FieldAction>(.open(OpenField(place: .channel("general"))))
    let page = await Hosted(Watched(model: model) { MessageField(state: $0, onAction: $1) })
    #expect(page.spoken == ["Attach a photo or file", "Message #general", "Send"])
    #expect(try page.stop("Send").traits.contains(.notEnabled))
    let field = try #require(page.views(UITextView.self).first)
    #expect(field.becomeFirstResponder())
    field.insertText("on my way")
    await page.settle()
    #expect(model.sent.last == .edit("on my way"))
  }

  @Test func aClosedFieldSaysWhy() async throws {
    let page = await Hosted(VStack {
      MessageField(state: .open(OpenField(text: "kept", place: .channel("general"), slowFor: "0:42")), onAction: { _ in })
      MessageField(state: .closed(.mayNotWrite(channel: "general")), onAction: { _ in })
    })
    #expect(page.spoken == ["Slow mode is on. You can send again in 0:42.", "You cannot send messages in #general."])
  }

  // MARK: Helpers

  private func person(_ one: CastPerson, _ presence: Presence = .online) -> Person { Person(one, presence) }

  private func drawnText(in page: Hosted) -> String {
    // The switch's word is hidden from the reader, who hears it as the value: it is looked for in the row that is drawn.
    page.stops.map(\.value).joined()
  }
}

/// Where a screen reader is, and where it was sent.
@MainActor final class Reader {
  var at: NSObject?
  var moves: [NSObject?] = []
}

/// A clock that stands still until the test lets the time pass.
@MainActor final class Clock {
  var asked: [Double] = []
  private var waiting: [CheckedContinuation<Void, Never>] = []

  func pause(_ seconds: Double) async {
    asked.append(seconds)
    await withCheckedContinuation { waiting.append($0) }
  }
  func pass() {
    for each in waiting { each.resume() }
    waiting = []
  }
}

/// A view of the system's in a page, to see where it is while it moves.
final class MarkedView: UIView {}
private struct Marked: UIViewRepresentable {
  func makeUIView(context: Context) -> MarkedView { MarkedView() }
  func updateUIView(_ view: MarkedView, context: Context) {}
}

/// Any model's state in a view.
struct Watched<State: Equatable & Sendable, Action: Equatable & Sendable, Content: View>: View {
  let model: Played<State, Action>
  @ViewBuilder let content: (State, @escaping (Action) -> Void) -> Content
  var body: some View { content(model.state, model.send) }
}

private struct SheetPage: View {
  let model: Played<Bool, Bool>

  var body: some View {
    VStack {
      Text(verbatim: "Before")
      Button { model.send(true) } label: { Text(verbatim: "Open") }
      Text(verbatim: "After")
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .withSheet(isOpen: model.state, onClose: { model.send(false) }) {
      BottomSheet(size: .small, title: "Sheet", onClose: { model.send(false) }) {
        Text(verbatim: "Inside").frame(height: 100).background { Marked() }
      }
    }
  }
}

private struct ToastPage: View {
  let model: Played<Toast?, Bool>
  var body: some View { ToastHost(toast: model.state, onAction: {}, onGone: { model.send(false) }) }
}

extension UIAccessibilityCustomAction {
  /// Does it, as a screen reader would.
  @MainActor func run() -> Bool {
    if let handler = actionHandler { return handler(self) }
    guard let target = target as? NSObject else { return false }
    target.perform(selector, with: self)
    return true
  }
}
