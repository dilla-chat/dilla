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
///
/// `#expect` shows the values it compared when it fails. What is a secret, a name or an id is therefore compared before it.
@Suite(.serialized) struct SignInTests {
  @Test func aNewDeviceSignsInWithPasswordCodeAndRecoveryKey() async throws {
    let phone = try Phone()
    let beside = Mutex<DillaError?>(nil)
    phone.wire.during.withLock {
      $0 = ("PUT /v1/backups/", {
        do { try await phone.client.renewSession() } catch { beside.withLock { $0 = error as? DillaError } }
      })
    }
    try await phone.signIn()
    // A renewal beside it would work on the same half-made store.
    #expect(beside.withLock { $0 } == DillaError(code: "E_SIGNING_IN"))

    let me = try await phone.core { try $0.identity() }
    #expect(me.phase == 2 && me.listPublished)
    // The instance's list names this device, and the session is enrolled: a pending one is refused this route.
    let device = try #require(me.deviceId)
    let listed = try await phone.listed().contains(device)
    #expect(listed)
    try await phone.http.call("GET", "/v1/accounts/me", token: phone.token(), ok: [200])
    let sealed = try await Cbor(decoding: phone.core { try $0.sealedObjects() }).array(3)
    #expect(try sealed[2].uint() == 1)

    // All of it is in the store: the program started again is still this device.
    await phone.client.disconnect()
    let again = try CoreActor(path: phone.store, keys: phone.keys, role: .app)
    let same = try await again.run { try $0.identity() } == me
    #expect(same)
    await again.shut()
    // And only the key opens it.
    #expect(throws: DillaError(code: "E_STORE_KEY_LOST")) {
      try CoreActor(path: phone.store, keys: MemoryKeys(), role: .app)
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
    let named = dumped.contains(username)
    #expect(!named)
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
    // Not the code of a key that is well typed and another account's: a screen has different words for the two.
    await #expect(throws: DillaError(code: "E_RECOVERY_KEY_FORM")) { try await phone.signIn(code: "000000", recoveryKey: typed) }
    #expect(phone.wire.seen.withLock { $0 }.isEmpty)
  }

