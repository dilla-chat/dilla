import Foundation
import ScreenModels

/// How times and days are written: the app gives the words, so that this package has none of its own.
public struct Days: Sendable {
  public let today: String
  public let yesterday: String
  public let calendar: Calendar
  public let now: @Sendable () -> Date

  public init(today: String, yesterday: String, calendar: Calendar = .current, now: @escaping @Sendable () -> Date = { Date() }) {
    (self.today, self.yesterday, self.calendar, self.now) = (today, yesterday, calendar, now)
  }

  public var utcOffsetMinutes: Int32 { Int32(calendar.timeZone.secondsFromGMT(for: now()) / 60) }

  static func date(_ ms: Int64) -> Date { Date(timeIntervalSince1970: Double(ms) / 1000) }

  public func time(_ ms: Int64) -> String { Self.date(ms).formatted(Date.FormatStyle(date: .omitted, time: .shortened, calendar: calendar, timeZone: calendar.timeZone)) }

  public func day(_ ms: Int64) -> String {
    let date = Self.date(ms)
    if calendar.isDate(date, inSameDayAs: now()) { return today }
    if let before = calendar.date(byAdding: .day, value: -1, to: now()), calendar.isDate(date, inSameDayAs: before) { return yesterday }
    return date.formatted(Date.FormatStyle(calendar: calendar, timeZone: calendar.timeZone).weekday(.wide).day().month(.wide))
  }

  /// From now to the start of the next day, when a DM's day changes.
  public var untilTomorrow: Duration {
    let now = now()
    let next = calendar.nextDate(after: now, matching: DateComponents(hour: 0, minute: 0, second: 0), matchingPolicy: .nextTime) ?? now.addingTimeInterval(86_400)
    return .milliseconds(Int64((next.timeIntervalSince(now) * 1000).rounded()))
  }

  /// A DM's time, by the engine's day: today the time, yesterday the word, this week the weekday ("Mon"), else the date.
  public func when(_ ms: Int64, _ day: DayHint) -> String {
    let style = Date.FormatStyle(locale: calendar.locale ?? .current, calendar: calendar, timeZone: calendar.timeZone)
    return switch day {
    case .today: time(ms)
    case .yesterday: yesterday
    case .thisWeek: Self.date(ms).formatted(style.weekday(.abbreviated))
    case .older: Self.date(ms).formatted(style.day().month(.abbreviated))
    }
  }
}

/// The engine's records as the screens' states. Nothing here is decided again: the order, the groups and the day lines are the engine's.
public enum Translate {
  /// An address as a person reads it: the host, and the port where there is one.
  public static func shown(_ address: String) -> String {
    guard let url = URL(string: address), let host = url.host() else { return address }
    return url.port.map { "\(host):\($0)" } ?? host
  }

  public static func host(_ instance: String) -> ScreenModels.Host {
    // The engine keeps a whole address (https://host[:port]); the screens name the host. A name that is none still gets an id that
    // matches nothing.
    ScreenModels.Host.of(shown(instance)) ?? ScreenModels.Host.of("unknown.invalid")!
  }

  public static func person(_ view: PersonView, on instance: String) -> Person {
    Person(id: RemoteId(host(instance), view.id), name: view.name, handle: view.handle, initials: AvatarRule.initials(of: view.name), isBot: view.isBot)
  }

  static func mark(_ badge: Badge) -> Mark { badge.mentions > 0 ? .mention(Int(badge.mentions)) : badge.unread > 0 ? .new(Int(badge.unread)) : .none }

  static func connection(_ status: StatusView) -> ConnectionLine? {
    switch status.connection {
    case .online: nil
    case .connecting: .catchingUp
    case .offline: .offline
    }
  }

  static func excerpt(_ line: LastLine) -> Excerpt? {
    switch line.kind {
    case .text: MessageBody.text([.plain(line.text)]).excerpt()
    case .picture: MessageBody.text([]).excerpt(holds: .pictures(1))
    case .file: MessageBody.text([]).excerpt(holds: .files(1))
    case .other: MessageBody.text([]).excerpt(holds: .other)
    case .deleted: MessageBody.deleted.excerpt()
    // As on Android: a line this phone cannot read stands as hidden, not as no messages at all.
    case .cannotRead: .hidden
    case .blocked: MessageBody.blocked(shown: nil).excerpt()
    }
  }

