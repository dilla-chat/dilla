// area: the running client: the store and its key, the state the screens read
import Foundation
import m0_core_ffi

/// One account on one server, on this phone.
public actor DillaClient {
  private let server: URL
  private let path: String
  private let keys: KeyStore
  private let http: Http
  private let socket: @Sendable (URL) async throws -> GatewaySocket
  /// The store, while it is open.
  private var core: CoreActor?
  private var signingIn = false

  /// Opens nothing yet. `data` is this client's own folder.
  public init(server: URL, data: URL, keys: KeyStore, socket: @escaping @Sendable (URL) async throws -> GatewaySocket) {
    self.init(server: server, data: data, keys: keys, exchange: Http.live, socket: socket)
  }

  init(
    server: URL, data: URL, keys: KeyStore, exchange: @escaping Http.Exchange,
    socket: @escaping @Sendable (URL) async throws -> GatewaySocket
  ) {
    self.server = server
    self.path = data.appendingPathComponent("store.db").path
    self.keys = keys
    self.http = Http(server: server, exchange: exchange)
    self.socket = socket
  }

  /// Adds this phone to the account. A phone whose enrolment was cut short after its identity was stored finishes that one,
  /// and asks the server for no password again.
  public func signIn(user: String, password: String, code: String, recoveryKey: String) async throws {
    guard !signingIn else { throw DillaError(code: "E_SIGNING_IN") }
    signingIn = true
    defer { signingIn = false }
    let signIn = SignIn(http: http)
    if try await !enrolled() {
      guard SignIn.looksLikeAKey(recoveryKey) else { throw DillaError(code: "E_RECOVERY_KEY") }
      let assertion = try await signIn.prove(user: user, password: password, code: code)
      try await erase()  // An enrolment that never got its identity is of no use: its assertion is spent.
      let core = try opened()
      do {
        try await signIn.enrol(core: core, assertion: assertion, user: user, recoveryKey: recoveryKey)
      } catch {
        if try await !enrolled() { try await erase() }
        throw error
      }
    }
    do {
      try await signIn.settle(core: opened())
    } catch let error as DillaError where ["E_LIST_RACE", "E_SIGNIN_EVICTED"].contains(error.code) {
      // This phone's list can never be published. The store holds no message yet.
      try await erase()
      throw error
    }
  }

  /// A new session in place of the stored one, shown by the device's key.
  public func renewSession() async throws {
    try await SignIn(http: http).settle(core: opened(), purpose: 1)
  }

  /// Closes the store. The next call that needs it opens it again.
  public func disconnect() async {
    await core?.shut()
    core = nil
  }

  func opened() throws -> CoreActor {
    if let core { return core }
    let opened = try CoreActor(path: path, keys: keys, server: server.absoluteString)
    core = opened
    return opened
  }

  /// Whether the store holds an identity. A phone without a store gets none made for the question.
  private func enrolled() async throws -> Bool {
    guard core != nil || FileManager.default.fileExists(atPath: path) else { return false }
    return try await opened().run { try $0.identity().phase == 2 }
  }

  private func erase() async throws {
    await disconnect()
    try CoreActor.erase(path: path, keys: keys, server: server.absoluteString)
  }
}
