import Foundation

// The engine's surface as clients/phone-engine/SURFACE.md froze it on 30 December 2026, in Swift. The names are those that UniFFI gives
// the generated module `PhoneEngine`, so the adapter over it is one line for each call. Every call may block: `Calls` makes them off the
// main thread. State is asked for after `nextChange`; errors carry a code and nothing else.

/// A refusal of the engine: the code, and for `E_RATE_LIMITED` how long until the next try.
public struct EngineError: Error, Equatable, Sendable, CustomStringConvertible {
  public let code: String
  public let seconds: UInt32?
  public init(_ code: String, seconds: UInt32? = nil) { (self.code, self.seconds) = (code, seconds) }
  public var description: String { "EngineError(\(code))" }

  public static let unauthenticated = "E_UNAUTHENTICATED"
  public static let rateLimited = "E_RATE_LIMITED"
  public static let network = "E_NETWORK"
  public static let timeout = "E_TIMEOUT"
  public static let noAssertion = "E_NO_ASSERTION"
  public static let keyLength = "E_KEY_LENGTH"
  public static let recoveryKey = "E_RECOVERY_KEY"
  public static let forbidden = "E_FORBIDDEN"
  public static let signInExpired = "E_SIGNIN_EXPIRED"
  public static let address = "E_ADDRESS"
  public static let running = "E_RUNNING"
  public static let stopped = "E_STOPPED"
  public static let keystore = "E_KEYSTORE"
  public static let passkeyCancelled = "E_PASSKEY_CANCELLED"
  public static let passkeyUnknown = "E_PASSKEY_UNKNOWN"
  public static let passkeyOtherAccount = "E_PASSKEY_OTHER_ACCOUNT"

  /// The answer may have been lost, and what was asked may have happened.
  public var mayHaveArrived: Bool { code == Self.network || code == Self.timeout }
}

/// Written by the phone: the Keychain. The engine calls it from its own threads, at any time while a client runs.
public protocol KeyStore: Sendable {
  func get(account: String) throws -> Data?
  func set(account: String, secret: Data) throws
  /// A missing entry is no error.
  func delete(account: String) throws
}

public struct InstanceRow: Equatable, Sendable {
  public var id: String
  public var address: String
  public var host: String
  public init(id: String, address: String, host: String) { (self.id, self.address, self.host) = (id, address, host) }
}

/// One per app.
public protocol Engine: AnyObject, Sendable {
  func canonicalAddress(text: String, allowLoopback: Bool) throws -> String
  func instances() throws -> [InstanceRow]
  func signIn(address: String) throws -> any SignInFlow
  /// Fails at once with `E_RUNNING` if another client runs.
  func start(instanceId: String) throws -> any PhoneClient
}

public enum Owed: Equatable, Sendable { case nothing, code, passkey }

public enum Enrolled: Equatable, Sendable {
  case ready
  case finishAtStart(code: String)
}

public protocol SignInFlow: AnyObject, Sendable {
  func instanceId() -> String
  func address() -> String
  func login(username: String, password: String) throws -> Owed
  func code(code: String) throws
  /// A passkey on the instance's own page, alone or as the factor a login owes: the page's address, which the app opens in a sheet.
  func passkeyPage() throws -> String
  /// Blocks until the page has a passkey (at most two minutes) and signs in with it; `E_PASSKEY_CANCELLED` once cancelled.
  func passkeyResult() throws -> Owed
  /// Ends the wait of `passkeyResult` at once. Does not block.
  func cancelPasskey()
  /// The key as typed: the engine takes out spaces and dashes.
  func addDevice(recoveryKey: String) throws -> Enrolled
  func addDeviceWithBackupCode(backupCode: String, recoveryKey: String) throws -> Enrolled
  /// Ends the flow; nothing of it is kept but the instance in the list.
  func end()
}

/// One running account.
public protocol PhoneClient: AnyObject, Sendable {
  /// At most 60 s; `E_STOPPED` after `stop`, which ends the loop.
  func nextChange(waitMs: UInt64) throws -> UInt64?
  func status() throws -> StatusView
  func home() throws -> HomeView
  /// Each row's `last.day` is worked out for this offset, from now: read it again when the day turns.
  func dms(utcOffsetMinutes: Int32) throws -> DmsView
  func open(conversationId: String) throws
  func close(conversationId: String) throws
  func conversation(conversationId: String, utcOffsetMinutes: Int32) throws -> ConversationView?
  func loadEarlier(conversationId: String) throws
  func markRead(conversationId: String) throws
  func send(conversationId: String, text: String, replyTo: String?) throws -> String
  func takeBack(conversationId: String) throws -> String?
  func react(conversationId: String, messageId: String, emoji: String, on: Bool) throws
  func reconnect() throws
  /// The object is dead after it.
  func stop() throws
}

