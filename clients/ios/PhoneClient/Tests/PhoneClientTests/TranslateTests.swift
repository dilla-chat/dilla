import Foundation
import PhoneClient
import ScreenFixtures
import ScreenModels
import Testing

/// How the engine's rows become the conversation's: what the engine added after the freeze has a place on the screen.
@Suite struct TranslateTests {
  let days = Days(today: "Today", yesterday: "Yesterday")
  let mira = PersonView(id: "11", name: Cast.mira.name, handle: Cast.mira.handle)
  let lin = PersonView(id: "12", name: Cast.lin.name, handle: Cast.lin.handle)

  func message(
    _ key: String, _ state: MessageState = .sent, startsGroup: Bool = false, reply: ReplyView? = nil, origin: Origin = .live, removalUnchecked: Bool = false, sharedBelow: PersonView? = nil
  ) -> RowView {
    .message(MessageView(
      key: key, id: key, author: mira, own: false, atMs: 0, text: Cast.Messages.thursdayWorks, state: state, startsGroup: startsGroup, reply: reply, origin: origin, removalUnchecked: removalUnchecked,
      sharedBelow: sharedBelow))
  }

  func view(_ rows: [RowView] = [], state: PageState = .ready, earlier: Earlier = .noMore, joinedLater: Bool = false) -> ConversationView {
    ConversationView(id: "3", isDm: false, title: Cast.Channels.general, serverId: "2", serverName: Cast.midgard.name, people: [], state: state, earlier: earlier, joinedLater: joinedLater, rows: rows)
  }

  func content(_ view: ConversationView) -> ConversationContent { Translate.content(view, instance: Cast.midgard.host, days: days) }

  func rows(_ rows: [RowView]) -> [ConversationRow] {
    guard case .rows(let content) = content(view(rows)) else { return [] }
    return content.rows
  }