  @Test func aRecoveryKeyMayBeGroupedAsTheCoreAllows() {
    let key = String(repeating: "A", count: 51) + "0"
    for separator in [" ", "\t", "\r\n", "-", "\u{2013}", "\u{2014}"] { #expect(SignIn.looksLikeAKey(key.prefix(4) + separator + key.dropFirst(4))) }
    // The core keeps these, and would refuse the key after the code was spent.
    for other in ["\u{a0}", "\u{2003}", "\u{2012}", "_"] { #expect(!SignIn.looksLikeAKey(key.prefix(4) + other + key.dropFirst(4))) }
  }

  @Test func aRecoveryKeyOfAnotherAccountLeavesNothingBehind() async throws {
    let phone = try Phone()
    let other = String(repeating: "A", count: 51) + "0"
    await #expect(throws: DillaError(.core, "E_RECOVERY_KEY")) { try await phone.signIn(recoveryKey: other) }
    #expect(phone.keys.isEmpty)
    #expect(!FileManager.default.fileExists(atPath: phone.store))
  }

  /// Another device came after this one, on top of its list, before this one heard that its list was taken.
  @Test func aNewerListOfTheServersIsAdopted() async throws {
    let phone = try Phone()
    phone.wire.faults.withLock { $0 = [(putList, .answerLost)] }
    await #expect(throws: DillaError(code: "E_NETWORK")) { try await phone.signIn() }
    let another = try Phone()
    try await another.signIn()

    try await phone.client.resumeSignIn()
    let me = try await phone.core { try $0.identity() }
    #expect(me.listPublished)
    let own = try await Cbor(decoding: phone.core { try $0.ownDeviceList() }).array(3)
    let listed = try own[2].array(0).map { try $0.array(5)[0].bytes(16) }
    let both = try await [me.deviceId, another.core { try $0.identity() }.deviceId].allSatisfy { id in listed.contains { $0 == id } }
    #expect(both)
    // An older one is no reason to: this phone's list was never taken, or the server went back.
    let older = Cbor.array([.uint(1), .bytes(Data()), .bytes(Data()), .bytes(Data())]).encoded
    let raced = try Phone()
    raced.wire.faults.withLock { $0 = [(putList, .refused(409)), ("GET /v1/users/", .answered(200, older))] }
    // The first list the sign-in reads is the real one.
    raced.wire.skip.withLock { $0 = 1 }
    await #expect(throws: DillaError(code: "E_LIST_RACE")) { try await raced.signIn() }
  }

  /// An account that owes a second factor may not upload its sealed state yet. The phone is signed in all the same, and sends
  /// it later.
  @Test func anOwedFactorDoesNotStopTheSignIn() async throws {
    let phone = try Phone()
    let owed = Cbor.array([.text("E_FACTOR_REQUIRED"), .text(""), .null]).encoded
    phone.wire.faults.withLock { $0 = [("PUT /v1/backups/", .answered(403, owed))] }
    try await phone.signIn()
    let sealed = { try await Cbor(decoding: phone.core { try $0.sealedObjects() }).array(3)[2].uint() }
    #expect(try await sealed() == 0)
    try await phone.client.resumeSignIn()
    #expect(try await sealed() == 1)
    // Any other refusal there is still an error.
    let another = try Phone()
    another.wire.faults.withLock { $0 = [("PUT /v1/backups/", .refused(403))] }
    await #expect(throws: DillaError(.instance, "E_TEST")) { try await another.signIn() }
  }

  /// The server refuses a registration the same way when the assertion ran out and when it is not to be had at all. Only the
  /// time tells them apart.
  @Test(arguments: [(0, "E_LOGIN_FAILED"), (301, "E_SIGNIN_EXPIRED")])
  func aRefusedRegistrationSaysWhy(heldFor seconds: Int, code: String) async throws {
    let phone = try Phone()
    phone.wire.faults.withLock { $0 = [("/sessions", .refused(401))] }
    let signIn = SignIn(http: Http(server: phone.server, allowLoopback: true, exchange: phone.wire.exchange))
    let held = ContinuousClock.now - .seconds(seconds)
    let error = await #expect(throws: DillaError.self) {
      try await signIn.enrol(
        core: phone.client.opened(), assertion: .init(value: "an assertion", since: held), user: "somebody", recoveryKey: "")
    }
    #expect(error?.code == code)
    await phone.client.disconnect()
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
    let times = try await phone.listed().filter { $0 == me.deviceId }.count
    #expect(times == 1)
  }

  /// The store is somebody's. What is typed is never taken for theirs, right or wrong, and the server is not asked.
  @Test func anEnrolledPhoneTakesNoCredentials() async throws {
    let phone = try Phone()
    let username = try World.secret("username")
    try await phone.signIn(user: username.uppercased())  // The server takes it so, and the store holds its own form.
    let folded = try await phone.core { try $0.identity() }.username == username
    #expect(folded)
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
    let kept = try await again.opened().run { try $0.session()?.token.reveal() } == token
    #expect(kept)
    try await again.renewSession()

    // Only when asked to.
    try await again.startOver()
    #expect(phone.keys.isEmpty)
    #expect(!FileManager.default.fileExists(atPath: phone.store))
  }
}

/// What was cut short, refused or lost on the way, and the store. Another account, because one has room for few devices.
@Suite(.serialized) struct UnfinishedSignInTests {
  /// Whatever the instance answers, in whatever words, a stored identity stays: it may be on the instance's list already.
  @Test(arguments: [putList, "PUT /v1/backups/"])
  func noAnswerOfTheInstanceErasesTheStore(cutShortAt: String) async throws {
    let phone = try Phone(.unfinished)
    phone.wire.faults.withLock { $0 = [(cutShortAt, .answerLost)] }
    await #expect(throws: DillaError(code: "E_NETWORK")) { try await phone.signIn() }
    let before = try await phone.core { try $0.identity() }
    func unchanged() async throws -> Bool { try await phone.core { try $0.identity() } == before }

    for code in ["E_LIST_RACE", "E_SIGNIN_EVICTED", "E_PANICKED", "E_DEVICE_UNLISTED", "E_UMK_CHANGED"] {
      for status in [400, 401, 403, 409, 500] {
        phone.wire.hostile.withLock { $0 = (status, code) }
        let error = await #expect(throws: DillaError.self) { try await phone.client.resumeSignIn() }
        #expect(error?.origin == .instance && error?.onlyStartingOverHelps == false)
        #expect(error != DillaError(code: code) && error != DillaError(.core, code))
        #expect(try await unchanged())
      }
    }
    phone.wire.hostile.withLock { $0 = nil }

    if cutShortAt == putList {
      let refused = [putList, "/sessions", "/sessions"].map { ($0, Wire.Fault.refused(401)) }
      let older = Cbor.array([.uint(1), .bytes(Data()), .bytes(Data()), .bytes(Data())]).encoded
      let raced = [(putList, Wire.Fault.refused(409)), ("GET /v1/users/", .answered(200, older))]
      for (faults, code) in [(refused, "E_SIGNIN_EVICTED"), (raced, "E_LIST_RACE")] {
        phone.wire.faults.withLock { $0 = faults }
        let error = await #expect(throws: DillaError(code: code)) { try await phone.client.resumeSignIn() }
        #expect(error?.onlyStartingOverHelps == true)  // Asked again it says the same.
        #expect(try await unchanged())
        phone.wire.faults.withLock { $0 = faults }
        await #expect(throws: DillaError(code: code)) { try await phone.client.renewSession() }
        #expect(try await unchanged())
      }
    }
    // The instance is itself again, and nothing was lost.
    try await phone.client.resumeSignIn()
  }

