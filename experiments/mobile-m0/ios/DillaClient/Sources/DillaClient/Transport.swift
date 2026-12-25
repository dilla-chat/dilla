// area: the gateway and HTTP
import Foundation

/// Why something failed: a code, and never a text of the server's, a name, an id or an address.
public struct DillaError: Error, Equatable, CustomStringConvertible {
  public let code: String
  /// The HTTP status, when the server refused.
  public var status: Int?
  /// How long the server asks to wait.
  public var retryAfterMs: UInt64?

  public init(code: String, status: Int? = nil, retryAfterMs: UInt64? = nil) {
    self.code = code
    self.status = status
    self.retryAfterMs = retryAfterMs
  }

  public var description: String { code }
  /// The code is the failure; the rest only says what to do about it.
  public static func == (a: Self, b: Self) -> Bool { a.code == b.code }

  /// The codes this client says itself, and acts on. `Http.refusal` never lets one of them in from the server.
  enum Own: String, CaseIterable {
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

  init(_ own: Own, status: Int? = nil) { self.init(code: own.rawValue, status: status) }

  static let decode = DillaError(.decode)

  /// Whether only this side may say `code`: the client itself, the core, or the form for an answer without a code.
  static func isOurs(_ code: String) -> Bool {
    Own(rawValue: code) != nil || ["E_CORE_", "E_STORE_", "E_HTTP_"].contains { code.hasPrefix($0) }
  }
}

/// One WebSocket to the server's gateway: a binary message holds one frame.
public protocol GatewaySocket: Sendable {
  func send(_ frame: Data) async throws
  func receive() async throws -> Data
  func shut() async
}

/// Where the store's key lives: the Keychain on a phone.
public protocol KeyStore: Sendable {
  func load(_ name: String) throws -> Data?
  func save(_ name: String, _ value: Data) throws
  func remove(_ name: String) throws
}
