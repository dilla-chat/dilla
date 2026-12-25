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

  init(_ origin: Origin, _ code: String, status: Int? = nil, retryAfterMs: UInt64? = nil) {
    self.origin = origin
    self.code = code
    self.status = status
    self.retryAfterMs = retryAfterMs
  }

  /// An error of the client's side, as from the app's own `GatewaySocket` or `KeyStore`.
  public init(code: String) { self.init(.client, code) }

  public var description: String { code }
  /// The rest only says what to do about it.
  public static func == (a: Self, b: Self) -> Bool { a.origin == b.origin && a.code == b.code }

  /// The codes this client says itself.
  enum Own: String {
    case address = "E_ADDRESS"
    case alreadySignedIn = "E_ALREADY_SIGNED_IN"
    case codeFailed = "E_CODE_FAILED"
    case decode = "E_DECODE"
    case deviceCap = "E_DEVICE_CAP"
    case insecure = "E_INSECURE"
    case listRace = "E_LIST_RACE"
    case loginFailed = "E_LOGIN_FAILED"
    case network = "E_NETWORK"
    case noBackup = "E_NO_BACKUP"
    case notSignedIn = "E_NOT_SIGNED_IN"
    case otherAccount = "E_OTHER_ACCOUNT"
    case passkeyRequired = "E_PASSKEY_REQUIRED"
    case recoveryKey = "E_RECOVERY_KEY"
    case redirect = "E_REDIRECT"
    case revoked = "E_REVOKED"
    case sessionScope = "E_SESSION_SCOPE"
    case signInEvicted = "E_SIGNIN_EVICTED"
    case signInExpired = "E_SIGNIN_EXPIRED"
    case signInUnfinished = "E_SIGNIN_UNFINISHED"
    case signingIn = "E_SIGNING_IN"
    case storeErase = "E_STORE_ERASE"
    case storeFolder = "E_STORE_FOLDER"
    case storeKeyLost = "E_STORE_KEY_LOST"
    case storeOpen = "E_STORE_OPEN"
    case core = "E_CORE"
    case timeout = "E_TIMEOUT"
    case tooLarge = "E_TOO_LARGE"
  }

  init(_ own: Own, status: Int? = nil) { self.init(.client, own.rawValue, status: status) }

  static let decode = DillaError(.decode)
}

/// One WebSocket to the server's gateway: a binary message holds one frame.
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