  @Test func aPhoneWithoutAStoreHasNothingToResume() async throws {
    let phone = try Phone(.unfinished)
    await #expect(throws: DillaError(code: "E_NOT_SIGNED_IN")) { try await phone.client.resumeSignIn() }
    #expect(phone.keys.isEmpty)
    #expect(!FileManager.default.fileExists(atPath: phone.store))
  }

  /// The app was ended in the middle of an erase, before or after the key went.
  @Test(arguments: [true, false]) func anEraseCutShortIsFinishedAtTheNextOpen(keyGone: Bool) async throws {
    let phone = try Phone(.unfinished)
    try await phone.core { _ = try $0.enrolBegin(instanceId: Data(count: 16)) }
    #expect(try await phone.core { try $0.identity() }.phase == 3)
    await phone.client.disconnect()
    #expect(FileManager.default.createFile(atPath: phone.store + ".erasing", contents: nil))
    if keyGone { phone.keys.forget() }

    let again = phone.restarted()
    #expect(try await again.opened().run { try $0.identity() }.phase == 0)
    #expect(!FileManager.default.fileExists(atPath: phone.store + ".erasing"))
    // It was one erase, not one at every open.
    try await again.opened().run { _ = try $0.enrolBegin(instanceId: Data(count: 16)) }
    await again.disconnect()
    #expect(try await again.opened().run { try $0.identity() }.phase == 3)
    await again.disconnect()
  }

  /// A phone restored from a backup has the store and not its key. Nothing is erased for that unasked: a Keychain that is
  /// locked for a moment looks the same.
  @Test func aLostKeyHasAWayOut() async throws {
    let phone = try Phone(.unfinished)
    try await phone.core { _ = try $0.enrolBegin(instanceId: Data(count: 16)) }
    await phone.client.disconnect()
    phone.keys.forget()
    for _ in 0..<2 {
      await #expect(throws: DillaError(code: "E_STORE_KEY_LOST")) { try await phone.signIn(code: "000000") }
    }
    #expect(phone.wire.count == 0)
    try await phone.client.startOver()
    #expect(try await phone.core { try $0.identity() }.phase == 0)
    await phone.client.disconnect()
  }