  /// The engine's body: each block a range of the spans, which are what is read and pressed; a bare link shows the engine's
  /// shortened text and opens the whole address; a spoiler's runs are one hidden span; mentions and channels lead where they name.
  @Test func theBodyIsLaidOutInBlocksOfTheSpans() throws {
    let host = Translate.host(Cast.midgard.host), address = "https://www.loot.example/maps/saturday/with-the-coffee-stain-and-more"
    let body: [Block] = [
      .heading(level: 2, [Run("Raid")]),
      .text([Run("bring "), Run("rope", strong: true), Run(" and "), Run("ask ", spoiler: 1), Run("Björn", spoiler: 1), Run(" "), Run("@Lin", mention: .person(id: "12", me: false))]),
      .code(text: "let x = 1", lang: "swift"),
      .text([Run(address, link: address, shown: "loot.example/maps/saturday/with-the-coffee-stain-…"), Run(" in "), Run("#loot", mention: .channel(id: "7")), Run(" "), Run("#gone", mention: .channel(id: nil))]),
      .list(ordered: true, start: 3, items: [Block.ListItem([Run("one")]), Block.ListItem([Run("two")], nested: Block.NestedList(ordered: false, start: 1, items: [[Run("a")]]))]),
    ]
    let message = MessageView(key: "m", id: "m", author: mira, own: false, atMs: 0, text: "", body: body, startsGroup: true)
    let row = Translate.message(message, on: Cast.midgard.host, days: days)
    let spans = try #require(row.body.spans)
    let link = try #require(Link.of(address))
    #expect(spans == [
      .plain("Raid"), .plain(" · "),
      .plain("bring "), .styled("rope", .strong), .plain(" and "), .spoiler("ask Björn"), .plain(" "), .mention(id: RemoteId(host, "12"), name: "Lin", you: false), .plain(" · "),
      .code("let x = 1"), .plain(" · "),
      .link(link.shown(as: "loot.example/maps/saturday/with-the-coffee-stain-…")), .plain(" in "), .channelLink(id: RemoteId(host, "7"), name: "loot"), .plain(" "), .plain("#gone"), .plain(" · "),
      .plain("one"), .plain(" · "), .plain("two"), .plain(" · "), .plain("a"),
    ])
    #expect(row.blocks == [
      .heading(level: 2, 0..<1), .text(2..<8), .code(at: 9, language: "swift"), .text(11..<16),
      .list(ordered: true, start: 3, items: [MessageBlock.ListItem(17..<18), MessageBlock.ListItem(19..<20, nested: MessageBlock.NestedList(ordered: false, start: 1, items: [21..<22]))]),
    ])
    #expect(row.excerpt?.kind == .hidden, "a spoiler hides the excerpt")
  }

  /// One spoiler number is one secret, as the engine numbers it: its parts in other blocks open together; another number apart.
  @Test func aSecretAcrossBlocksOpensWhole() {
    let body: [Block] = [.text([Run("the boss is "), Run("Björn", spoiler: 1)]), .quote([Run("in ", spoiler: 1), Run("disguise", spoiler: 1), Run(" and "), Run("Lin", spoiler: 2)])]
    let row = Translate.message(MessageView(key: "m", id: "m", author: mira, own: false, atMs: 0, text: "", body: body, startsGroup: true), on: Cast.midgard.host, days: days)
    guard let spans = row.body.spans else { Issue.record("no spans"); return }
    #expect(spans == [.plain("the boss is "), .spoiler("Björn"), .plain(" · "), .spoiler("in disguise"), .plain(" and "), .spoiler("Lin")])
    #expect(row.secrets == [[1, 3]])
    var opened = OpenedParts()
    opened.take(.showHidden(at: 3), of: row)
    #expect(opened["m"].hidden == [1, 3])
    opened.take(.showHidden(at: 5), of: row)
    #expect(opened["m"].hidden == [1, 3, 5])
  }

  /// The DM list's last line: one that cannot be read is hidden, as on Android, not "no messages".
  @Test func anUnreadableLastLineIsHiddenInTheListOfDms() {
    let line = LastLine(authorIsMe: false, author: Cast.mira.name, text: "", atMs: 0, kind: .cannotRead)
    let status = StatusView(phase: .ready, connection: .online, userId: "1", username: "ada")
    let shown = Translate.dms(DmsView(loaded: true, rows: [DmRowView(id: "1", title: Cast.mira.name, people: [mira], last: line)]), status: status, instance: Cast.midgard.host, days: days)
    guard case .ready(let rows) = shown.rows else { Issue.record("no rows"); return }
    #expect(rows.map(\.preview) == [.fromThem(.hidden)])
  }

  /// A body of one block of text is laid out as it always was: no blocks.
  @Test func aBodyOfOneTextIsNoLayout() {
    let row = Translate.message(MessageView(key: "m", id: "m", author: mira, own: false, atMs: 0, text: "hello", startsGroup: true), on: Cast.midgard.host, days: days)
    #expect(row.body == .text([.plain("hello")]) && row.blocks.isEmpty)
  }

  /// Where a group begins is the engine's to say, after a gap as anywhere: the phone adds no rule of its own.
  @Test func aGapStandsWhereTheEngineHasItAndAGroupBeginsWhereTheEngineSays() {
    let shown = rows([message("a"), .historyGap(key: "gap", unchecked: false), message("b", startsGroup: true), .historyGap(key: "later", unchecked: true), message("c"), message("d", startsGroup: true)])
    #expect(shown.map(\.id) == [.message("a"), .gap("gap"), .message("b"), .gap("later"), .message("c"), .message("d")])
    #expect(shown[1] == .gap(id: "gap", why: .notShared))
    #expect(shown[3] == .gap(id: "later", why: .unchecked))
    #expect(shown.compactMap(\.message).map(\.startsGroup) == [false, true, false, true])
  }

  @Test func whereAMessageComesFromIsMarkedOnIt() {
    let shown = rows([message("live"), message("archive", origin: .archive), message("shared", origin: .shared(by: lin)), message("unknown", origin: .shared(by: nil))]).compactMap(\.message)
    #expect(shown.map(\.marks) == [[], [.fromArchive], [.shared(by: Cast.lin.name)], []])
  }

  /// "Shared by {name}" stands under the message the engine sets it on, the last of a run: the phone makes no row of its own.
  @Test func whoSharedARunIsNamedUnderItsLastMessage() {
    let shown = rows([message("a", origin: .shared(by: lin)), message("b", origin: .shared(by: lin), sharedBelow: lin), message("c", origin: .shared(by: mira), sharedBelow: mira), message("d")])
    #expect(shown.map(\.id) == [.message("a"), .message("b"), .message("c"), .message("d")])
    #expect(shown.compactMap(\.message).map(\.sharedBelow) == [nil, Cast.lin.name, Cast.mira.name, nil])
  }

  @Test func aRemovalThatCouldNotBeCheckedSaysSo() {
    let shown = rows([message("checked", .deleted), message("unchecked", .deleted, removalUnchecked: true)]).compactMap(\.message)
    #expect(shown.map(\.body) == [.deleted, .removedUnchecked])
  }

  @Test func aReplyQuotesWhatItAnswersAndNamesNobodyThatIsBlocked() {
    let shown = rows([
      message("there", reply: ReplyView(id: "1", state: .there, author: lin, excerpt: Cast.Messages.raidTonight)),
      message("blocked", reply: ReplyView(id: "2", state: .there, author: lin, excerpt: "", blocked: true)),
      message("deleted", reply: ReplyView(id: "3", state: .deleted, author: lin, excerpt: "")),
      message("missing", reply: ReplyView(id: "4", state: .missing, author: nil, excerpt: "")),
      message("none"),
      message("mine", reply: ReplyView(id: "5", state: .there, author: lin, excerpt: Cast.Messages.raidTonight, mine: true)),
    ]).compactMap(\.message)
    #expect(shown.map(\.replyTo) == [
      .to(author: Cast.lin.name, MessageBody.text([.plain(Cast.Messages.raidTonight)]).excerpt()!), .to(author: "", MessageBody.blocked(shown: nil).excerpt()!), .deleted, .missing, nil,
      .to(author: Cast.lin.name, MessageBody.text([.plain(Cast.Messages.raidTonight)]).excerpt()!, mine: true),
    ], "a quote of one's own message is marked so; the name stays for a reader")
  }

  /// A failure has no rows and never waits; Try again only where opening once more may help.
  @Test func thePageStandsAsTheEngineSays() {
    let one = [message("a")]
    #expect(content(view(one, state: .failed(reason: .open, code: "E_TIMEOUT", canRetry: true))) == .failed(.couldNotLoad(canTryAgain: true)))
    #expect(content(view(one, state: .failed(reason: .open, code: "E_FORBIDDEN", canRetry: false))) == .failed(.couldNotLoad(canTryAgain: false)))
    #expect(content(view(one, state: .failed(reason: .feedRefused, code: "", canRetry: true))) == .failed(.refused))
    #expect(content(view(one, state: .failed(reason: .feedInvalid, code: "", canRetry: true))) == .failed(.didNotPass))
    // Waiting says it takes longer only once the session found it slow (after Motion.slowConnectionAfter).
    #expect(content(view(state: .joining)) == .loading(slow: false))
    #expect(Translate.content(view(state: .joining), instance: Cast.midgard.host, days: days, slow: true) == .loading(slow: true))
    #expect(Translate.waits(view(state: .joining)) && !Translate.waits(view(one, state: .joining)) && Translate.waits(nil))
    #expect(content(view(nil ?? [], state: .ready)) == .rows(ConversationRows([], older: .none, startAt: .newest, joinedLater: false)))
    // As on Android: a channel this app cannot understand yet shows none of its rows, and says what it waits for.
    #expect(content(view(one, state: .unsupported)) == .waitsForUpdate(instance: Cast.midgard.host, old: .app))
    for state: PageState in [.joining, .notAMember(rejoin: false), .notAMember(rejoin: true)] {
      guard case .rows(let shown) = content(view(one, state: state)) else { Issue.record("no rows: \(state)"); continue }
      #expect(shown.rows.map(\.id) == [.message("a")], "the rows stand: \(state)")
    }
    let open = FieldState.open(OpenField(place: .channel(Cast.Channels.general)))
    #expect(Translate.field(view(state: .notAMember(rejoin: true)), now: open) == .closed(.waitsToBeLetIn))
    #expect(Translate.field(view(state: .unsupported), now: open) == .closed(.waitsForUpdate))
    #expect(Translate.field(view(state: .ready), now: open) == open)
    #expect(Translate.field(view(state: .ready), now: .closed(.waitsToBeLetIn)) == open, "let in: the field opens")
  }

  @Test func theOlderMessagesAndAnEmptyPageAreTheEngines() {
    let older: [Earlier: ConversationRows.Older] = [.idle: .offered, .loading: .loading, .failed: .failed, .noMore: .none]
    for (earlier, shown) in older {
      guard case .rows(let page) = content(view([message("a")], earlier: earlier)) else { Issue.record("no rows"); continue }
      #expect(page.older == shown, "\(earlier)")
    }
    for joinedLater in [false, true] {
      guard case .rows(let page) = content(view(joinedLater: joinedLater)) else { Issue.record("no rows"); continue }
      #expect(page.joinedLater == joinedLater)
    }
  }

  /// What is hidden is the engine's cut, not the phone's own reading of "||".
  @Test func aMessageIsDrawnFromTheEnginesBody() {
    let text = "a ||b|| c \\|| d"
    let cut = MessageView(key: "k", id: "k", author: mira, own: false, atMs: 0, text: text, body: [.text([Run("a "), Run("b", spoiler: 1), Run(" c \\|| d")])], startsGroup: true)
    #expect(Translate.body(cut) == .text([.plain("a "), .spoiler("b"), .plain(" c \\|| d")]))
    #expect(Translate.spoilerNumbers(cut.body, on: Cast.midgard.host) == [1: 1], "the place of the hidden text, by the engine's number")
    let plain = MessageView(key: "k", id: "k", author: mira, own: false, atMs: 0, text: "a ||b\nc|| d", startsGroup: true)
    #expect(Translate.body(plain) == .text([.plain("a ||b\nc|| d")]), "across lines nothing is hidden")
  }

  /// Which day a DM's last line was written is the engine's; the words are the phone's.
  @Test func aDMsTimeFollowsTheEnginesDay() throws {
    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = try #require(TimeZone(identifier: "UTC"))
    calendar.locale = Locale(identifier: "en_US_POSIX")
    let monday = Date(timeIntervalSince1970: 1_798_416_000) // Monday 28 December 2026, 00:00 UTC
    let at = Int64(monday.timeIntervalSince1970 * 1000) + 10 * 3_600_000 + 42 * 60_000
    let days = Days(today: "Today", yesterday: "Yesterday", calendar: calendar, now: { monday })
    #expect(days.when(at, .yesterday) == "Yesterday")
    #expect(days.when(at, .thisWeek) == "Mon")
    #expect(days.when(at, .older) == "Dec 28")
    #expect(days.when(at, .today) == days.time(at))
  }
}