  /// v0 shows one server: the first in the server's order.
  public static func home(_ view: HomeView, status: StatusView, instance: String) -> HomeState {
    let marks = TabMarks(messages: mark(view.dmBadge))
    guard view.loaded else { return HomeState(server: nil, connection: connection(status), rows: .loading, tabs: marks) }
    guard let server = view.servers.first else {
      return HomeState(server: nil, connection: connection(status), rows: .noServer(instance: host(instance), handle: status.username), tabs: marks)
    }
    // A voice channel with its people where the engine has them, else with nobody.
    let voice = Dictionary(view.voiceRows.filter { $0.serverId == server.id }.map { ($0.channelId, $0) }, uniquingKeysWith: { first, _ in first })
    let rows = server.channels.filter { $0.kind == .text || $0.kind == .voice }.sorted { $0.position < $1.position }.map { channel in
      if channel.kind == .voice {
        return HomeRow.voice(voice[channel.id].map { voiceRow($0, on: instance) } ?? VoiceRow(id: RemoteId(host(instance), channel.id), name: channel.name))
      }
      return HomeRow.channel(ChannelRow(id: RemoteId(host(instance), channel.id), name: channel.name, mark: mark(channel.badge), isPrivate: channel.isPrivate))
    }
    let inVoice = voice.values.reduce(0) { $0 + Int($1.count) }
    return HomeState(
      server: ServerHead(id: RemoteId(host(instance), server.id), name: server.name, online: 0, inVoice: inVoice), connection: connection(status), rows: .ready(rows), tabs: marks)
  }

  public static func dms(_ view: DmsView, status: StatusView, instance: String, days: Days) -> DmsState {
    guard view.loaded else { return DmsState(rows: .loading, online: 0, connection: connection(status)) }
    let rows = view.rows.map { dm in
      let preview: DmPreview = dm.last.flatMap { line in
        // A blocked line names nobody.
        excerpt(line).map { line.authorIsMe ? .fromYou($0) : dm.isGroup && line.kind != .blocked ? .fromMember(name: line.author, $0) : .fromThem($0) }
      } ?? .noMessages
      return DmRow(id: RemoteId(host(instance), dm.id), people: dm.people.map { person($0, on: instance) }, title: dm.title, preview: preview, time: dm.last.map { days.when($0.atMs, $0.day) } ?? "", mark: mark(dm.badge))
    }
    return DmsState(rows: .ready(rows), online: 0, connection: connection(status))
  }

  public static func body(_ message: MessageView, on instance: String = "") -> MessageBody {
    switch message.state {
    case .deleted: message.removalUnchecked ? .removedUnchecked : .deleted
    case .cannotRead: .unreadable
    case .sent where message.blocked: .blocked(shown: nil)
    case .sent, .sending, .failed: .text(laidOut(message.body, on: instance).spans)
    }
  }

  /// The engine's body as the screens have it: the spans, in the order they are read, and the blocks as ranges of them. What lies
  /// between two blocks, items or cells is " · " of no block: so a reader hears them apart, as on Android. A body of one block of text has no blocks: it is laid out as it always was.
  /// `secrets`: the places of hidden texts that share the engine's number, across blocks, where there is more than one.
  public static func laidOut(_ body: [Block], on instance: String) -> (spans: [Span], blocks: [MessageBlock], secrets: [[Int]]) {
    let laid = layOut(body, on: instance)
    return (laid.spans, laid.blocks, laid.secret.values.filter { $0.count > 1 }.sorted { $0[0] < $1[0] })
  }

  /// The engine's number of each hidden text, by its place among the spans: what copyText is told was opened.
  public static func spoilerNumbers(_ body: [Block], on instance: String) -> [Int: Int] {
    var numbers: [Int: Int] = [:]
    for (number, places) in layOut(body, on: instance).secret { for place in places { numbers[place] = number } }
    return numbers
  }