  /// Two closings at once, and an opening after the first of them: what is open then stays open.
  @Test func theSecondOfTwoClosingsLeavesANewStoreAlone() async throws {
    let client = try Phone(.unfinished).client
    for _ in 0..<300 {
      let first = try await client.opened()
      // Both closings wait for this call to end.
      let entered = Mutex(0)
      let leave = DispatchSemaphore(value: 0)
      let busy = Task.detached { try await first.run { _ in leave.wait() } }
      let closings = (0..<2).map { _ in
        Task.detached {
          entered.withLock { $0 += 1 }
          await client.disconnect()
        }
      }
      try await eventually(within: .seconds(10), every: .zero) { entered.withLock { $0 } == 2 ? true : nil }
      for _ in 0..<50 { await client.nothing() }
      leave.signal()
      try await busy.value
      await closings[0].value
      let second = try await client.opened()
      await closings[1].value
      let kept = try await client.opened() === second
      #expect(kept)
      guard kept else { break }
    }
    await client.disconnect()
  }

  /// A password goes nowhere it can be read on the way.
  @Test func aServerWithoutTlsIsNeverAsked() async throws {
    let wire = Wire()
    wire.hostile.withLock { $0 = (500, "E_INTERNAL") }
    let data = try World.newFolder()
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
    let phone = try Phone(.unfinished)
    phone.wire.faults.withLock { $0 = [(putList, .refused(401))] }
    try await phone.signIn()
    let me = try await phone.core { try $0.identity() }
    let device = try #require(me.deviceId)
    let listed = try await phone.listed().contains(device)
    #expect(listed)
  }

  /// A token goes into a header. One that could end the header's line is no token, and the next answer may be a better one.
  @Test func aTokenThatIsNoneIsNotKept() async throws {
    let phone = try Phone(.unfinished)
    phone.wire.faults.withLock { $0 = [(putList, .answerLost)] }
    await #expect(throws: DillaError(code: "E_NETWORK")) { try await phone.signIn() }
    let me = try await phone.core { try $0.identity() }
    let (user, device) = try (#require(me.userId), #require(me.deviceId))
    let later = Cbor.uint(UInt64(Date().timeIntervalSince1970) + 3600)
    for token in ["a\r\nX-A: b", "a\nb", "a\u{0}", "a b", "a\u{7f}", "\u{e5}", "", String(repeating: "a", count: 5_000)] {
      let answer = Cbor.array([.text(token), .uint(0), .bytes(user), .bytes(device), later, later, .null]).encoded
      phone.wire.faults.withLock { $0 = [("/sessions", .answered(200, answer))] }
      await #expect(throws: DillaError(code: "E_DECODE")) { try await phone.client.resumeSignIn() }
      let kept = try await phone.core { try $0.session()?.token.reveal() } == token
      #expect(!kept)
    }
    try await phone.client.resumeSignIn()
    try await phone.http.call("GET", "/v1/accounts/me", token: phone.token(), ok: [200])
  }

  /// Another device changed the list meanwhile, or this one was put out: its list is signed on an old one and can never be
  /// published, so the phone is new again.
  @Test(arguments: [([409], "E_LIST_RACE"), ([401, 401], "E_SIGNIN_EVICTED")])
  func aPhoneThatLostTheRaceStartsOver(statuses: [Int], code: String) async throws {
    let phone = try Phone(.unfinished)
    phone.wire.faults.withLock { $0 = statuses.map { (putList, .refused($0)) } }
    await #expect(throws: DillaError(code: code)) { try await phone.signIn() }
    #expect(phone.keys.isEmpty)
    #expect(!FileManager.default.fileExists(atPath: phone.store))
  }

  @Test func aRenewedSessionIsSignedByTheDeviceKey() async throws {
    let phone = try Phone(.unfinished)
    try await phone.signIn()
    let first = try await phone.token()
    // Without its token the device has nothing but its key to show.
    try await phone.core { try $0.sessionClear() }
    phone.wire.seen.withLock { $0 = [] }
    try await phone.client.renewSession()
    let second = try await phone.token()
    let renewed = second != first
    #expect(renewed)
    try await phone.http.call("GET", "/v1/accounts/me", token: second, ok: [200])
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
    await #expect(throws: DillaError(.instance, "E_UNAUTHENTICATED")) {
      try await phone.http.call("POST", "/v1/devices/\(device)/sessions", forged)
    }
  }
}

/// As a Japanese keyboard may type it. The server folds the width.
private func fullwidth(_ text: String) -> String {
  String(String.UnicodeScalarView(text.unicodeScalars.map { Unicode.Scalar($0.value + 0xfee0) ?? $0 }))
}

private let putList = "PUT /v1/users/"

/// A phone with an empty store, in a folder of its own.
private struct Phone {
  let world: World
  let server: URL
  let keys = MemoryKeys()
  let wire = Wire()
  let client: DillaClient
  let store: String
  /// The test's own requests, which are not among those the client sent.
  let http: Http

