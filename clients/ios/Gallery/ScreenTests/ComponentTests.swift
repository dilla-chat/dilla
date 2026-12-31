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
    #expect(try page.stop("Sheet").element.accessibilityCustomActions?.isEmpty != false)
    #expect(page.escape(), "the system's gesture closes it")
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

  /// The keyboard of a field on a sheet is still up when the sheet begins to leave. Its Return sends nothing any more, nor does a letter.
  @Test func aLeavingSheetIsDeafForTheKeyboardToo() async throws {
    let model = Played<Bool, String>(true), page = await Hosted(FieldSheet(model: model)), field = try #require(page.views(UITextField.self).first)
    field.becomeFirstResponder()
    _ = field.delegate?.textFieldShouldReturn?(field)
    #expect(model.sent == ["go"])
    model.state = false
    await page.settle()
    #expect(field.window != nil, "it is still leaving")
    _ = field.delegate?.textFieldShouldReturn?(field)
    field.insertText("x")
    #expect(model.sent == ["go"])
  }

  /// The question can come back before its sheet is gone. It is the same sheet then, and hears again.
  @Test func aSheetThatIsOpenedWhileItLeavesHearsAgain() async throws {
    let model = Played<Bool, String>(true), page = await Hosted(FieldSheet(model: model, leavesIn: 0.2))
    model.state = false
    await page.settle(frames: 2)
    model.state = true
    await page.settle(frames: 30) // longer than the first leaving would have taken
    try await page.press("Go on")
    let field = try #require(page.views(UITextField.self).last)
    _ = field.delegate?.textFieldShouldReturn?(field)
    #expect(model.sent == ["pressed", "go"] && page.spoken.first == "Sheet")
    model.state = false
    await page.settle(frames: 30)
    #expect(page.spoken == ["Behind"])
    try await page.press("Behind")
    #expect(model.sent == ["pressed", "go", "behind"], "the page takes a finger again")
  }

  @Test(arguments: HomeTab.allCases) func eachTabIsThereAndSaysWhichIsOpen(tab: HomeTab) async throws {
    let names = ["Home", "Messages", "Activity", "You"], at = try #require(HomeTab.allCases.firstIndex(of: tab))
    let model = Played<HomeTab, HomeTab>(tab) { $1 }
    let page = await Hosted(Watched(model: model) { state, send in TabsBar(active: state, marks: TabMarks(), open: send) })
    #expect(page.spoken == names)
    #expect(page.stops.map { $0.traits.contains(.selected) } == names.indices.map { $0 == at })
    for (other, name) in zip(HomeTab.allCases, names) {
      try await page.press(name)
      #expect(model.sent.last == other)
      #expect(try page.stop(name).traits.contains(.selected))
    }
  }

  /// Every row of a sheet has a place of its own, one under the other.
  @Test(arguments: ["K-3-messages:part=actions", "K-3-messages:part=attach", "K-5-calls:part=output", "K-4-sheets:part=question", "K-4-sheets:part=explainer"], [1.0, 3.1])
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

  /// A code that is not our own is a text of somebody else.
  @Test func onlyOurOwnCodesAreShown() async throws {
    func said(_ code: String) async -> [String] {
      await Hosted(VStack { ToastView(says: .didNotWork(code: code), onAction: {}); MessageField(state: field(.failed(code: code)), onAction: { _ in }) }).spoken
    }
    let ours = await said("E_STORE"), theirs = await said("Call me")
    #expect(ours.filter { $0.contains("E_STORE") }.count == 2, "\(ours)")
    #expect(!theirs.contains { $0.contains("Call me") } && theirs.contains { $0.contains(Words.privateResultFailed()) } && theirs.contains { $0.contains(Words.s48Failed()) }, "\(theirs)")
  }

  private func field(_ step: UploadStep) -> FieldState { .open(OpenField(place: .thread, files: [.upload(id: "1", name: "a.png", picture: nil, step, details: .notKnownYet)])) }

  /// It can never go, so nobody is told to try again.
  @Test func aFileThatIsTooLargeSaysWhoseLimitItIs() async throws {
    let host = try #require(Host.of(Cast.midgard.host))
    for (code, words, retries) in [("E_ATTACHMENT_TOO_LARGE", "Over 25 MB", false), ("E_TOO_LARGE", "This file is larger than \(host.shown) allows.", false), ("E_ATTACHMENT_READ", "failed (E_ATTACHMENT_READ)", true)] {
      let page = await Hosted(MessageField(state: field(uploadFailed(code: code, instance: host)), onAction: { _ in }))
      #expect(page.spoken.contains { $0.contains(words) }, "\(page.spoken)")
      #expect(page.spoken.contains { $0.contains("Remove") } && page.spoken.contains { $0.lowercased().contains("retry") } == retries, "\(page.spoken)")
    }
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

  /// It comes again while it leaves, or in the very moment in which it went, before the view saw it gone.
  @Test(arguments: [true, false]) func theSameToastAgainIsANewShowing(atOnce: Bool) async throws {
    let toast = Toast(id: "1", says: .blocked(name: Cast.tor.name)), heard = Heard(), clock = Clock()
    var turns = 0
    let model = Played<Toast?, Bool>(toast) { _, _ in
      turns += 1
      return atOnce && turns == 1 ? toast : nil
    }
    let page = await Hosted(ToastPage(model: model).environment(\.pause, clock.pause), reducedMotion: false, heard: heard)
    clock.pass()
    await page.settle(frames: 2)
    if !atOnce { model.state = toast }
    await page.settle()
    #expect(clock.asked == [6, 6], "its whole time")
    #expect(heard.said.count == 2)
    #expect(page.spoken.contains("Tor is blocked."))
    clock.pass()
    await page.settle(frames: 60)
    #expect(model.sent.count == 2 && page.spoken == [])
  }

  @Test func aToastGoesOnlyWithALongSwipe() {
    #expect(!ToastHost.goes(at: 100, of: 390) && ToastHost.goes(at: 117, of: 390) && ToastHost.goes(at: -117, of: 390))
  }

  /// On a low phone half of the screen is too little, so a small sheet may take what it needs.
  @Test(arguments: [(640.0, true), (844.0, false)]) func aSmallSheetMayBeHigherOnALowPhone(height: Double, mayGrow: Bool) async throws {
    let page = await Hosted(TallSheet(), size: CGSize(width: 360, height: height))
    let top = try page.stop("Tall").frame.minY
    #expect((top < height / 2 - 40) == mayGrow, "\(top) of \(height)")
  }

  // MARK: Swipes and long presses

  @Test func aSwipeRepliesOnlyWhenItIsLongEnoughAndGoesTheRightWay() {
    let reply = Swipe(toTheRight: true)
    #expect(!reply.begins(at: 23, moving: CGSize(width: 40, height: 0)), "that is the way back")
    #expect(reply.begins(at: 24, moving: CGSize(width: 40, height: 0)))
    #expect(!reply.begins(at: 100, moving: CGSize(width: 20, height: 30)), "that is scrolling")
    #expect(!reply.begins(at: 100, moving: CGSize(width: -40, height: 0)))
    // 22 % of the width for a reply, 31 % to mark as read.
    #expect(reply.most(of: 400) == 88 && !reply.isDone(at: 87, most: 88) && reply.isDone(at: 88, most: 88) && !reply.isDone(at: 0, most: 0))
    let read = Swipe(toTheRight: false)
    #expect(read.begins(at: 200, moving: CGSize(width: -40, height: 0)) && read.most(of: 400) == 124 && read.isDone(at: -124, most: 124) && !read.isDone(at: 124, most: 124))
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

    let row = DmRow(id: "mira", people: [person(Cast.mira)], title: Cast.mira.name, preview: .fromThem(quote("hello")), time: "20:14", mark: .new(2))
    let list = await Hosted(DmRowView(row: row, open: {}, actions: {}, markRead: {}))
    #expect(try list.stop("Mira").element.accessibilityCustomActions?.map(\.name) == ["Conversation actions", "Mark as read"])
  }

  /// Each entry of a message's list does what its name says. (That they are the right ones and in order, `ListTests` compares.)
  @Test func whatIsInAMessagesListDoesIt() async throws {
    let thumb = Emoji.sign("👍", name: "thumbs up"), link = try #require(Link.of("https://maps.midgard.example/bridge"))
    let message = MessageRow(
      id: "1", author: person(Cast.bjorn), time: "19:52",
      body: .text([.mention(id: "ada", name: "Ada", you: true), .mention(id: "mira", name: "Mira", you: false), .link(link), .link(link), .spoiler("the boss drops")]),
      replyTo: .to(author: "Mira", quote("thursday works")),
      files: [.picture(id: "p", PictureRef(id: "p"), .ready), .file(id: "f", name: "plan.pdf", about: "1 MB", .ready), .upload(id: "u", name: "up.mov", picture: nil, .failed(code: "E-1"), details: .notKnownYet)],
      preview: LinkPreview(link: link, title: "The bridge"), reactions: [Reaction(thumb, count: 3)], thread: ThreadChip(replies: 2, last: "20:14"), actions: [.react, .reply])
    let sent = Played<MessageRow, MessageAction>(message)
    let page = await Hosted(VStack { MessageView(message: message, onAction: sent.send) })
    #expect(page.stops.count == 1)
    let offered = try #require(page.stops.first?.element.accessibilityCustomActions)
    let expected: [(String, MessageAction)] = [
      ("Message actions", .openActions), ("React", .act(.react)), ("Reply", .act(.reply)), ("Go to the original message", .openOriginal), ("@Mira", .openPerson(id: "mira")), 
      (link.shown, .openLink(link)), ("Hidden text. Tap to show", .showHidden(at: 4)), ("picture, 1 of 1", .openPicture(file: "p")), ("plan.pdf · Save", .saveFile(id: "f")), ("up.mov · Retry", .retryFile(id: "u")),
      ("Remove up.mov", .removeFile(id: "u")), ("maps.midgard.example · The bridge", .openPreview), ("Thumbs up, 3 reactions", .react(thumb)), ("More emoji", .moreEmoji), ("Who reacted", .whoReacted(nil)),
      ("2 replies · last 20:14", .openThread),
    ]
    #expect(offered.map(\.name) == expected.map(\.0))
    #expect(offered.allSatisfy { $0.run() })
    #expect(sent.sent == expected.map(\.1))
  }

  /// Round 5's markdown: a message laid out in blocks is still one stop, read in order with each code block's head before its code,
  /// and its list offers each code block's "copy" where it stands; the link shows its shortened words and opens the whole address.
  @Test func aMessageInBlocksIsReadInOrderAndCopiesItsCode() async throws {
    let link = try #require(Link.of("https://loot.example/maps/saturday")).shown(as: "loot.example/maps/…")
    let message = MessageRow(
      id: "1", author: person(Cast.mira), time: "20:11",
      body: .text([.plain("Raid"), .plain(" · "), .styled("bring rope", .strong), .plain(" · "), .code("let x = 1\nlet y = 2"), .plain(" · "), .link(link), .plain(" · "), .plain("one")]),
      blocks: [.heading(level: 2, 0..<1), .text(2..<3), .code(at: 4, language: "swift"), .text(6..<7), .list(ordered: false, start: 1, items: [MessageBlock.ListItem(8..<9)])])
    let sent = Played<MessageRow, MessageAction>(message)
    let page = await Hosted(VStack { MessageView(message: message, onAction: sent.send) })
    #expect(page.stops.count == 2)
    #expect(page.spoken.first?.contains("Raid · bring rope · Code, swift, 2 lines · let x = 1\nlet y = 2 · loot.example/maps/… · one") == true, "\(page.spoken)")
    let offered = try #require(page.stops.first?.element.accessibilityCustomActions)
    #expect(offered.map(\.name) == ["loot.example/maps/…"])
    #expect(offered.allSatisfy { $0.run() })
    // "copy" is a stop of its own after the message, over the button, as Android has it.
    #expect(page.spoken.dropFirst().first == "Copy the code", "\(page.spoken)")
    try await page.press("Copy the code")
    #expect(sent.sent == [.openLink(link), .copyCode(at: 4)])
    #expect(link.address == "https://loot.example/maps/saturday")
  }

  /// Twelve things to press are in the list of the message. With one more, each is a stop of its own after it, in the order in which
  /// they are drawn.
  @Test(arguments: [12, 13]) func manyPartsAreStopsOfTheirOwn(count: Int) async throws {
    let channels = (2..<count).flatMap { [Span.channelLink(id: idOf("\($0)"), name: "c\($0)"), .plain(" ")] }
    let message = MessageRow(
      id: "1", author: person(Cast.mira), time: "20:11", body: .text(channels), replyTo: .to(author: "Sam", quote("hello")), files: [.file(id: "f", name: "plan.pdf", about: "1 MB", .ready)], actions: [.reply])
    let sent = Played<MessageRow, MessageAction>(message)
    let page = await Hosted(VStack { MessageView(message: message, onAction: sent.send) })
    let offered = try #require(page.stops.first?.element.accessibilityCustomActions).map(\.name)
    let names = (2..<count).map { "#c\($0)" }
    if count == 12 {
      #expect(page.stops.count == 1)
      #expect(offered == ["Message actions", "Reply", "Go to the original message"] + names + ["plan.pdf · Save"])
    } else {
      #expect(offered == ["Message actions", "Reply"])
      #expect(page.spoken.first?.contains("plan.pdf") == false, "it says itself what it is")
      #expect(Array(page.spoken.dropFirst()) == ["Go to the original message"] + names + ["plan.pdf · 1 MB", "Save"])
      let last = try page.stop("#c12"), first = try page.stop("#c2")
      #expect(last.frame.minX != first.frame.minX || last.frame.minY != first.frame.minY, "each where it is drawn")
      #expect(last.element.accessibilityActivate() && sent.sent == [.openChannel(id: "12")])
    }
  }

  /// A message this app cannot show stands where every message does, its head and its words at the left, not in the middle.
  @Test func aMessageThatCannotBeShownStandsAtTheLeft() async throws {
    let unknown = MessageRow(id: "1", author: person(Cast.mira), time: "20:11", body: .text([]), actions: [.reply])
    let known = MessageRow(id: "2", author: person(Cast.mira), time: "20:12", body: .text([.plain("hello")]), actions: [.reply])
    let page = await Hosted(VStack(spacing: 0) {
      MessageView(message: unknown, onAction: { _ in })
      MessageView(message: known, onAction: { _ in })
    })
    let stops = page.stops.filter { $0.element.accessibilityLabel?.contains("20:1") == true }
    #expect(stops.count == 2)
    guard stops.count == 2 else { return }
    // Each stop is as wide as what it says; both start at the row's margin, within the few points a line of words is set in by.
    #expect(abs(stops[0].frame.minX - stops[1].frame.minX) < 4, "\(stops.map(\.frame))")
  }

  /// Where nobody may react, a tap on a reaction tells who did, and there is no way to add one.
  @Test func withoutReactingAReactionTellsWhoItWas() async throws {
    let thumb = Emoji.sign("👍", name: "thumbs up")
    let message = MessageRow(id: "1", author: person(Cast.mira), time: "20:11", body: .text([.plain("hello")]), reactions: [Reaction(thumb, count: 3)], actions: [.copyText])
    let sent = Played<MessageRow, MessageAction>(message)
    let page = await Hosted(VStack { MessageView(message: message, onAction: sent.send) })
    let offered = try #require(page.stops.first?.element.accessibilityCustomActions)
    #expect(offered.map(\.name) == ["Message actions", "Copy text", "Thumbs up, 3 reactions", "Who reacted"])
    #expect(offered[2].run() && sent.sent == [.whoReacted(thumb)])
    let sheet = await Hosted(MessageActions(message: message, recent: [thumb], onAction: { _ in }, onClose: {}))
    #expect(sheet.spoken == ["Message actions · 1 action", "Copy text"])
  }

  /// Shown without a finger, and hidden again when the message becomes another one.
  @Test func aHiddenTextIsShownOnceItIsAskedFor() async throws {
    let message = MessageRow(id: "1", author: person(Cast.lin), time: "20:02", body: .text([.spoiler("the boss drops"), .plain(" today")]))
    let model = Played<OpenedParts, MessageAction>(OpenedParts()) { parts, action in
      var parts = parts
      parts.take(action, of: "1")
      return parts
    }
    let page = await Hosted(Watched(model: model) { parts, send in VStack { MessageView(message: message.with(parts["1"]), onAction: send) } })
    #expect(page.stops.first?.value == "Hidden text. Tap to show today")
    #expect(try #require(page.stops.first?.element.accessibilityCustomActions?.first).run())
    await page.settle()
    #expect(page.stops.first?.value == "the boss drops today")
    #expect(page.stops.first?.element.accessibilityCustomActions?.isEmpty != false)
    model.state.edited("1")
    await page.settle()
    #expect(page.stops.first?.value == "Hidden text. Tap to show today")
  }

  /// A list names nobody who is blocked, and shows nothing that is hidden.
  @Test func aRowOfAListSaysNothingThatIsHiddenOrBlocked() async throws {
    let hidden = try #require(MessageBody.text([.plain("look: "), .spoiler("the boss drops")]).excerpt()), blocked = try #require(MessageBody.blocked(shown: nil).excerpt())
    for (excerpt, words) in [(hidden, "Vex: Hidden text"), (blocked, "Blocked message")] {
      let group = DmRow(id: "1", people: [person(Cast.mira), person(Cast.sam)], title: "Crew", preview: .fromMember(name: "Vex", excerpt), time: "20:14")
      #expect(await Hosted(DmRowView(row: group, open: {}, actions: {}, markRead: {})).spoken == ["Crew · \(words) · 20:14"])
      let channel = ChannelRow(id: "1", name: "general", last: LastMessage(author: "Vex", excerpt), mark: .new(1))
      #expect(await Hosted(ChannelRowView(row: channel, open: {}, actions: {}, markRead: {})).stops.first?.value == "1 new · \(words)")
    }
    let answer = MessageRow(id: "1", author: person(Cast.mira), time: "20:14", body: .text([.plain("no")]), replyTo: .to(author: "Vex", blocked))
    let said = await Hosted(VStack { MessageView(message: answer, onAction: { _ in }) }).spoken.first ?? ""
    #expect(said.contains("the original message is from someone you blocked") && !said.contains("Vex"))
  }

  /// Signs that turn letters round are neither drawn nor said, and a file cannot hide its kind behind them.
  @Test func signsThatTurnLettersAreNotSaid() async throws {
    let turned = "invoice\u{202E}fdp.exe", name = "Mi\u{202E}ra"
    let message = MessageRow(id: "1", author: Person(id: "1", name: name, handle: "m", initials: "M"), time: "20:14", body: .text([.plain("see \u{2067}this")]), files: [.file(id: "f", name: turned, about: "1 MB", .ready)])
    let page = await Hosted(VStack {
      MessageView(message: message, onAction: { _ in })
      MessageField(state: .open(OpenField(text: "a", place: .channel("ge\u{202E}neral"), reply: .to(author: name, quote("hello")))), onAction: { _ in })
    })
    #expect(page.spoken == ["Mira, 20:14 · see this · invoicefdp.exe · 1 MB", "Replying to Mira", "Cancel reply", "Attach a photo or file", "Message #general · a", "Send"])
    #expect(page.stops.first?.element.accessibilityCustomActions?.map(\.name) == ["invoicefdp.exe · Save"])
  }

  // MARK: In words

  /// Whoever does not see the colour, or the screen, is told the same.
  @Test func theStateIsInWordsNotOnlyInColour() async throws {
    func labels(_ view: some View) async -> [String] { await Hosted(VStack { view }).spoken }
    #expect(await labels(Dock(state: DockState(mic: .muted, deafened: true, output: .earpiece), leave: .room, onAction: { _ in })) == ["Unmute", "Undeafen", "Sound output: Earpiece. Change", "Leave"])
    #expect(await labels(Dock(state: DockState(mic: .off, output: .headset), leave: .room, onAction: { _ in })) == ["Mic off", "Deafen", "Sound output: Headset. Change", "Leave"])
    for (presence, word) in zip([Presence.online, .idle, .doNotDisturb, .offline], ["online", "idle", "do not disturb", "offline"]) {
      #expect(await labels(MemberRowView(row: MemberRow(person: person(Cast.sam, presence)), open: {}, actions: {})) == ["Sam · \(word) · @sam"])
    }
    let row = DmRow(id: "bjorn", people: [person(Cast.bjorn, .idle)], title: "Björn", preview: .fromYou(quote("see you")), time: "18:02", mark: .mention(1))
    #expect(await labels(DmRowView(row: row, open: {}, actions: {}, markRead: {})) == ["Björn · 1 mention · You: see you · 18:02 · idle"])
    for isOn in [true, false] {
      let page = await Hosted(SwitchRow(title: "Sync", isOn: isOn, set: { _ in }))
      #expect(page.stops.first?.spoken.hasPrefix("Sync") == true && page.stops.first?.value == (isOn ? "On" : "Off"), "\(page.spoken)")
    }
    let person = person(Cast.ada)
    let failed = MessageRow(id: "1", author: person, own: true, time: "20:16", body: .text([.plain("and bring the rope")]), marks: [.notSent, .edited, .pinned])
    #expect(await labels(MessageView(message: failed, onAction: { _ in })).first == "Ada, 20:16 · you · and bring the rope · edited · pinned · not sent")
  }

  @Test func theWholeMessageIsSaidInTheDesignsOrder() async {
    let message = MessageRow(
      id: "1", author: person(Cast.bjorn), time: "19:52", body: .text([.plain(Cast.Messages.thursdayItIs)]), replyTo: .to(author: Cast.mira.name, quote(Cast.Messages.thursdayWorks)),
      reactions: [Reaction(.sign("👍", name: Cast.Reactions.thumbsUp), count: 3, yours: true), Reaction(.sign("🎉", name: Cast.Reactions.party), count: 1)],
      thread: ThreadChip(replies: 2, last: "20:14"))
    let page = await Hosted(MessageView(message: message, onAction: { _ in }))
    #expect(page.spoken.first == "Björn, 19:52 · then thursday it is · reply to Mira: thursday works · Thumbs up, 3 reactions, including yours · Party, 1 reaction · 2 replies · last 20:14")
  }

  // MARK: The field

  // At the largest text one line of the system face (44.2) and its padding are higher than the field's least height.
  @Test(arguments: [(1.0, 5, 48.0), (3.1, 3, 66.5)]) func theFieldGrowsToFiveLinesThenScrolls(text: Double, most: Int, first: Double) async throws {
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
    #expect(model.sent.last == .edit(Written("on my way", cursor: 9)))
  }

  /// One may write on while slow mode lasts: the field stays the same one, with its text and the keyboard. Only sending waits.
  @Test func inSlowModeOneMayWriteOn() async throws {
    var open = OpenField(text: "kept", place: .channel("general"))
    let model = Played<FieldState, FieldAction>(.open(open)), heard = Heard()
    let page = await Hosted(Watched(model: model) { MessageField(state: $0, onAction: $1) }, heard: heard)
    let field = try #require(page.views(UITextView.self).first)
    #expect(field.becomeFirstResponder())
    #expect(try !page.stop("Send").traits.contains(.notEnabled))
    for time in ["0:42", "0:41"] {
      open.slowFor = time
      model.state = .open(open)
      await page.settle()
      #expect(page.spoken == ["Slow mode is on. You can send again in \(time).", "Attach a photo or file", "Message #general · kept", "Send"])
    }
    #expect(page.views(UITextView.self).first === field && field.isFirstResponder)
    #expect(try page.stop("Send").traits.contains(.notEnabled))
    #expect(heard.said.isEmpty, "it would be said every second")
    field.insertText("!")
    await page.settle()
    #expect(model.sent.last.map { if case .edit = $0 { true } else { false } } == true)
    open.editing = .open // a change of an old message does not wait
    model.state = .open(open)
    await page.settle()
    #expect(!page.spoken.contains { $0.hasPrefix("Slow mode") })
    #expect(try !page.stop("Send").traits.contains(.notEnabled))
  }

  @Test func aClosedFieldSaysWhy() async throws {
    let reasons: [(FieldClosed, String)] = [
      (.mayNotWrite(channel: "general"), "You cannot send messages in #general."), (.onlySomeMayPost(channel: "news"), "Only some people can post in #news."),
      (.safety(.unknownDevice), Words.privacyOwnUnlisted()), (.safety(.otherIdentity), Words.privacyOwnChanged()), (.safety(.nothingToCompare), Words.s46SendingIsPausedHereThere()),
    ]
    for (reason, words) in reasons { #expect(await Hosted(MessageField(state: .closed(reason), onAction: { _ in })).spoken == [words]) }
  }

  @Test func aSearchThatFindsNoEmojiSaysSo() async throws {
    let state = EmojiState(query: "xyz", tab: .all, server: nil, groups: []), heard = Heard()
    let page = await Hosted(EmojiPicker(state: state, onAction: { _ in }, onClose: {}), heard: heard)
    #expect(page.spoken == ["Emoji", "Search emoji · xyz", "Recent", "All", "No emoji found"], "and without a server there is no tab for its own")
    #expect(heard.said == ["No emoji found"])
  }

  // MARK: Helpers

  private func quote(_ text: String) -> Excerpt { MessageBody.text([.plain(text)]).excerpt()! }
  private func person(_ one: CastPerson, _ presence: Presence = .online) -> Person { Person(one, presence) }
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

/// A sheet with a field and a button, over a page with one.
private struct FieldSheet: View {
  let model: Played<Bool, String>
  var leavesIn = 5.0

  var body: some View {
    Button { model.send("behind") } label: { Text(verbatim: "Behind").frame(maxWidth: .infinity, maxHeight: .infinity) }
      .withSheet(isOpen: model.state, onClose: {}) {
        BottomSheet(size: .small, title: "Sheet", onClose: {}) {
          LabelledField(label: "Field", text: "", kind: .invite, submit: { model.send("go") }) { model.send($0) }
          WideButton(title: "Go on") { model.send("pressed") }
        }
      }
      .environment(\.sheetLeaves, leavesIn)
  }
}

private struct TallSheet: View {
  var body: some View {
    Color.clear.withSheet(isOpen: true, onClose: {}) {
      BottomSheet(size: .small, title: "Tall", onClose: {}) { ForEach(1...30, id: \.self) { Text(verbatim: "Line \($0)").frame(height: 40) } }
    }
  }
}

extension MessageRow {
  fileprivate func with(_ opened: Opened) -> MessageRow {
    var row = self
    row.opened = opened
    return row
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