  private static func layOut(_ body: [Block], on instance: String) -> (spans: [Span], blocks: [MessageBlock], secret: [Int: [Int]]) {
    var spans: [Span] = []
    var secret: [Int: [Int]] = [:]
    let host = host(instance)
    func add(_ runs: [Run]) -> Range<Int> {
      let start = spans.count
      var hidden: (number: Int, text: String)?
      func hide() {
        guard let shown = hidden else { return }
        secret[shown.number, default: []].append(spans.count)
        spans.append(.spoiler(shown.text))
        hidden = nil
      }
      for run in runs {
        if let number = run.spoiler {
          if hidden?.number != number { hide() }
          hidden = (number, (hidden?.text ?? "") + run.text)
          continue
        }
        hide()
        spans.append(span(run, host))
      }
      hide()
      return start..<spans.count
    }
    func between(_ text: String) { spans.append(.plain(text)) }
    var blocks: [MessageBlock] = []
    for block in body {
      if !blocks.isEmpty { between(" · ") }
      switch block {
      case .text(let runs): blocks.append(.text(add(runs)))
      case .quote(let runs): blocks.append(.quote(add(runs)))
      case .heading(let level, let runs): blocks.append(.heading(level: level, add(runs)))
      case .code(let text, let lang):
        spans.append(.code(text))
        blocks.append(.code(at: spans.count - 1, language: lang))
      case .list(let ordered, let start, let items):
        var laid: [MessageBlock.ListItem] = []
        for item in items {
          if !laid.isEmpty { between(" · ") }
          let own = add(item.runs)
          let nested = item.nested.map { nested in
            MessageBlock.NestedList(ordered: nested.ordered, start: nested.start, items: nested.items.map { between(" · "); return add($0) })
          }
          laid.append(MessageBlock.ListItem(own, nested: nested))
        }
        blocks.append(.list(ordered: ordered, start: start, items: laid))
      case .table(let head, let rows):
        func row(_ cells: [[Run]]) -> [Range<Int>] { cells.enumerated().map { at, cell in if at > 0 { between(" · ") }; return add(cell) } }
        let top = row(head)
        let rest = rows.map { between(" · "); return row($0) }
        blocks.append(.table(head: top, rows: rest))
      }
    }
    if blocks.count == 1, case .text = blocks[0] { blocks = [] }
    return (spans, blocks, secret)
  }

  /// One run as a span: what it leads to first, then how it is set.
  private static func span(_ run: Run, _ host: ScreenModels.Host) -> Span {
    if let address = run.link, let link = Link.of(address) { return .link(link.shown(as: run.shown ?? run.text)) }
    switch run.mention {
    case .person(let id, let me): return .mention(id: RemoteId(host, id), name: String(run.text.drop { $0 == "@" }), you: me)
    // "@everyone" and "@here" lead nowhere: as yours where they mean you, else strong.
    case .everyone(let me), .here(let me):
      return me ? .mention(id: RemoteId(host, ""), name: String(run.text.drop { $0 == "@" }), you: true) : .styled(run.text, .strong)
    case .channel(let id?): return .channelLink(id: RemoteId(host, id), name: String(run.text.drop { $0 == "#" }))
    case .channel(nil), .unknown: return .plain(run.text)
    case nil: break
    }
    if run.code { return .code(run.text) }
    let style: SpanStyle = [run.strong ? .strong : [], run.em ? .em : [], run.strike ? .strike : [], run.muted ? .muted : []]
    return style.isEmpty ? .plain(run.text) : .styled(run.text, style)
  }

  /// One whose author is not known yet stands as nobody: no name, no letters.
  static let nobody = PersonView(id: "", name: "", handle: "")

  /// Where a group begins, after a gap as anywhere, is the engine's `startsGroup`.
  public static func message(_ message: MessageView, on instance: String, days: Days) -> MessageRow {
    var marks: Set<MessageMark> = message.edited ? [.edited] : []
    switch message.origin {
    case .live: break
    case .archive: marks.insert(.fromArchive)
    // A sharer the device does not know is not named.
    case .shared(let by): if let by { marks.insert(.shared(by: by.name)) }
    }
    if message.state == .sending { marks.insert(.sending) }
    if message.state == .failed { marks.insert(.notSent) }
    let readable = message.state == .sent || message.state == .sending || message.state == .failed
    return MessageRow(
      // A blocked message names nobody, and stands alone.
      id: message.key, author: person(message.blocked ? nobody : message.author ?? nobody, on: instance), own: message.own, time: days.time(message.atMs), startsGroup: message.startsGroup, body: body(message, on: instance), replyTo: reply(message.reply),
      reactions: message.reactions.map { Reaction(.sign($0.emoji, name: $0.emoji), count: Int($0.count), yours: $0.mine) }, marks: marks, actions: readable ? [.copyText] : [], sharedBelow: message.sharedBelow?.name,
      blocks: readable && !message.blocked ? laidOut(message.body, on: instance).blocks : [],
      secrets: readable && !message.blocked ? laidOut(message.body, on: instance).secrets : [],
      blockedWords: readable && message.blocked ? laidOut(message.body, on: instance).spans : nil)
  }