  init(_ world: World = .first) throws {
    self.world = world
    server = try #require(URL(string: world.secret("server")))
    let data = try World.newFolder()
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
    let next = if let code { code } else { try await (world == .first ? Codes.first : .unfinished).next() }
    try await client.signIn(
      user: user ?? world.secret("username"), password: password ?? world.secret("password"), code: next,
      recoveryKey: recoveryKey ?? world.secret("recovery_key"))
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
    let key = try Totp.key(base32: world.secret("totp_secret"))
    let now = Totp.counter(at: Date())
    let right = (now - 3...now + 3).map { Totp.code(key: key, counter: $0) }
    return try #require((0...9).map { String(repeating: "\($0)", count: 6) }.first { !right.contains($0) })
  }
}

extension DillaClient {
  /// A turn on the client's queue: whoever asked before had theirs.
  fileprivate func nothing() {}
}

/// What the client sent, as "METHOD /path", and what is to go wrong with it.
private final class Wire: Sendable {
  enum Fault {
    /// The server does it, and its answer never comes.
    case answerLost
    /// The server never hears of it, and this status comes back.
    case refused(Int)
    /// The same, with an answer of its own.
    case answered(Int, Data)
  }

  let seen = Mutex<[String]>([])
  /// Each is for the next request that starts or ends with its text, and once.
  let faults = Mutex<[(request: String, fault: Fault)]>([])

  /// How many requests for a list come before the faults count.
  let skip = Mutex(0)

  /// Runs while the first request that starts with the text is on its way.
  let during = Mutex<(request: String, body: @Sendable () async -> Void)?>(nil)

  /// While set, no request reaches the server, and each is answered with this.
  let hostile = Mutex<(status: Int, code: String)?>(nil)
  var count: Int { seen.withLock { $0.count } }

  func exchange(_ request: URLRequest, _ limits: Http.Limits) async throws -> (Data, Int) {
    let line = "\(request.httpMethod ?? "") \(request.url?.path ?? "")"
    seen.withLock { $0.append(line) }
    if let (status, code) = hostile.withLock({ $0 }) {
      return (Cbor.array([.text(code), .text("detail"), .null]).encoded, status)
    }
    let early = line.hasPrefix("GET /v1/users/") && skip.withLock { left in
      defer { left = max(0, left - 1) }
      return left > 0
    }
    let fault = early ? nil : faults.withLock { all in all.firstIndex { line.hasPrefix($0.request) || line.hasSuffix($0.request) }.map { all.remove(at: $0).fault } }
    if let body = during.withLock({ next -> (@Sendable () async -> Void)? in
      guard let it = next, line.hasPrefix(it.request) else { return nil }
      next = nil
      return it.body
    }) { await body() }
    if case .answered(let status, let body) = fault { return (body, status) }
    if case .refused(let status) = fault { return (Cbor.array([.text("E_TEST"), .text("detail"), .null]).encoded, status) }
    let answer = try await Http.live(request, limits)
    if case .answerLost = fault { throw DillaError(code: "E_NETWORK") }
    return answer
  }
}

final class MemoryKeys: KeyStore {
  private let all = Mutex<[String: Data]>([:])
  var isEmpty: Bool { all.withLock { $0.isEmpty } }
  func forget() { all.withLock { $0 = [:] } }
  func load(_ name: String) throws -> Data? { all.withLock { $0[name] } }
  func save(_ name: String, _ value: Data) throws { all.withLock { $0[name] = value } }
  func remove(_ name: String) throws { _ = all.withLock { $0.removeValue(forKey: name) } }
}
