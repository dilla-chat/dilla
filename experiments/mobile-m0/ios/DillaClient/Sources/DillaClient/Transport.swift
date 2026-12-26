// area: the gateway and HTTP
import Foundation

/// Why something failed: a code, and never a text of the server's, a name, an id or an address.
///
/// A code means what it means only together with who said it. An instance can send any word, also one of the core's or the
/// client's own, and is then not equal to theirs: nothing decided on a local error can be brought about from outside.
public struct DillaError: Error, Equatable, CustomStringConvertible {
  public enum Origin: Sendable { case client, core, instance }

  public let origin: Origin
  public let code: String
  /// The HTTP status, when the server refused.
  public var status: Int?
  /// How long the server asks to wait.
  public var retryAfterMs: UInt64?
  /// Which of the server's rules a commit broke, in a word of its own.
  var rule: String?

  init(_ origin: Origin, _ code: String, status: Int? = nil, retryAfterMs: UInt64? = nil) {
    self.origin = origin
    self.code = code
    self.status = status
    self.retryAfterMs = retryAfterMs
  }

  /// An error of the client's side, as from the app's own `GatewaySocket` or `KeyStore`.
  public init(code: String) { self.init(.client, code) }

  /// The phone can never finish or go on: `startOver` and a new sign-in are what is left, and a screen should offer them. Never
  /// true for the server's own word, nor for a lost key (`E_STORE_KEY_LOST`), since a Keychain may be locked for a moment.
  public var onlyStartingOverHelps: Bool {
    [Own.listRace, .signInEvicted, .revoked].contains { self == DillaError($0) }
  }

  public var description: String { code }
  /// The rest only says what to do about it.
  public static func == (a: Self, b: Self) -> Bool { a.origin == b.origin && a.code == b.code }

  /// The codes this client says itself.
  enum Own: String {
    case address = "E_ADDRESS"
    case alreadySignedIn = "E_ALREADY_SIGNED_IN"
    case codeFailed = "E_CODE_FAILED"
    /// A notification's time is over.
    case deadline = "E_DEADLINE"
    case decode = "E_DECODE"
    case deviceCap = "E_DEVICE_CAP"
    case insecure = "E_INSECURE"
    case listRace = "E_LIST_RACE"
    case listStale = "E_DEVICE_LIST_STALE"
    case loginFailed = "E_LOGIN_FAILED"
    case network = "E_NETWORK"
    case noBackup = "E_NO_BACKUP"
    case notSignedIn = "E_NOT_SIGNED_IN"
    case notConnected = "E_NOT_CONNECTED"
    case otherAccount = "E_OTHER_ACCOUNT"
    /// The server lets this phone into a channel's group and out again.
    case outOfGroup = "E_OUT_OF_GROUP"
    /// A change was asked for, and the connection ended before the answer.
    case outcomeUnknown = "E_OUTCOME_UNKNOWN"
    case passkeyRequired = "E_PASSKEY_REQUIRED"
    /// The phone left before the server had the message. The store keeps it, and it goes out with the next connection.
    case queued = "E_QUEUED"
    /// No recovery key at all. The core's own `E_RECOVERY_KEY` is about a well-formed one that does not open this account.
    case recoveryKeyForm = "E_RECOVERY_KEY_FORM"
    case redirect = "E_REDIRECT"
    /// A group is not to be shown: something may have been removed, and this phone does not know yet what.
    case removalsUnread = "E_REMOVALS_UNREAD"
    case revoked = "E_REVOKED"
    case sessionRefused = "E_SESSION_REFUSED"
    case sessionScope = "E_SESSION_SCOPE"
    case signInEvicted = "E_SIGNIN_EVICTED"
    case signInExpired = "E_SIGNIN_EXPIRED"
    case signInUnfinished = "E_SIGNIN_UNFINISHED"
    case signingIn = "E_SIGNING_IN"
    case storeErase = "E_STORE_ERASE"
    case storeErasing = "E_STORE_ERASING"
    case storeFolder = "E_STORE_FOLDER"
    case storeKeyLost = "E_STORE_KEY_LOST"
    case storeOpen = "E_STORE_OPEN"
    case core = "E_CORE"
    case timeout = "E_TIMEOUT"
    case tooLarge = "E_TOO_LARGE"
    case unknownChannel = "E_UNKNOWN_CHANNEL"
    case version = "E_VERSION"
  }

  init(_ own: Own, status: Int? = nil) { self.init(.client, own.rawValue, status: status) }

  static let decode = DillaError(.decode)
}

/// One WebSocket to the server's gateway: a binary message holds one frame. `shut` also ends a `receive` that waits. An
/// implementation follows no redirect (`LiveSocket` is one).
public protocol GatewaySocket: Sendable {
  func send(_ frame: Data) async throws
  func receive() async throws -> Data
  func shut() async
}

/// Where the store's key lives: the Keychain on a phone. Removing what is not there is no error.
public protocol KeyStore: Sendable {
  func load(_ name: String) throws -> Data?
  func save(_ name: String, _ value: Data) throws
  func remove(_ name: String) throws
}
