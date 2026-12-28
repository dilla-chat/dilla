// area: the running client: the store and its key, the state the screens read
import Foundation
import Synchronization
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
  private var erasing = false
  private let role: CoreActor.Role
  private let rows: Int
  /// Works on the store that is open. Both go together.
  private(set) var engine: SyncEngine?
  /// What must not be shown yet, across connections and closings of the store.
  private let unread = Unread()
  private var link: Link?
  /// A socket on which nobody was greeted yet.
  private var dialing: GatewaySocket?
  /// For the report of a wake: the time a refused session and its renewal took, and the requests over HTTP.
  private var sessionTime = Duration.zero
  private let overHttp: Counter

  private final class Counter: Sendable {
    private let count = Mutex(0)
    func add() { count.withLock { $0 += 1 } }
    func get() -> Int { count.withLock { $0 } }
  }

  /// `first` ends with the first connection that caught up, `stay` when there will be none any more.
  private struct Link {
    let first: Task<Gateway, any Error>
    let stay: Task<Void, Never>
  }

  /// The server a person typed, in its one spelling. Ask this and not `URL(string:)`, which would mend what must be refused.
  public static func server(_ typed: String, allowLoopback: Bool = false) throws -> URL {
    try Address(typed, allowLoopback: allowLoopback).route("/")
  }

  /// Opens nothing yet. `data` is this client's own folder. A server without TLS is refused at the first request, with
  /// `E_INSECURE`; `allowLoopback` is for a test server on this very computer.
  public init(
    server: URL, data: URL, keys: KeyStore, role: CoreActor.Role = .app, allowLoopback: Bool = false,
    socket: @escaping @Sendable (URL) async throws -> GatewaySocket
  ) {
    self.init(server: server, data: data, keys: keys, role: role, allowLoopback: allowLoopback, rows: SyncEngine.mostRows, socket: socket)
  }

  init(
    server: URL, data: URL, keys: KeyStore, role: CoreActor.Role = .app, allowLoopback: Bool, exchange: @escaping Http.Exchange = Http.live,
    rows: Int = SyncEngine.mostRows, socket: @escaping @Sendable (URL) async throws -> GatewaySocket
  ) {
    self.server = server
    self.path = data.appendingPathComponent("store.db").path
    self.keys = keys
    self.role = role
    self.rows = rows
    let overHttp = Counter()
    self.overHttp = overHttp
    self.http = Http(server: server, allowLoopback: allowLoopback) {
      overHttp.add()
      return try await exchange($0, $1)
    }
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
      guard SignIn.looksLikeAKey(recoveryKey) else { throw DillaError(.recoveryKeyForm) }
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
      try await settle(opened())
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

  private func settle(_ core: CoreActor, purpose: UInt8 = 0) async throws {
    do {
      try await SignIn(http: http).settle(core: core, purpose: purpose)
    } catch let lost as SignIn.Lost {
      throw lost.error
    }
  }

  /// A new session in place of the stored one, shown by the device's key.
  public func renewSession() async throws {
    try await alone { try await settle(opened(create: false), purpose: 1) }
  }

  // MARK: the connection

  /// Identifies, catches up every group, and answers; from then on what happens arrives by itself. A connection that is lost
  /// later is made again until `disconnect`. When the first one fails there is none, and the error says why.
  public func connect() async throws {
    let engine = try await enrolled()
    guard engine === self.engine else { throw DillaError(.notConnected) }  // Closed meanwhile.
    if link == nil {
      let first = Task { try await self.firstConnection(engine) }
      link = Link(first: first, stay: Task { if let gateway = try? await first.value { await self.stay(gateway, engine) } })
    }
    let mine = link
    do {
      _ = try await mine?.first.value
    } catch {
      if let mine, link?.first == mine.first { link = nil }
      throw (error as? DillaError) ?? DillaError(.notConnected)
    }
  }

  private func firstConnection(_ engine: SyncEngine) async throws -> Gateway {
    for attempt in 1... {
      do {
        return try await begun(engine)
      } catch let error as DillaError where error == DillaError(.network) && attempt < 3 {
        // It may have been cut in the middle of catching up. What was applied is kept.
        try await Task.sleep(for: .milliseconds(200))
      }
    }
    throw DillaError(.network)
  }

  private func begun(_ engine: SyncEngine) async throws -> Gateway {
    // Now there is somebody to ask, so nothing is shown before the answer.
    let groups = try await engine.core.run { try $0.groups().filter { $0.kind == 0 }.map(\.groupId) }
    let gateway = try await dial(engine.core)
    unread.mark(groups)
    do {
      try await engine.begin(gateway)
      return gateway
    } catch {
      await engine.leave()
      throw error
    }
  }

  private func stay(_ first: Gateway, _ engine: SyncEngine) async {
    await engine.follow(first)
    await engine.leave()
    var wait = 0.25
    while !Task.isCancelled, await !engine.revoked {
      do {
        try await Task.sleep(for: .seconds(wait * .random(in: 0.5...1)))
        let gateway = try await begun(engine)
        wait = 0.25
        await engine.follow(gateway)
        await engine.leave()
      } catch let error as DillaError where error == DillaError(.revoked) {
        return
      } catch {
        wait = min(wait * 2, 30)
      }
    }
  }

  /// One connection. A session the server does not take is renewed with the device's key, once. Whoever closes the store waits for
  /// this, so nothing here may ask for the store by `opened`.
  private func dial(_ core: CoreActor) async throws -> Gateway {
    let began = ContinuousClock.now
    for last in [false, true] {
      let token = try await core.run { try $0.session()?.token.reveal() }
      if let token {
        let socket = try await self.socket(http.gateway())
        dialing = socket
        defer { dialing = nil }
        do {
          try Task.checkCancellation()
          let gateway = try await Gateway.open(socket, token: token, unread: unread)
          if Task.isCancelled {
            await gateway.close()
            throw CancellationError()
          }
          return gateway
        } catch let error as DillaError where error == DillaError(.sessionRefused) && !last {
        } catch {
          await socket.shut()
          throw error
        }
      }
      defer { sessionTime = ContinuousClock.now - began }
      try await renew(core, refused: token)
    }
    throw DillaError(.sessionRefused)
  }

  /// Waits for whoever is at the enrolment or the session now, and renews only if they did not.
  private func renew(_ core: CoreActor, refused token: String?) async throws {
    while signingIn { try await Task.sleep(for: .milliseconds(50)) }
    let now = try await core.run { try $0.session()?.token.reveal() }
    if now == nil || now == token { try await alone { try await settle(core, purpose: 1) } }
  }

  /// Ends the connection, says how far this phone is, and closes the store. The next call that needs the store opens it again.
  public func disconnect() async {
    let link = self.link
    self.link = nil
    link?.first.cancel()
    await dialing?.shut()
    if let open = core {
      let working = engine
      (core, engine) = (nil, nil)
      closing = Task {
        var (times, last) = ([(String, Duration)](), ContinuousClock.now)
        func passed(_ step: String) {
          times.append((step, ContinuousClock.now - last))
          last = .now
        }
        // Before the task that follows the connection is let go: whoever stops following forgets the connection.
        await working?.rest()
        passed("rest")
        link?.stay.cancel()
        _ = try? await link?.first.value
        passed("first")
        await link?.stay.value
        passed("stay")
        await working?.leave()  // The last thing: whoever was at work has the pages from before.
        passed("leave")
        await open.shut()
        passed("shut")
        await closed(times, open.slowest)
      }
    }
    await closing?.value
  }

  private func closed(_ steps: [(String, Duration)], _ calls: [String: Duration]) {
    lastClose = (steps.map { ($0.0, $0.1.ms) }, calls.mapValues(\.ms))
  }

  /// The store, and the engine on it. Without `create` a phone that has none gets none made for the question.
  func opened(create: Bool = true) async throws -> CoreActor {
    while core == nil, let closing {
      await closing.value
      if self.closing == closing { self.closing = nil }
    }
    guard !erasing else { throw DillaError(.signingIn) }
    if let core { return core }
    guard create || FileManager.default.fileExists(atPath: path) else { throw DillaError(.notSignedIn) }
    let opened = try CoreActor(path: path, keys: keys, role: role)
    core = opened
    engine = SyncEngine(core: opened, http: http, unread: unread, rows: rows)
    return opened
  }

  /// The engine, on a phone whose enrolment got as far as the account's list.
  private func enrolled() async throws -> SyncEngine {
    let me = try await opened(create: false).run { try $0.identity() }
    guard me.phase == 2 else { throw DillaError(.notSignedIn) }
    guard me.listPublished else { throw DillaError(.signInUnfinished) }
    guard let engine else { throw DillaError(.notConnected) }
    return engine
  }

  // MARK: what the screens read and do

  /// The servers with their channels, as the last connection saw them.
  public func servers() async throws -> [ServerRow] {
    guard link != nil, let engine else { throw DillaError(.notConnected) }
    return await engine.servers
  }

  /// Whether a connection stands, this phone is in every channel and nothing waits to be tried again.
  public func isUpToDate() async throws -> Bool {
    guard link != nil, let engine else { return false }
    return try await engine.isUpToDate()
  }

  /// The groups that have something new to show, for as long as the store stays open.
  public func changes() async throws -> AsyncStream<Data> { try await enrolled().changes }

  /// A channel's rows from the store, oldest first: the newest `limit` before `seq`, or of all. `E_REMOVALS_UNREAD`: something may
  /// have been removed, and the phone has not read yet what. That is so from the moment a connection stands until the server was
  /// asked, and stays so when the connection ends before that. After a new start nobody could be asked until the first connection
  /// stands, so this answers what the store has, a message that was removed meanwhile too.
  public func timeline(of channel: Data, before seq: UInt64 = 0, limit: UInt32 = 100) async throws -> [TimelineRow] {
    let engine = try await enrolled()
    guard let group = try await engine.core.run({ try $0.groups().group(of: channel) }) else { return [] }
    return try await engine.timeline(group.groupId, before: seq, limit: limit)
  }

  /// The channels the store has messages of.
  public func storedChannels() async throws -> [Data] {
    return try await enrolled().core.run { try $0.groups().filter { $0.kind == 0 }.map(\.targetId) }
  }

  /// Answers when the server has the message, however long that takes. The error says what became of it:
  /// - `E_QUEUED`: the phone left first. The store keeps the message, and sends it with the next connection.
  /// - `E_NOT_SENT_…` and why: it was refused for good.
  /// - Any other: nothing was stored, so nothing will be sent.
  public func send(_ text: String, to channel: Data) async throws {
    guard link != nil, let engine else { throw DillaError(.notConnected) }
    // The server says which channels there are, and never for whom a text is sealed: that is in the store.
    guard await engine.servers.contains(where: { $0.channels.contains { $0.id == channel } }),
      let group = try await engine.core.run({ try $0.groups().group(of: channel) }), group.state != 4
    else { throw DillaError(.unknownChannel) }
    try await engine.send(text, to: group.groupId)
  }

  /// One group and nothing else, then the connection ends: what a notification has time for. Answers the newest rows.
  public func bringUpToDate(group: Data) async throws -> [TimelineRow] {
    let engine = try await enrolled()
    if link != nil {
      await engine.tend(group)
      return try await engine.timeline(group, before: 0, limit: 50)
    }
    do {
      let gateway = try await dial(engine.core)
      unread.mark([group])
      try await engine.bringUpToDate(group, gateway)
      let rows = try await engine.timeline(group, before: 0, limit: 50)
      await disconnect()
      return rows
    } catch {
      await disconnect()
      throw error
    }
  }

  /// What the last closing took in ms, step by step, and the longest call of the core's while the store was open, by who made it.
  public private(set) var lastClose: (steps: [(name: String, ms: Int)], calls: [String: Int]) = ([], [:])

  // MARK: a notification

  /// One group's messages and removals, and the lists that a message of `sender`'s needs, on a store that was just opened. The caller
  /// ends the connection.
  func read(_ group: Data, for sender: Data, _ core: CoreActor) async throws {
    guard link == nil, let engine else { throw DillaError(.notConnected) }
    let gateway = try await dial(core)
    unread.mark([group])
    try await engine.bringUpToDate(group, gateway, for: sender)
  }

  func halt() async {
    await dialing?.shut()
    await engine?.halt()
  }

  func spent() async -> (session: Duration, feed: Duration, requests: Int) {
    await (sessionTime, engine?.feedTime ?? .zero, overHttp.get() + Int(engine?.asked() ?? 0))
  }

  // MARK: the store

  /// Who the store belongs to. A phone without a store gets none made for the question.
  private func identity() async throws -> IdentityState? {
    guard core != nil || FileManager.default.fileExists(atPath: path) else { return nil }
    let me = try await opened().run { try $0.identity() }
    return me.phase == 2 ? me : nil
  }

  /// Whoever is connected or sends is stopped before, and cannot open the store while it goes.
  private func erase() async throws {
    erasing = true
    defer { erasing = false }
    await disconnect()
    unread.clear()
    try CoreActor.erase(path: path, keys: keys)
  }
}
