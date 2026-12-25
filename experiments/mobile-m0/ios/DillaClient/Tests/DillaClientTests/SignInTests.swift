import Foundation
import Synchronization
import Testing
import m0_core_ffi

#if canImport(FoundationNetworking)
  import FoundationNetworking
#endif

@testable import DillaClient
@testable import m0_client

/// Against the test host. One after another: they share one account, and a code signs in once.
@Suite(.serialized) struct SignInTests {
  @Test func aNewDeviceSignsInWithPasswordCodeAndRecoveryKey() async throws {
    let phone = try Phone()
    try await phone.signIn()

    let me = try await phone.core { try $0.identity() }
    #expect(me.phase == 2 && me.listPublished)
    // The instance's list names this device, and the session is enrolled: a pending one is refused this route.
    let device = try #require(me.deviceId)
    #expect(try await phone.listed().contains(device))
    #expect(try await phone.http.call("GET", "/v1/accounts/me", token: phone.token()).status == 200)
    let sealed = try await Cbor(decoding: phone.core { try $0.sealedObjects() }).array(3)
    #expect(try sealed[2].uint() == 1)

    // All of it is in the store: the program started again is still this device.
    await phone.client.disconnect()
    let again = try CoreActor(path: phone.store, keys: phone.keys, server: phone.server.absoluteString)
    #expect(try await again.run { try $0.identity() } == me)
    await again.shut()
    // And only the key opens it.
    #expect(throws: DillaError(code: "E_STORE_KEY_LOST")) {
      try CoreActor(path: phone.store, keys: MemoryKeys(), server: phone.server.absoluteString)
    }
  }

  @Test func aWrongCodeIsACodeAndNothingElse() async throws {
    let phone = try Phone()
    let error = await #expect(throws: DillaError.self) { try await phone.signIn(code: phone.wrongCode()) }
    #expect(error?.code == "E_CODE_FAILED")
    var dumped = ""
    dump(error, to: &dumped)
    #expect("\(try #require(error))" == "E_CODE_FAILED")
    let username = try World.secret("username")
    #expect(!dumped.contains(username))
    // Nothing is half signed in: no store, no key, no device.
    #expect(phone.keys.isEmpty)
    #expect(!FileManager.default.fileExists(atPath: phone.store))
  }

  @Test func aWrongPasswordNeverReachesTheCode() async throws {
    let phone = try Phone()
    await #expect(throws: DillaError(code: "E_LOGIN_FAILED")) { try await phone.signIn(password: "not the password", code: "000000") }
    #expect(phone.wire.seen.withLock { $0 }.allSatisfy { !$0.contains("totp") })
    #expect(phone.keys.isEmpty)
  }

  @Test(arguments: ["", "ABCD", String(repeating: "U", count: 52), String(repeating: "7", count: 52)])
  func aMistypedRecoveryKeyCostsNothing(typed: String) async throws {
    let phone = try Phone()
    await #expect(throws: DillaError(code: "E_RECOVERY_KEY")) { try await phone.signIn(code: "000000", recoveryKey: typed) }
    #expect(phone.wire.seen.withLock { $0 }.isEmpty)
  }

  @Test func aRecoveryKeyOfAnotherAccountLeavesNothingBehind() async throws {
    let phone = try Phone()
    let other = String(repeating: "A", count: 51) + "0"
    await #expect(throws: DillaError(code: "E_RECOVERY_KEY")) { try await phone.signIn(recoveryKey: other) }
    #expect(phone.keys.isEmpty)
    #expect(!FileManager.default.fileExists(atPath: phone.store))
  }

  /// The server took the device list and its answer was lost: the device is listed, and goes on from its store.
  @Test func anAnswerLostAfterTheEnrolmentIsMadeUpFor() async throws {
    let phone = try Phone()
    phone.wire.faults.withLock { $0 = [(putList, .answerLost)] }
    await #expect(throws: DillaError(code: "E_NETWORK")) { try await phone.signIn() }
    #expect(try await phone.core { try $0.identity() }.phase == 2)
    #expect(try await !phone.core { try $0.identity() }.listPublished)

    // Nobody's password finishes it: that would look as if it had been checked.
    let sent = phone.wire.count
    await #expect(throws: DillaError(code: "E_SIGNIN_UNFINISHED")) { try await phone.signIn(code: "000000") }
    await #expect(throws: DillaError(code: "E_OTHER_ACCOUNT")) { try await phone.signIn(user: "somebody", code: "000000") }
    #expect(phone.wire.count == sent)

    // The app was ended meanwhile, and starts again on its store.
    await phone.client.disconnect()
    let again = phone.restarted()
    try await again.resumeSignIn()
    let me = try await again.opened().run { try $0.identity() }
    #expect(me.listPublished)
    await again.disconnect()
    #expect(try await phone.listed().filter { $0 == me.deviceId }.count == 1)
  }

  /// The store is somebody's. What is typed is never taken for theirs, right or wrong, and the server is not asked.
  @Test func anEnrolledPhoneTakesNoCredentials() async throws {
    let phone = try Phone()
    let username = try World.secret("username")
    try await phone.signIn(user: username.uppercased())  // The server takes it so, and the store holds its own form.
    #expect(try await phone.core { try $0.identity() }.username == username)
    let token = try await phone.token()
    await phone.client.disconnect()
    let again = phone.restarted()
    let sent = phone.wire.count
    func signIn(_ user: String, _ password: String) async throws {
      try await again.signIn(user: user, password: password, code: "000000", recoveryKey: World.secret("recovery_key"))
    }

    let password = try World.secret("password")
    await #expect(throws: DillaError(code: "E_OTHER_ACCOUNT")) { try await signIn("somebody", password) }
    for user in [username, username.uppercased(), fullwidth(username)] {
      await #expect(throws: DillaError(code: "E_ALREADY_SIGNED_IN")) { try await signIn(user, "not the password") }
      await #expect(throws: DillaError(code: "E_ALREADY_SIGNED_IN")) { try await signIn(user, password) }
    }
    await #expect(throws: DillaError(code: "E_ALREADY_SIGNED_IN")) { try await again.resumeSignIn() }

    #expect(phone.wire.count == sent)
    #expect(try await again.opened().run { try $0.session()?.token.reveal() } == token)
    try await again.renewSession()

    // Whatever led there, an identity whose list is up is not this path's to erase.
    try? await again.eraseUnpublished()
    #expect(try await again.opened().run { try $0.identity() }.username == username)
    await again.disconnect()
  }

  /// The words that make the phone start over are its own. An instance that says them erases nothing.
  @Test(arguments: [putList, "PUT /v1/backups/"])
  func noAnswerOfTheInstanceErasesTheStore(cutShortAt: String) async throws {
    let phone = try Phone()
    phone.wire.faults.withLock { $0 = [(cutShortAt, .answerLost)] }
    await #expect(throws: DillaError(code: "E_NETWORK")) { try await phone.signIn() }
    let before = try await phone.core { try $0.identity() }
    for code in ["E_LIST_RACE", "E_SIGNIN_EVICTED"] {
      for status in [400, 401, 403, 409, 500] {
        phone.wire.hostile.withLock { $0 = (status, code) }
        let error = await #expect(throws: DillaError.self) { try await phone.client.resumeSignIn() }
        #expect(error?.code != code)
        #expect(try await phone.core { try $0.identity() }.deviceId == before.deviceId)
      }
    }
    phone.wire.hostile.withLock { $0 = nil }
    guard cutShortAt == putList else { return try await phone.client.resumeSignIn() }

    // What the phone finds out itself does: its own key is refused twice, and no list ever named it. Were the store kept,
    // the phone could never sign in again.
    phone.wire.faults.withLock { $0 = [(putList, .refused(401)), ("/sessions", .refused(401)), ("/sessions", .refused(401))] }
    await #expect(throws: DillaError(code: "E_SIGNIN_EVICTED")) { try await phone.client.resumeSignIn() }
    #expect(phone.keys.isEmpty)
    #expect(!FileManager.default.fileExists(atPath: phone.store))
  }

  @Test func aPhoneWithoutAStoreHasNothingToResume() async throws {
    let phone = try Phone()
    await #expect(throws: DillaError(code: "E_NOT_SIGNED_IN")) { try await phone.client.resumeSignIn() }
    #expect(phone.keys.isEmpty)
    #expect(!FileManager.default.fileExists(atPath: phone.store))
  }

  /// A password goes nowhere it can be read on the way.
  @Test func aServerWithoutTlsIsNeverAsked() async throws {
    let wire = Wire()
    wire.hostile.withLock { $0 = (500, "E_INTERNAL") }
    let data = FileManager.default.temporaryDirectory.appendingPathComponent("m0-\(UUID().uuidString)")
    for loopback in [false, true] {
      let client = DillaClient(
        server: try #require(URL(string: "http://example.invalid")), data: data, keys: MemoryKeys(), allowLoopback: loopback,
        exchange: wire.exchange) { _ in throw DillaError(code: "E_NO_GATEWAY_HERE") }
      let key = try World.secret("recovery_key")
      await #expect(throws: DillaError(code: "E_INSECURE")) {
        try await client.signIn(user: "somebody", password: "a password", code: "000000", recoveryKey: key)
      }
    }
    #expect(wire.count == 0)
  }

  /// Another of the account's sessions may cut this one before the list is up. The key asks for a new one, once.
  @Test func aSessionCutBeforeTheListIsUpIsAskedForAgain() async throws {
    let phone = try Phone()
    phone.wire.faults.withLock { $0 = [(putList, .refused(401))] }
    try await phone.signIn()
    let me = try await phone.core { try $0.identity() }
    let device = try #require(me.deviceId)
    #expect(try await phone.listed().contains(device))
  }

  /// Another device changed the list meanwhile, or this one was put out: its list is signed on an old one and can never be
  /// published, so the phone is new again.
  @Test(arguments: [([409], "E_LIST_RACE"), ([401, 401], "E_SIGNIN_EVICTED")])
  func aPhoneThatLostTheRaceStartsOver(statuses: [Int], code: String) async throws {
    let phone = try Phone()
    phone.wire.faults.withLock { $0 = statuses.map { (putList, .refused($0)) } }
    await #expect(throws: DillaError(code: code)) { try await phone.signIn() }
    #expect(phone.keys.isEmpty)
    #expect(!FileManager.default.fileExists(atPath: phone.store))
  }

  @Test func aRenewedSessionIsSignedByTheDeviceKey() async throws {
    let phone = try Phone()
    try await phone.signIn()
    let first = try await phone.token()
    // Without its token the device has nothing but its key to show.
    try await phone.core { try $0.sessionClear() }
    phone.wire.seen.withLock { $0 = [] }
    try await phone.client.renewSession()
    let second = try await phone.token()
    #expect(second != first)
    #expect(try await phone.http.call("GET", "/v1/accounts/me", token: second).status == 200)
    #expect(phone.wire.seen.withLock { $0 }.allSatisfy { !$0.contains("/v1/auth/") })

    // The same request with one bit of the signature turned is refused: it is the key that counts.
    let device = try #require(try await phone.core { try $0.identity() }.deviceId).hex
    let nonce = try await phone.http.call("POST", "/v1/devices/\(device)/sessions/challenge", Cbor.array([]).encoded)
    let challenge = try Cbor(decoding: nonce.body).array(2)[0].bytes(32)
    var body = try await Cbor(decoding: phone.core { try $0.sessionSign(nonce: challenge, purpose: 1) }).array(5)
    var signature = try body[2].bytes(64)
    signature[signature.startIndex] ^= 1
    body[2] = .bytes(signature)
    let forged = Cbor.array(body).encoded
    await #expect(throws: DillaError(code: "E_UNAUTHENTICATED")) {
      try await phone.http.call("POST", "/v1/devices/\(device)/sessions", forged)
    }
  }
}

