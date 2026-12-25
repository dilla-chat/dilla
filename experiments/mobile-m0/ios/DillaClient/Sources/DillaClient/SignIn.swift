// area: sign in with a password and a code, add the phone as a device
import Foundation
import m0_core_ffi

/// Adds this phone to an account (protocol/02 § Device sessions, protocol/09 § Auth ceremonies, protocol/03 § Recovery):
///
/// 1. `prove`: password and code become an assertion. Nothing is stored yet.
/// 2. `enrol`: the assertion registers a new device, whose pending session may read the account's sealed backup. The
///    recovery key opens it, and the core signs a device list that names this phone. From here on the store holds an
///    identity.
/// 3. `settle`: the list is published, an enrolled session replaces the pending one, the server's key is pinned, and the
///    sealed state goes up. Each step is skipped when it was done before, so a phone cut short goes on from its store.
struct SignIn: Sendable {
  let http: Http

  // MARK: 1

  /// Answers an assertion that owes nothing more: it is good for one registration, for five minutes.
  func prove(user: String, password: String, code: String) async throws -> String {
    let login = try await credential("E_LOGIN_FAILED") {
      try await post("/v1/auth/password/login", .array([.text(user), .text(password)]))
    }.array(2)
    switch try login[1].uint() {
    case 0: return try login[0].text()
    case 1:
      return try await credential("E_CODE_FAILED") {
        try await post("/v1/auth/totp/verify", .array([login[0], .text(code)]))
      }.array(1)[0].text()
    default: throw DillaError(code: "E_PASSKEY_REQUIRED")
    }
  }

  /// A refused password or code, under a code of its own: the server's is the same for both.
  private func credential(_ code: String, _ body: () async throws -> Cbor) async throws -> Cbor {
    do {
      return try await body()
    } catch let error as DillaError where (400..<500).contains(error.status ?? 0) && error.status != 429 {
      throw DillaError(code: code, status: error.status)
    }
  }

  /// Whether the key has the form of one. It is asked first: a mistyped key should cost no code and no device. Only the
  /// form is known here, and the core asks for it again.
  static func looksLikeAKey(_ typed: String) -> Bool {
    let key = typed.uppercased().filter { !$0.isWhitespace && !"-\u{2013}\u{2014}".contains($0) }
    // Crockford's 32 characters, and the three people write for 1 and 0. Of the last one only the first bit counts.
    return key.count == 52 && key.allSatisfy { "0123456789ABCDEFGHJKMNPQRSTVWXYZILO".contains($0) } && "0OG".contains(key.last!)
  }

  // MARK: 2

  func enrol(core: CoreActor, assertion: String, user: String, recoveryKey: String) async throws {
    let server = try await instance()
    let device = try await Cbor(decoding: core.run { try $0.enrolBegin(instanceId: server.id) }).array(2)[0].bytes(16)
    let nonce = try await challenge(device)
    let body = try await core.run { try $0.enrolSessionSign(nonce: nonce, login: Data(assertion.utf8)) }
    let session: Session
    do {
      session = try await open(device, body)
    } catch let error as DillaError where error.status == 403 {
      throw DillaError(code: "E_DEVICE_CAP", status: 403)
    } catch let error as DillaError where error.status == 401 {
      throw DillaError(code: "E_SIGNIN_EXPIRED", status: 401)
    }
    guard session.scope == .pending else { throw DillaError(code: "E_SESSION_SCOPE") }
    try await core.run {
      try $0.sessionStore(token: session.token, expires: session.expires, idleExpires: session.idleExpires)
      try $0.enrolRegistered(userId: session.user)
    }

    guard let root = try await backup(0, session.token) else { throw DillaError(code: "E_NO_BACKUP") }
    let state = try await backup(1, session.token) ?? Data()
    guard let list = try await deviceList(session.user, session.token) else { throw DillaError(code: "E_NO_BACKUP") }
    let now = UInt64(Date().timeIntervalSince1970)
    let signed = try await core.run {
      try $0.enrolComplete(
        recoveryKey: recoveryKey, rootSealed: root, stateSealed: state, listBody: list, username: user, now: now)
    }
    // A list another device signed and never published comes before this phone's own, which stands on it. If this fails, so
    // does the publication in `settle`, and that one decides.
    if case .bytes(let interrupted) = try Cbor(decoding: signed).array(3)[2] {
      _ = try? await publish(interrupted, session.user, session.token)
    }
  }

  /// One sealed object of the account, or nil when the server holds none.
  private func backup(_ kind: Int, _ token: String) async throws -> Data? {
    let answer = try await http.call("GET", "/v1/backups/\(kind)/0", token: token, ok: [200, 404])
    return answer.status == 404 ? nil : try Cbor(decoding: answer.body).array(2)[0].bytes()
  }

  /// The account's newest device list in the form of a publication, or nil. The core takes these four elements only; the
  /// server's answer goes on after them.
  private func deviceList(_ user: Data, _ token: String) async throws -> Data? {
    let answer = try await http.call("GET", "/v1/users/\(user.hex)/device-list", token: token, ok: [200, 404])
    return answer.status == 404 ? nil : try Cbor.array(Array(Cbor(decoding: answer.body).array(4).prefix(4))).encoded
  }