public enum Phase: Equatable, Sendable { case loading, ready, noAccount, revoked, failed, tooOld, instanceTooOld, factorSetup }
public enum Connection: Equatable, Sendable { case offline, connecting, online }

public struct StatusView: Equatable, Sendable {
  public var phase: Phase
  public var failure: String?
  public var connection: Connection
  public var userId: String?
  public var username: String
  /// The history restore after a sign-in with the recovery key.
  public var restore: RestoreView
  public init(phase: Phase, failure: String? = nil, connection: Connection, userId: String?, username: String, restore: RestoreView = RestoreView()) {
    (self.phase, self.failure, self.connection, self.userId, self.username, self.restore) = (phase, failure, connection, userId, username, restore)
  }
}

/// None: no restore under way. Restoring: `done` of `total` chunks read. Done: every chunk was tried, `gaps` of them in vain; then
/// `done` and `total` are 0. Counts only, no names.
public enum RestorePhase: Equatable, Sendable { case none, restoring, done, noArchive }
public struct RestoreView: Equatable, Sendable {
  public var phase: RestorePhase
  public var done: UInt32
  public var total: UInt32
  public var gaps: UInt32
  public init(phase: RestorePhase = .none, done: UInt32 = 0, total: UInt32 = 0, gaps: UInt32 = 0) { (self.phase, self.done, self.total, self.gaps) = (phase, done, total, gaps) }
}

public struct Badge: Equatable, Sendable {
  public var unread: UInt32
  public var mentions: UInt32
  public init(unread: UInt32 = 0, mentions: UInt32 = 0) { (self.unread, self.mentions) = (unread, mentions) }
}

public enum ChannelKind: Equatable, Sendable { case text, voice, category, other }

public struct ChannelView: Equatable, Sendable {
  public var id: String
  public var name: String
  public var kind: ChannelKind
  public var parentId: String?
  public var position: UInt32
  public var isPrivate: Bool
  public var badge: Badge
  public init(id: String, name: String, kind: ChannelKind = .text, parentId: String? = nil, position: UInt32, isPrivate: Bool = false, badge: Badge = Badge()) {
    (self.id, self.name, self.kind, self.parentId, self.position, self.isPrivate, self.badge) = (id, name, kind, parentId, position, isPrivate, badge)
  }
}

public struct ServerView: Equatable, Sendable {
  public var id: String
  public var name: String
  public var badge: Badge
  public var channels: [ChannelView]
  public init(id: String, name: String, badge: Badge = Badge(), channels: [ChannelView]) { (self.id, self.name, self.badge, self.channels) = (id, name, badge, channels) }
}

public struct HomeView: Equatable, Sendable {
  public var loaded: Bool
  public var servers: [ServerView]
  public var dmBadge: Badge
  public init(loaded: Bool, servers: [ServerView], dmBadge: Badge = Badge()) { (self.loaded, self.servers, self.dmBadge) = (loaded, servers, dmBadge) }
}

public struct PersonView: Equatable, Sendable {
  public var id: String
  public var name: String
  public var handle: String
  public var isBot: Bool
  public init(id: String, name: String, handle: String, isBot: Bool = false) { (self.id, self.name, self.handle, self.isBot) = (id, name, handle, isBot) }
}

/// `blocked`: the newest message is from somebody this person blocked, and the text is empty.
public enum LineKind: Equatable, Sendable { case text, picture, file, other, deleted, cannotRead, blocked }

/// Where a message comes from: live, this account's archive, or history another member shared (`by`, where it is known).
public enum Origin: Equatable, Sendable {
  case live
  case archive
  case shared(by: PersonView?)
}

public struct LastLine: Equatable, Sendable {
  public var authorIsMe: Bool
  public var author: String
  public var text: String
  public var atMs: Int64
  public var kind: LineKind
  /// Which day it was written, against today: the engine's to say, the words the phone's own.
  public var day: DayHint
  public init(authorIsMe: Bool, author: String, text: String, atMs: Int64, kind: LineKind = .text, day: DayHint = .today) {
    (self.authorIsMe, self.author, self.text, self.atMs, self.kind, self.day) = (authorIsMe, author, text, atMs, kind, day)
  }
}

