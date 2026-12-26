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

  /// Why this phone's own list could not be published. Only `publishOwn` says so. It is the instance's word all the same,
  /// so it ends an enrolment only in the sign-in that made it (`DillaClient.signIn`).
  enum Lost: Error {
    /// Another device changed the list first.
    case race
    /// The server knows this device no more.
    case evicted

    var error: DillaError { DillaError(self == .race ? .listRace : .signInEvicted) }
  }

  /// The name as the server keeps it (internal/auth/handle.go): full-width characters and capitals folded. A name with
  /// anything else but ASCII in it is no account's, and stays as it is.
  static func handle(_ typed: String) -> String {
    String(String.UnicodeScalarView(typed.unicodeScalars.map { character in
      var value = character.value
      if (0xff01...0xff5e).contains(value) { value -= 0xfee0 }
      if (0x41...0x5a).contains(value) { value += 0x20 }
      return Unicode.Scalar(value) ?? character
    }))
  }

  // MARK: 1

  /// What password and code gave, and when. The server keeps it for five minutes.
  struct Assertion {
    static let lasts = Duration.seconds(300)
    let value: String
    let since: ContinuousClock.Instant
  }

  /// Answers an assertion that owes nothing more: it is good for one registration, for five minutes.
  func prove(user: String, password: String, code: String) async throws -> Assertion {
    let since = ContinuousClock.now
    let login = try await credential(.loginFailed) {
      try await post("/v1/auth/password/login", .array([.text(user), .text(password)]))
    }.array(2)
    switch try login[1].uint() {
    case 0: return try Assertion(value: login[0].text(), since: since)
    case 1:
      let proved = try await credential(.codeFailed) {
        try await post("/v1/auth/totp/verify", .array([login[0], .text(code)]))
      }
      return try Assertion(value: proved.array(1)[0].text(), since: since)
    default: throw DillaError(.passkeyRequired)
    }
  }

  /// A refused password or code, under a code of its own: the server's is the same for both.
  private func credential(_ code: DillaError.Own, _ body: () async throws -> Cbor) async throws -> Cbor {
    do {
      return try await body()
    } catch let error as DillaError where (400..<500).contains(error.status ?? 0) && error.status != 429 {
      throw DillaError(code, status: error.status)
    }
  }

  /// Whether the key has the form of one. It is asked first: a mistyped key should cost no code and no device. Only the
  /// form is known here, and the core asks for it again.
  static func looksLikeAKey(_ typed: String) -> Bool {
    // The separators the core drops (`recovery_key_normalise`), and no others.
    let key = String(String.UnicodeScalarView(typed.uppercased().unicodeScalars.filter { !" \t\r\n-\u{2013}\u{2014}".unicodeScalars.contains($0) }))
    // Crockford's 32 characters, and the three people write for 1 and 0. Of the last one only the first bit counts.
    return key.count == 52 && key.allSatisfy { "0123456789ABCDEFGHJKMNPQRSTVWXYZILO".contains($0) } && "0OG".contains(key.last!)
  }

  // MARK: 2

  func enrol(core: CoreActor, assertion: Assertion, user: String, recoveryKey: String) async throws {
    let server = try await instance()
    let expired = ContinuousClock.now - assertion.since >= Assertion.lasts
    let device = try await Cbor(decoding: core.run { try $0.enrolBegin(instanceId: server.id) }).array(2)[0].bytes(16)
    let nonce = try await challenge(device)
    let body = try await core.run { try $0.enrolSessionSign(nonce: nonce, login: Data(assertion.value.utf8)) }
    let session: Session
    do {
      session = try await open(device, body)
    } catch let error as DillaError where error.status == 403 {
      throw DillaError(.deviceCap, status: 403)
    } catch let error as DillaError where error.status == 401 {
      throw DillaError(expired ? .signInExpired : .loginFailed, status: 401)
    }
    guard session.scope == .pending else { throw DillaError(.sessionScope) }
    try await core.run {
      try $0.sessionStore(token: session.token, expires: session.expires, idleExpires: session.idleExpires)
      try $0.enrolRegistered(userId: session.user)
    }

    guard let root = try await backup(0, session.token) else { throw DillaError(.noBackup) }
    let state = try await backup(1, session.token) ?? Data()
    guard let list = try await deviceList(session.user, session.token) else { throw DillaError(.noBackup) }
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

  /// Whether every step below was done once.
  static func finished(_ core: CoreActor) async throws -> Bool {
    let (listed, sealed) = try await core.run { (try $0.identity().listPublished, try $0.sealedObjects()) }
    return try listed && Cbor(decoding: sealed).array(3)[2].uint() != 0
  }

  /// Ends with a new enrolled session in the store. `purpose` is what it is asked for: 0 a session, 1 a renewal.
  func settle(core: CoreActor, purpose: UInt8 = 0) async throws {
    let me = try await core.run { try $0.identity() }
    guard me.phase == 2, let user = me.userId else { throw DillaError(.notSignedIn) }
    if !me.listPublished { try await publishOwn(core, user) }
    let token = try await establish(core, purpose, accept: [.enrolled])

    let server = try await instance()
    try await core.run { try $0.instanceSignerKeyPin(instanceId: server.id, observedKey: server.signer) }
    let sealed = try await Cbor(decoding: core.run { try $0.sealedObjects() }).array(3)
    if try sealed[2].uint() == 0 {
      do {
        try await http.call("PUT", "/v1/backups/1/0", Cbor.array([sealed[1]]).encoded, token: token)
        try await core.run { try $0.stateSealedUploaded() }
      } catch let error as DillaError where error == DillaError(.instance, "E_FACTOR_REQUIRED") {
        // The account owes a second factor first. As on the desktop that ends no sign-in: the state goes up at a later try.
      }
    }
  }

  /// Publishes the list that names this phone. The answer to an earlier try may have been lost, and another device may have
  /// put its own list on top since: a conflict is a race only when this phone's list is not among the server's.
  private func publishOwn(_ core: CoreActor, _ user: Data) async throws {
    let list = try await core.run { try $0.deviceListBody() }
    var token = try await core.run { try $0.session()?.token.reveal() }
    for last in [false, true] {
      let current: String
      do {
        current = if let token { token } else { try await establish(core, 0, accept: [.pending, .enrolled]) }
      } catch let error as DillaError where error == DillaError(.revoked) {
        throw Lost.evicted  // `establish` alone says so, after the device's key was refused twice.
      }
      do {
        try await publish(list, user, current)
        break
      } catch let error as DillaError where error.status == 401 {
        // The session is gone. The device may still stand: the server is asked once more, with its key.
        if last { throw Lost.evicted }
        token = nil
      } catch let error as DillaError where error.status == 409 {
        try await adoptOver(list, core, user, current)
        break
      }
    }
    try await core.run {
      try $0.deviceListPublished()
      // It reaches nothing more: the next session is an enrolled one.
      try $0.sessionClear()
    }
  }

  /// After a conflict: the server has this very list, or newer ones that stand on it.
  private func adoptOver(_ list: Data, _ core: CoreActor, _ user: Data, _ token: String) async throws {
    guard let served = try await deviceList(user, token) else { throw Lost.race }
    if served == list { return }
    let (theirs, own) = try (Cbor(decoding: served).array(4)[0].uint(), Cbor(decoding: list).array(4)[0].uint())
    guard theirs > own else { throw Lost.race }
    let trust = Trust(core: core, http: http)
    do {
      guard try await trust.adoptOwnList(user) else { throw Lost.evicted }
    } catch let error as DillaError where error.origin == .core || error == .decode {
      throw Lost.race  // Their list stands on another one than this phone's.
    }
  }

  /// A session for the device in the store, shown by its key alone, and stored. A refusal is tried once more, because the
  /// challenge may have run out on the way. Refused twice, the device is no longer one of the account's.
  @discardableResult
  func establish(_ core: CoreActor, _ purpose: UInt8, accept: Set<Session.Scope>) async throws -> String {
    guard let device = try await core.run({ try $0.identity().deviceId }) else { throw DillaError(.notSignedIn) }
    for _ in 0..<2 {
      let nonce = try await challenge(device)
      let body = try await core.run { try $0.sessionSign(nonce: nonce, purpose: purpose) }
      do {
        let session = try await open(device, body)
        guard accept.contains(session.scope) else { throw DillaError(.sessionScope) }
        try await core.run {
          try $0.sessionStore(token: session.token, expires: session.expires, idleExpires: session.idleExpires)
        }
        return session.token
      } catch let error as DillaError where error.status == 401 {}
    }
    try await core.run { try $0.sessionClear() }
    throw DillaError(.revoked, status: 401)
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
    let token = try parts[0].text()
    // It goes into a header, and one with a line's end in it would write more than one.
    guard !token.isEmpty, token.utf8.count <= 4096, token.utf8.allSatisfy({ (0x21...0x7e).contains($0) }) else { throw DillaError.decode }
    return try Session(
      token: token, scope: scope, user: parts[2].bytes(16), expires: parts[4].uint(), idleExpires: parts[5].uint())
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