  private func publish(_ list: Data, _ user: Data, _ token: String) async throws {
    try await http.call("PUT", "/v1/users/\(user.hex)/device-list", list, token: token)
  }

  // MARK: 3

  /// Ends with a new enrolled session in the store. `purpose` is what it is asked for: 0 a session, 1 a renewal.
  func settle(core: CoreActor, purpose: UInt8 = 0) async throws {
    let me = try await core.run { try $0.identity() }
    guard me.phase == 2, let user = me.userId else { throw DillaError(code: "E_NOT_SIGNED_IN") }
    if !me.listPublished { try await publishOwn(core, user) }
    let token = try await establish(core, purpose, accept: [.enrolled])

    let server = try await instance()
    try await core.run { try $0.instanceSignerKeyPin(instanceId: server.id, observedKey: server.signer) }
    let sealed = try await Cbor(decoding: core.run { try $0.sealedObjects() }).array(3)
    if try sealed[2].uint() == 0 {
      try await http.call("PUT", "/v1/backups/1/0", Cbor.array([sealed[1]]).encoded, token: token)
      try await core.run { try $0.stateSealedUploaded() }
    }
  }

  /// Publishes the list that names this phone. The answer to an earlier try may have been lost, so a conflict is a race
  /// with another device only when the server's list is not this very one.
  private func publishOwn(_ core: CoreActor, _ user: Data) async throws {
    let list = try await core.run { try $0.deviceListBody() }
    var token = try await core.run { try $0.session()?.token.reveal() }
    for last in [false, true] {
      let current: String
      if let token { current = token } else { current = try await establish(core, 0, accept: [.pending, .enrolled]) }
      do {
        try await publish(list, user, current)
        break
      } catch let error as DillaError where error.status == 401 {
        // The session is gone. The device may still stand: the server is asked once more, with its key.
        if last { throw DillaError(code: "E_SIGNIN_EVICTED", status: 401) }
        token = nil
      } catch let error as DillaError where error.status == 409 {
        guard try await deviceList(user, current) == list else { throw DillaError(code: "E_LIST_RACE", status: 409) }
        break
      }
    }
    try await core.run {
      try $0.deviceListPublished()
      // It reaches nothing more: the next session is an enrolled one.
      try $0.sessionClear()
    }
  }

  /// A session for the device in the store, shown by its key alone, and stored. A refusal is tried once more, because the
  /// challenge may have run out on the way. Refused twice, the device is no longer one of the account's.
  @discardableResult
  func establish(_ core: CoreActor, _ purpose: UInt8, accept: Set<Session.Scope>) async throws -> String {
    guard let device = try await core.run({ try $0.identity().deviceId }) else { throw DillaError(code: "E_NOT_SIGNED_IN") }
    for last in [false, true] {
      let nonce = try await challenge(device)
      let body = try await core.run { try $0.sessionSign(nonce: nonce, purpose: purpose) }
      do {
        let session = try await open(device, body)
        guard accept.contains(session.scope) else { throw DillaError(code: "E_SESSION_SCOPE") }
        try await core.run {
          try $0.sessionStore(token: session.token, expires: session.expires, idleExpires: session.idleExpires)
        }
        return session.token
      } catch let error as DillaError where error.status == 401 && !last {
        continue
      } catch let error as DillaError where error.status == 401 {
        try await core.run { try $0.sessionClear() }
        throw DillaError(code: "E_REVOKED", status: 401)
      }
    }
    preconditionFailure("the second try returns or throws")
  }

  // MARK: the server's answers

  struct Session {
    enum Scope: UInt64 { case enrolled, pending, provisional }
    let token: String
    let scope: Scope
    let user: Data
    let expires: UInt64
    let idleExpires: UInt64
  }

  private func challenge(_ device: Data) async throws -> Data {
    try await post("/v1/devices/\(device.hex)/sessions/challenge", .array([])).array(2)[0].bytes(32)
  }

  /// `body` is the core's: the nonce, and the device key's signature over it.
  private func open(_ device: Data, _ body: Data) async throws -> Session {
    let answer = try await http.call("POST", "/v1/devices/\(device.hex)/sessions", body)
    let parts = try Cbor(decoding: answer.body).array(7)
    guard let scope = Session.Scope(rawValue: try parts[1].uint()), try parts[3].bytes(16) == device else { throw DillaError.decode }
    return try Session(
      token: parts[0].text(), scope: scope, user: parts[2].bytes(16), expires: parts[4].uint(), idleExpires: parts[5].uint())
  }

  /// The server's id, and the key it signs membership changes with.
  private func instance() async throws -> (id: Data, signer: Data) {
    let document = try await Cbor(decoding: http.call("GET", "/v1/instance").body).array(11)
    return try (document[3].bytes(16), document[10].bytes(32))
  }

  private func post(_ path: String, _ body: Cbor) async throws -> Cbor {
    try await Cbor(decoding: http.call("POST", path, body.encoded).body)
  }
}