public struct DmRowView: Equatable, Sendable {
  public var id: String
  public var isGroup: Bool
  public var title: String
  public var people: [PersonView]
  public var last: LastLine?
  public var badge: Badge
  public init(id: String, isGroup: Bool = false, title: String, people: [PersonView], last: LastLine?, badge: Badge = Badge()) {
    (self.id, self.isGroup, self.title, self.people, self.last, self.badge) = (id, isGroup, title, people, last, badge)
  }
}

public struct DmsView: Equatable, Sendable {
  public var loaded: Bool
  public var rows: [DmRowView]
  public init(loaded: Bool, rows: [DmRowView]) { (self.loaded, self.rows) = (loaded, rows) }
}

/// Today (or later, a clock ahead): the time. Yesterday. This week (2 to 6 days): the weekday. Older: the date.
public enum DayHint: Equatable, Sendable { case today, yesterday, thisWeek, older }

/// The engine's ConversationState (a name the screens have taken): what a page shows besides its rows, the first that holds (SURFACE.md).
public enum PageState: Equatable, Sendable {
  case ready
  /// Loading; rows the store holds may stand, and a send waits for the group.
  case joining
  /// The field is closed: this device waits to be let in, or (`rejoin`) let back in. The rows stand.
  case notAMember(rejoin: Bool)
  /// A channel this app cannot read: the update.
  case unsupported
  /// No rows, never loading. `canRetry`: Try again is `open` once more.
  case failed(reason: FailReason, code: String, canRetry: Bool)
}
public enum FailReason: Equatable, Sendable { case feedRefused, feedInvalid, open }
/// The older messages: Idle offers them, Loading gets them, Failed got none, NoMore is the beginning.
public enum Earlier: Equatable, Sendable { case idle, loading, failed, noMore }
/// A message's text cut at its spoilers, by the engine.
public enum TextSpan: Equatable, Sendable { case plain(String), spoiler(String) }

/// A message's body as the desktop's markdown reads it (`MessageView.body`).
public enum Block: Equatable, Sendable {
  case text([Run])
  case code(text: String, lang: String?)
  case quote([Run])
  case heading(level: Int, [Run])
  case list(ordered: Bool, start: Int, items: [ListItem])
  case table(head: [[Run]], rows: [[[Run]]])

  public struct ListItem: Equatable, Sendable {
    public var runs: [Run]
    public var nested: NestedList?
    public init(_ runs: [Run], nested: NestedList? = nil) { (self.runs, self.nested) = (runs, nested) }
  }
  public struct NestedList: Equatable, Sendable {
    public var ordered: Bool
    public var start: Int
    public var items: [[Run]]
    public init(ordered: Bool, start: Int, items: [[Run]]) { (self.ordered, self.start, self.items) = (ordered, start, items) }
  }
}

/// One run of a body, in one style (`SpanView`).
public struct Run: Equatable, Sendable {
  public enum Mention: Equatable, Sendable { case person(id: String, me: Bool), everyone(me: Bool), here(me: Bool), unknown, channel(id: String?) }
  /// What is shown; a bare link's whole address, a mention's label, a custom emoji's ":name:".
  public var text: String
  public var strong = false, em = false, strike = false, code = false, muted = false
  /// The spoiler it is in, numbered in the message's order.
  public var spoiler: Int?
  /// The full address it opens.
  public var link: String?
  /// A bare link as the phones show it: drawn in place of `text`.
  public var shown: String?
  public var mention: Mention?
  /// A custom emoji's name; its picture is not drawn yet.
  public var emoji: String?
  public init(
    _ text: String, strong: Bool = false, em: Bool = false, strike: Bool = false, code: Bool = false, muted: Bool = false, spoiler: Int? = nil, link: String? = nil, shown: String? = nil,
    mention: Mention? = nil, emoji: String? = nil
  ) {
    (self.text, self.strong, self.em, self.strike, self.code, self.muted, self.spoiler) = (text, strong, em, strike, code, muted, spoiler)
    (self.link, self.shown, self.mention, self.emoji) = (link, shown, mention, emoji)
  }
}
public enum MessageState: Equatable, Sendable { case sent, sending, failed, cannotRead, deleted }
public enum ReplyState: Equatable, Sendable { case there, deleted, missing }

public struct ReplyView: Equatable, Sendable {
  public var id: String
  public var state: ReplyState
  public var author: PersonView?
  public var excerpt: String
  /// It quotes somebody this person blocked: the excerpt is empty, and the quote reads "Blocked message" with no name.
  public var blocked: Bool
  /// It quotes this person's own message (as MessageView.own).
  public var mine: Bool
  public init(id: String, state: ReplyState, author: PersonView?, excerpt: String, blocked: Bool = false, mine: Bool = false) {
    (self.id, self.state, self.author, self.excerpt, self.blocked, self.mine) = (id, state, author, excerpt, blocked, mine)
  }
}