/// As a Japanese keyboard may type it. The server folds the width.
private func fullwidth(_ text: String) -> String {
  String(String.UnicodeScalarView(text.unicodeScalars.map { Unicode.Scalar($0.value + 0xfee0) ?? $0 }))
}

private let putList = "PUT /v1/users/"

/// A phone with an empty store, in a folder of its own inside the container.
private struct Phone {
  let server: URL
  let keys = MemoryKeys()
  let wire = Wire()
  let client: DillaClient
  let store: String
  /// The test's own requests, which are not among those the client sent.
  let http: Http

  init() throws {
    server = try #require(URL(string: World.secret("server")))
    let data = FileManager.default.temporaryDirectory.appendingPathComponent("m0-\(UUID().uuidString)")
    store = data.appendingPathComponent("store.db").path
    http = Http(server: server, allowLoopback: true)
    client = DillaClient(server: server, data: data, keys: keys, allowLoopback: true, exchange: wire.exchange) { _ in
      throw DillaError(code: "E_NO_GATEWAY_HERE")
    }
  }

  /// The app started again on the same store.
  func restarted() -> DillaClient {
    let data = URL(fileURLWithPath: store).deletingLastPathComponent()
    return DillaClient(server: server, data: data, keys: keys, allowLoopback: true, exchange: wire.exchange) { _ in
      throw DillaError(code: "E_NO_GATEWAY_HERE")
    }
  }