  /// What a message answers. A quote of somebody this person blocked names nobody and shows nothing of it; one with no words to show
  /// (the engine's excerpt is empty) shows nothing either, as Android has it.
  public static func reply(_ reply: ReplyView?) -> ReplyLine? {
    guard let reply else { return nil }
    switch reply.state {
    case .there:
      let quoted: MessageBody = reply.blocked ? .blocked(shown: nil) : .text([.plain(reply.excerpt)])
      guard let excerpt = quoted.excerpt() ?? MessageBody.text([.spoiler(reply.excerpt)]).excerpt() else { return .missing }
      return .to(author: reply.blocked ? "" : reply.author?.name ?? "", excerpt, mine: reply.mine && !reply.blocked)
    case .deleted: return .deleted
    case .missing: return .missing
    }
  }

  public static func place(_ view: ConversationView, instance: String) -> ConversationPlace {
    if view.isDm, view.people.count == 1, let peer = view.people.first { return .dm(person(peer, on: instance), about: "@\(peer.handle)") }
    if view.isDm { return .group(title: view.title, people: view.people.count + 1) }
    return .channel(name: view.title, server: view.serverName ?? "", members: nil)
  }

  public static func fieldPlace(_ view: ConversationView) -> FieldPlace { view.isDm ? .dm(view.title) : .channel(view.title) }

  /// Whether the page waits with nothing to show.
  public static func waits(_ view: ConversationView?) -> Bool {
    guard let view else { return true }
    if case .joining = view.state { return view.rows.isEmpty }
    return false
  }

  /// What the page shows, as the engine's state says: a failure has no rows and never waits; joining waits only while nothing stands.
  /// `slow`: it has waited longer than the design's slow-connection-after (the session keeps that time).
  public static func content(_ view: ConversationView?, instance: String, days: Days, slow: Bool = false) -> ConversationContent {
    guard let view else { return .loading(slow: slow) }
    switch view.state {
    case .failed(.feedRefused, _, _): return .failed(.refused)
    case .failed(.feedInvalid, _, _): return .failed(.didNotPass)
    case .failed(.open, _, let canRetry): return .failed(.couldNotLoad(canTryAgain: canRetry))
    case .joining where view.rows.isEmpty: return .loading(slow: slow)
    // As on Android: an instance this app does not understand yet. The engine says so of the app, not of the instance.
    case .unsupported: return .waitsForUpdate(instance: host(instance).shown, old: .app)
    case .ready, .joining, .notAMember: break
    }
    var rows: [ConversationRow] = []
    for row in view.rows {
      switch row {
      case .day(let key, let start): rows.append(.day(id: key, day: days.day(start)))
      case .message(let message):
        if message.key == view.newFromKey { rows.append(.new) }
        rows.append(.message(Self.message(message, on: instance, days: days)))
      case .historyGap(let key, let unchecked): rows.append(.gap(id: key, why: unchecked ? .unchecked : .notShared))
      }
    }
    let older: ConversationRows.Older = switch view.earlier {
    case .idle: .offered
    case .loading: .loading
    case .failed: .failed
    case .noMore: .none
    }
    return .rows(ConversationRows(rows, older: older, startAt: view.newFromKey == nil ? .newest : .new, joinedLater: view.joinedLater))
  }

  /// The field: closed while this device waits to be let in, or for the update; else the one that is open, or a new one.
  public static func field(_ view: ConversationView?, now: FieldState) -> FieldState {
    switch view?.state {
    case .notAMember: return .closed(.waitsToBeLetIn)
    case .unsupported: return .closed(.waitsForUpdate)
    case nil: return now
    case .ready, .joining, .failed:
      guard let view, case .closed = now else { return now }
      return .open(OpenField(place: fieldPlace(view)))
    }
  }
}