public struct ReactionView: Equatable, Sendable {
  public var emoji: String
  public var count: UInt32
  public var mine: Bool
  public init(emoji: String, count: UInt32, mine: Bool) { (self.emoji, self.count, self.mine) = (emoji, count, mine) }
}

public struct MessageView: Equatable, Sendable {
  public var key: String
  public var id: String?
  public var seq: UInt64?
  public var author: PersonView?
  public var own: Bool
  public var fromThisPhone: Bool
  public var atMs: Int64
  /// As written, spoilers included: for copying.
  public var text: String
  /// What is drawn: the text cut at its spoilers. Goes once `body` is drawn on both phones.
  public var spans: [TextSpan]
  /// What is drawn: the text as the desktop's markdown reads it.
  public var body: [Block]
  public var state: MessageState
  public var failure: String?
  public var edited: Bool
  public var startsGroup: Bool
  public var reply: ReplyView?
  public var reactions: [ReactionView]
  public var mentionsMe: Bool
  public var hasFiles: Bool
  public var origin: Origin
  /// With `deleted`: this device could not check who removed it.
  public var removalUnchecked: Bool
  /// Somebody this person blocked wrote it.
  public var blocked: Bool
  /// "Shared by {name}" under this message: the last of a run, within one group, that one member shared.
  public var sharedBelow: PersonView?
  public init(
    key: String, id: String?, seq: UInt64? = nil, author: PersonView?, own: Bool, fromThisPhone: Bool = false, atMs: Int64, text: String, spans: [TextSpan]? = nil, body: [Block]? = nil, state: MessageState = .sent, failure: String? = nil,
    edited: Bool = false, startsGroup: Bool, reply: ReplyView? = nil, reactions: [ReactionView] = [], mentionsMe: Bool = false, hasFiles: Bool = false,
    origin: Origin = .live, removalUnchecked: Bool = false, blocked: Bool = false, sharedBelow: PersonView? = nil
  ) {
    self.sharedBelow = sharedBelow
    (self.key, self.id, self.seq, self.author, self.own, self.fromThisPhone, self.atMs, self.text) = (key, id, seq, author, own, fromThisPhone, atMs, text)
    // Without spans, the text stands plain (and an empty one has none), as the stand-in has it.
    self.spans = spans ?? (text.isEmpty ? [] : [.plain(text)])
    // Without a body, the spans in one block of text, a spoiler each.
    var spoiler = 0
    self.body = body ?? (self.spans.isEmpty ? [] : [.text(self.spans.map { span in
      switch span {
      case .plain(let text): return Run(text)
      case .spoiler(let text): spoiler += 1; return Run(text, spoiler: spoiler)
      }
    })])
    (self.state, self.failure, self.edited, self.startsGroup, self.reply, self.reactions, self.mentionsMe, self.hasFiles) = (state, failure, edited, startsGroup, reply, reactions, mentionsMe, hasFiles)
    (self.origin, self.removalUnchecked, self.blocked) = (origin, removalUnchecked, blocked)
  }
}

public enum RowView: Equatable, Sendable {
  case day(key: String, dayStartMs: Int64)
  case message(MessageView)
  /// Earlier messages that were not shared with this device; or, `unchecked`, some that could not be checked yet.
  case historyGap(key: String, unchecked: Bool)
}

public struct ConversationView: Equatable, Sendable {
  public var id: String
  public var isDm: Bool
  public var title: String
  public var serverId: String?
  public var serverName: String?
  public var people: [PersonView]
  public var state: PageState
  public var earlier: Earlier
  /// An empty page says that what was sent before this device joined is not shown.
  public var joinedLater: Bool
  public var rows: [RowView]
  public var newFromKey: String?
  public init(
    id: String, isDm: Bool, title: String, serverId: String?, serverName: String?, people: [PersonView], state: PageState = .ready, earlier: Earlier = .noMore,
    joinedLater: Bool = false, rows: [RowView], newFromKey: String? = nil
  ) {
    (self.id, self.isDm, self.title, self.serverId, self.serverName, self.people) = (id, isDm, title, serverId, serverName, people)
    (self.state, self.earlier, self.joinedLater, self.rows, self.newFromKey) = (state, earlier, joinedLater, rows, newFromKey)
  }
}