  /// A nil code is the account's next one.
  func signIn(user: String? = nil, password: String? = nil, code: String? = nil, recoveryKey: String? = nil) async throws {
    let next = if let code { code } else { try await Codes.shared.next() }
    try await client.signIn(
      user: user ?? World.secret("username"), password: password ?? World.secret("password"), code: next,
      recoveryKey: recoveryKey ?? World.secret("recovery_key"))
  }

  func core<T: Sendable>(_ body: @escaping @Sendable (M0Core) throws -> T) async throws -> T {
    try await client.opened().run(body)
  }

  func token() async throws -> String {
    try #require(try await core { try $0.session()?.token.reveal() })
  }

  /// The devices the instance's newest list of the account names.
  func listed() async throws -> [Data] {
    let user = try #require(try await core { try $0.identity() }.userId).hex
    let head = try await http.call("GET", "/v1/users/\(user)/device-list", token: token())
    let list = try Cbor(decoding: Cbor(decoding: head.body).array(4)[1].bytes()).array(6)
    return try list[4].array(0).map { try $0.array(5)[0].bytes(16) }
  }

  /// Six digits that are no code of any counter the server would take now.
  func wrongCode() throws -> String {
    let key = try Totp.key(base32: World.secret("totp_secret"))
    let now = Totp.counter(at: Date())
    let right = (now - 3...now + 3).map { Totp.code(key: key, counter: $0) }
    return try #require((0...9).map { String(repeating: "\($0)", count: 6) }.first { !right.contains($0) })
  }
}

