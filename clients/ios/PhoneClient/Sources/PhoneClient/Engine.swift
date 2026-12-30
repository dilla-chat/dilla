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
  func dms() throws -> DmsView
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
  public init(phase: Phase, failure: String? = nil, connection: Connection, userId: String?, username: String) {
    (self.phase, self.failure, self.connection, self.userId, self.username) = (phase, failure, connection, userId, username)
  }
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
  public init(authorIsMe: Bool, author: String, text: String, atMs: Int64, kind: LineKind = .text) {
    (self.authorIsMe, self.author, self.text, self.atMs, self.kind) = (authorIsMe, author, text, atMs, kind)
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

public enum GroupState: Equatable, Sendable { case ready, joining, notMember, unsupported, failed }
public enum MessageState: Equatable, Sendable { case sent, sending, failed, cannotRead, deleted }
public enum ReplyState: Equatable, Sendable { case there, deleted, missing }

public struct ReplyView: Equatable, Sendable {
  public var id: String
  public var state: ReplyState
  public var author: PersonView?
  public var excerpt: String
  /// It quotes somebody this person blocked: the excerpt is empty, and the quote reads "Blocked message" with no name.
  public var blocked: Bool
  public init(id: String, state: ReplyState, author: PersonView?, excerpt: String, blocked: Bool = false) {
    (self.id, self.state, self.author, self.excerpt, self.blocked) = (id, state, author, excerpt, blocked)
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
  public var text: String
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
  public init(
    key: String, id: String?, seq: UInt64? = nil, author: PersonView?, own: Bool, fromThisPhone: Bool = false, atMs: Int64, text: String, state: MessageState = .sent, failure: String? = nil,
    edited: Bool = false, startsGroup: Bool, reply: ReplyView? = nil, reactions: [ReactionView] = [], mentionsMe: Bool = false, hasFiles: Bool = false,
    origin: Origin = .live, removalUnchecked: Bool = false, blocked: Bool = false
  ) {
    (self.key, self.id, self.seq, self.author, self.own, self.fromThisPhone, self.atMs, self.text) = (key, id, seq, author, own, fromThisPhone, atMs, text)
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
  public var group: GroupState
  public var hasEarlier: Bool
  public var rows: [RowView]
  public var newFromKey: String?
  public init(id: String, isDm: Bool, title: String, serverId: String?, serverName: String?, people: [PersonView], group: GroupState = .ready, hasEarlier: Bool, rows: [RowView], newFromKey: String? = nil) {
    (self.id, self.isDm, self.title, self.serverId, self.serverName, self.people) = (id, isDm, title, serverId, serverName, people)
    (self.group, self.hasEarlier, self.rows, self.newFromKey) = (group, hasEarlier, rows, newFromKey)
  }
}
