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
  /// The last store's closing. It holds the lock until then.
  private var closing: Task<Void, Never>?
  private var signingIn = false

  /// The server a person typed, in its one spelling. Ask this and not `URL(string:)`, which would mend what must be refused.
  public static func server(_ typed: String, allowLoopback: Bool = false) throws -> URL {
    try Address(typed, allowLoopback: allowLoopback).route("/")
  }

  /// Opens nothing yet. `data` is this client's own folder. A server without TLS is refused at the first request, with
  /// `E_INSECURE`; `allowLoopback` is for a test server on this very computer.
  public init(
    server: URL, data: URL, keys: KeyStore, allowLoopback: Bool = false,
    socket: @escaping @Sendable (URL) async throws -> GatewaySocket
  ) {
    self.init(server: server, data: data, keys: keys, allowLoopback: allowLoopback, exchange: Http.live, socket: socket)
  }

  init(
    server: URL, data: URL, keys: KeyStore, allowLoopback: Bool, exchange: @escaping Http.Exchange,
    socket: @escaping @Sendable (URL) async throws -> GatewaySocket
  ) {
    self.server = server
    self.path = data.appendingPathComponent("store.db").path
    self.keys = keys
    self.http = Http(server: server, allowLoopback: allowLoopback, exchange: exchange)
    self.socket = socket
  }

  /// Adds this phone to the account. A phone that has an account takes no credentials, so none is ever taken for checked:
  /// `E_OTHER_ACCOUNT` for another name, `E_SIGNIN_UNFINISHED` when `resumeSignIn` is what is left, else
  /// `E_ALREADY_SIGNED_IN`. The desktop's core refuses there too (`enrol_begin`: "an identity exists").
  public func signIn(user: String, password: String, code: String, recoveryKey: String) async throws {
    try await alone {
      let user = SignIn.handle(user)
      if let me = try await identity() {
        guard me.username == user else { throw DillaError(.otherAccount) }
        throw try await DillaError(SignIn.finished(opened()) ? .alreadySignedIn : .signInUnfinished)
      }
      guard SignIn.looksLikeAKey(recoveryKey) else { throw DillaError(.recoveryKey) }
      let signIn = SignIn(http: http)
      let assertion = try await signIn.prove(user: user, password: password, code: code)
      try await erase()  // An enrolment that never got its identity is of no use: its assertion is spent.
      do {
        try await signIn.enrol(core: opened(), assertion: assertion, user: user, recoveryKey: recoveryKey)
      } catch {
        if try await identity() == nil { try await erase() }
        throw error
      }
      do {
        try await signIn.settle(core: opened())
      } catch let lost as SignIn.Lost {
        // As the desktop does (signin.rs, `after_complete`), and only here: the enrolment is this call's own.
        try await erase()
        throw lost.error
      }
    }
  }

  /// Goes on with an enrolment that was cut short after its identity was stored. The device's key is what the server
  /// checks: nobody is asked for a password, and none is taken. A failure keeps the store, whatever the instance answered:
  /// it may have the list already. When it can never succeed, `startOver` is the person's choice.
  public func resumeSignIn() async throws {
    try await alone {
      guard try await identity() != nil else { throw DillaError(.notSignedIn) }
      guard try await !SignIn.finished(opened()) else { throw DillaError(.alreadySignedIn) }
      try await settle()
    }
  }

  /// Makes the phone new: its store and its key go. It asks no server, so the account still lists the device until another
  /// device removes it. The way out of `E_STORE_KEY_LOST`, `E_SIGNIN_EVICTED`, `E_LIST_RACE` and `E_REVOKED`.
  public func startOver() async throws {
    try await alone { try await erase() }
  }

  /// One at a time of what makes, changes or erases the enrolment.
  private func alone(_ body: () async throws -> Void) async throws {
    guard !signingIn else { throw DillaError(.signingIn) }
    signingIn = true
    defer { signingIn = false }
    try await body()
  }

  private func settle(purpose: UInt8 = 0) async throws {
    do {
      try await SignIn(http: http).settle(core: opened(), purpose: purpose)
    } catch let lost as SignIn.Lost {
      throw lost.error
    }
  }

  /// A new session in place of the stored one, shown by the device's key.
  public func renewSession() async throws {
    try await alone { try await settle(purpose: 1) }
  }

  /// Closes the store. The next call that needs it opens it again.
  public func disconnect() async {
    if let open = core {
      core = nil
      closing = Task { await open.shut() }
    }
    await closing?.value
  }

  func opened() async throws -> CoreActor {
    while core == nil, let closing {
      await closing.value
      if self.closing == closing { self.closing = nil }
    }
    if let core { return core }
    let opened = try CoreActor(path: path, keys: keys, server: server.absoluteString)
    core = opened
    return opened
  }

  /// Who the store belongs to. A phone without a store gets none made for the question.
  private func identity() async throws -> IdentityState? {
    guard core != nil || FileManager.default.fileExists(atPath: path) else { return nil }
    let me = try await opened().run { try $0.identity() }
    return me.phase == 2 ? me : nil
  }

  private func erase() async throws {
    await disconnect()
    try CoreActor.erase(path: path, keys: keys, server: server.absoluteString)
  }
}
