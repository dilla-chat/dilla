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

  static let decode = DillaError(code: "E_DECODE")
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