/// What the client sent, as "METHOD /path", and what is to go wrong with it.
private final class Wire: Sendable {
  enum Fault {
    /// The server does it, and its answer never comes.
    case answerLost
    /// The server never hears of it, and this status comes back.
    case refused(Int)
  }

  let seen = Mutex<[String]>([])
  /// Each is for the next request that starts or ends with its text, and once.
  let faults = Mutex<[(request: String, fault: Fault)]>([])

  /// While set, no request reaches the server, and each is answered with this.
  let hostile = Mutex<(status: Int, code: String)?>(nil)
  var count: Int { seen.withLock { $0.count } }

  func exchange(_ request: URLRequest, _ limits: Http.Limits) async throws -> (Data, Int) {
    let line = "\(request.httpMethod ?? "") \(request.url?.path ?? "")"
    seen.withLock { $0.append(line) }
    if let (status, code) = hostile.withLock({ $0 }) {
      return (Cbor.array([.text(code), .text("detail"), .null]).encoded, status)
    }
    let fault = faults.withLock { all in all.firstIndex { line.hasPrefix($0.request) || line.hasSuffix($0.request) }.map { all.remove(at: $0).fault } }
    if case .refused(let status) = fault { return (Cbor.array([.text("E_TEST"), .text("detail"), .null]).encoded, status) }
    let answer = try await Http.live(request, limits)
    if case .answerLost = fault { throw DillaError(code: "E_NETWORK") }
    return answer
  }
}

/// The codes of the one account: each counter once, in the whole run.
private actor Codes {
  static let shared = Codes()
  private var last: UInt64?

  func next() async throws -> String {
    let spent = try last ?? (World.all()["totp_last"] as? NSNumber)?.uint64Value ?? 0
    while true {
      if let counter = Totp.next(after: max(spent, last ?? 0)) {
        last = counter
        return try Totp.code(key: Totp.key(base32: World.secret("totp_secret")), counter: counter)
      }
      try await Task.sleep(for: .seconds(1))
    }
  }
}

final class MemoryKeys: KeyStore {
  private let all = Mutex<[String: Data]>([:])
  var isEmpty: Bool { all.withLock { $0.isEmpty } }
  func load(_ name: String) throws -> Data? { all.withLock { $0[name] } }
  func save(_ name: String, _ value: Data) throws { all.withLock { $0[name] = value } }
  func remove(_ name: String) throws { _ = all.withLock { $0.removeValue(forKey: name) } }
}
