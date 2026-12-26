import Foundation
import Synchronization
import Testing
import m0_core_ffi

@testable import DillaClient
@testable import m0_client

/// Against the second test host and the desktop beside it, over a socket that can be told what to do with each frame. One after
/// another: they share a phone, signed in once.
@Suite(.serialized) struct SyncTests {
  // MARK: what the server says unasked

  @Test func aLiveFrameBelowNextSeqIsDropped() async throws {
    let phone = try await Phone.online()
    let first = Mutex<Frame?>(nil)
    // Every message comes twice, and the first one again after each later one.
    phone.wire.rule {
      guard case .frame(let frame) = $0, frame.op == Frame.Op.message else { return .pass }
      let old = first.withLock { first in
        defer { first = first ?? frame }
        return first
      }
      return .instead([frame, frame] + (old.map { [$0] } ?? []))
    }
    phone.wire.forget()
    try await World.peer("send", ["n": 3])
    try await phone.agrees()
    // Nothing was wrong, so nothing was asked for.
    #expect(phone.wire.count("GET", "/messages") == 0)
  }

  @Test func aGapStartsACatchUpAndAppliesOnce() async throws {
    let phone = try await Phone.online()
    let lost = Mutex(false)
    phone.wire.rule {
      guard case .frame(let frame) = $0, frame.op == Frame.Op.message else { return .pass }
      return lost.withLock { lost in
        defer { lost = true }
        return lost ? .pass : .instead([])
      }
    }
    phone.wire.forget()
    try await World.peer("send", ["n": 1])
    try await eventually(within: .seconds(20)) { lost.withLock { $0 } ? true : nil }
    #expect(try await !phone.compare())
    #expect(phone.wire.count("GET", "/messages") == 0)
    try await World.peer("send", ["n": 1])
    try await phone.agrees()
    #expect(phone.wire.count("GET", "/messages") == 1)
  }

  // MARK: sending

  /// The server took the message, and the connection ended before it could say so.
  @Test func anAnswerLostOnSendDoesNotPostTwice() async throws {
    let phone = try await Phone.online()
    phone.wire.once {
      if case .answer(let line, _) = $0, line.hasPrefix("POST"), line.hasSuffix("/message") { return .cut }
      return .pass
    }
    phone.wire.forget()
    let sent = try await phone.sent()
    try await phone.client.send("once", to: phone.channel())
    #expect(phone.wire.count("POST", "/message") == 1)
    #expect(try await phone.agrees() == sent + 1)
  }

  /// The other way round, which looks the same from here: the server never got it.
  @Test func aMessageTheServerNeverGotIsSentAgain() async throws {
    let phone = try await Phone.online()
    phone.wire.once {
      if case .asks(let line) = $0, line.hasPrefix("POST"), line.hasSuffix("/message") { return .cut }
      return .pass
    }
    phone.wire.forget()
    let sent = try await phone.sent()
    try await phone.client.send("again", to: phone.channel())
    #expect(phone.wire.count("POST", "/message") == 2)
    // It looked twice in between.
    let lines = phone.wire.lines()
    let posts = lines.indices.filter { lines[$0].hasPrefix("POST") && lines[$0].hasSuffix("/message") }
    #expect(try lines[#require(posts.first)...#require(posts.last)].count { $0.hasPrefix("GET") && $0.contains("/messages?") } >= 2)
    #expect(try await phone.agrees() == sent + 1)
  }

  @Test func bothSendAtOnce() async throws {
    let phone = try await Phone.online()
    let (sent, channel) = try await (phone.sent(), phone.channel())
    try await withThrowingTaskGroup(of: Void.self) { all in
      all.addTask { try await World.peer("send", ["n": 10]) }
      for i in 0..<5 { all.addTask { try await phone.client.send("beside \(i)", to: channel) } }
      try await all.waitForAll()
    }
    #expect(try await phone.agrees() == sent + 15)
  }

  // MARK: away and back

  @Test func closingInTheMiddleOfAPageLosesNothing() async throws {
    let phone = try await Phone.online()
    let sent = try await phone.sent()
    await phone.client.disconnect()
    // Some pages: they are small here.
    try await World.peer("send", ["n": 30])
    #expect(try await phone.sent() == sent)

    // The first page is on its way when the phone closes everything, and the second when the connection breaks.
    let gate = Gate()
    let pages = Mutex(0)
    phone.wire.rule {
      guard case .answer(let line, _) = $0, line.hasPrefix("GET"), line.contains("/messages?") else { return .pass }
      switch pages.withLock({ $0 += 1; return $0 }) {
      case 1:
        await gate.wait()
        return .pass
      case 3: return .cut
      default: return .pass
      }
    }
    let connecting = Task { try await phone.client.connect() }
    try await eventually(within: .seconds(20)) { pages.withLock { $0 } > 0 ? true : nil }
    let closing = Task { await phone.client.disconnect() }
    try await Task.sleep(for: .milliseconds(100))
    gate.open()
    await closing.value
    await #expect(throws: DillaError.self) { try await connecting.value }

    try await phone.client.connect()
    #expect(try await phone.agrees() == sent + 30)
    #expect(pages.withLock { $0 } >= 4)
  }

  @Test func changesWhileAwayAreCaughtUp() async throws {
    let phone = try await Phone.online()
    try await World.peer("send", ["n": 3])
    let sent = try await phone.agrees()
    await phone.client.disconnect()
    try await World.peer("edit", ["which": "oldest"])
    // More than two pages of messages before the key changes.
    try await World.peer("send", ["n": 20])
    try await World.peer("add_member")
    try await World.peer("send", ["n": 2])
    try await World.peer("edit", ["which": "newest"])
    try await World.peer("send", ["n": 1])
    try await World.peer("delete", ["which": "newest"])
    try await phone.client.connect()
    #expect(try await phone.agrees() == sent + 23)
    // And the epochs after them are this phone's too.
    try await phone.client.send("after", to: phone.channel())
    #expect(try await phone.agrees() == sent + 24)
  }

  @Test func aMemberIsPutOutWhileThePhoneIsThere() async throws {
    let phone = try await Phone.online()
    let sent = try await phone.sent()
    // The desktop makes the new key. The server's question is put in here, and by then there is nothing left to do.
    phone.wire.once {
      guard case .frame(let frame) = $0, frame.op == Frame.Op.message else { return .pass }
      return .instead([frame, Frame(Frame.Op.commitNeeded, group: frame.group, [.uint(1), .array([]), .uint(1_000), .uint(1)])])
    }
    phone.wire.forget()
    try await World.peer("remove_member")
    try await World.peer("send", ["n": 1])
    try await phone.agrees()
    try await phone.client.send("without them", to: phone.channel())
    #expect(try await phone.agrees() == sent + 2)
    #expect(phone.wire.count("GET", "/proposals") >= 1)
    #expect(phone.wire.count("POST", "/commit") == 0)
  }

  @Test func oneGroupIsBroughtUpToDateWithoutStayingConnected() async throws {
    let phone = try await Phone.online()
    let group = try await phone.group()
    await phone.client.disconnect()
    try await World.peer("absent")
    try await World.peer("send", ["n": 1])
    let rows = try await phone.client.bringUpToDate(group: group)
    #expect(!rows.isEmpty)
    #expect(try await phone.compare())
    // The connection is gone, as the server sees it too, and the next message does not come.
    try await World.peer("absent")
    try await World.peer("send", ["n": 1])
    try await Task.sleep(for: .milliseconds(500))
    #expect(try await !phone.compare())
  }

  // MARK: what a screen may see

  @Test func aRemovalFeedIsReadBeforeAGroupIsShown() async throws {
    let phone = try await Phone.online()
    let (group, sent) = try await (phone.group(), phone.sent())
    let gate = Gate()
    let asked = Mutex(false)
    phone.wire.rule {
      guard case .answer(let line, _) = $0, line.contains("/moderation/removals") else { return .pass }
      asked.withLock { $0 = true }
      await gate.wait()
      return .pass
    }
    try await World.peer("send", ["n": 1])
    try await eventually(within: .seconds(20)) { asked.withLock { $0 } ? true : nil }
    // The store has the message, and no screen gets it.
    let row = try #require(try await phone.client.opened().run { try $0.timeline(group: group, beforeSeq: 0, limit: 1) }.last)
    let shown = try await phone.client.timeline(of: phone.channel(), limit: 1).last
    #expect(try #require(shown).seq < row.seq)
    #expect(try await phone.sent() == sent)
    // Nor when the phone lost its connection instead, and only looks at what it has.
    await phone.client.disconnect()
    gate.open()
    #expect(try await phone.sent() == sent)
    try await phone.client.connect()
    #expect(try await phone.agrees() == sent + 1)
  }

  // MARK: the session and the store

  /// The renewal is the other one's work already, and the connection takes its session.
  @Test func aRefusedSessionWaitsForWhoeverIsRenewingIt() async throws {
    let phone = try await Phone.online()
    await phone.client.disconnect()
    let later = UInt64(Date().timeIntervalSince1970) + 3600
    try await phone.client.opened().run { try $0.sessionStore(token: String(repeating: "a", count: 43), expires: later, idleExpires: later) }
    async let renewed: Void = phone.client.renewSession()
    try await phone.client.connect()
    try await renewed
    try await phone.agrees()

    // Alone it does it itself.
    await phone.client.disconnect()
    try await phone.client.opened().run { try $0.sessionStore(token: String(repeating: "b", count: 43), expires: later, idleExpires: later) }
    try await phone.client.connect()
    try await phone.agrees()
  }

  @Test func aPhoneWithoutAnAccountDoesNotConnect() async throws {
    let phone = try Phone()
    await #expect(throws: DillaError(code: "E_NOT_SIGNED_IN")) { try await phone.client.connect() }
    await #expect(throws: DillaError(code: "E_NOT_CONNECTED")) { try await phone.client.send("no", to: Data(count: 16)) }
    #expect(!FileManager.default.fileExists(atPath: phone.store))
  }

  /// The last one here: the next phone is a new one, and its first join goes wrong.
  @Test func connectingAndSendingAreStoppedBeforeAnErase() async throws {
    let phone = try await Phone.online()
    let channel = try await phone.channel()
    let gate = Gate()
    let sending = Mutex(false)
    phone.wire.rule {
      guard case .answer(let line, _) = $0, line.hasPrefix("POST"), line.hasSuffix("/message") else { return .pass }
      sending.withLock { $0 = true }
      await gate.wait()
      return .pass
    }
    let send = Task { try await phone.client.send("too late", to: channel) }
    try await eventually(within: .seconds(20)) { sending.withLock { $0 } ? true : nil }
    // A screen reads meanwhile. That must not open the store again.
    let screen = Task { while !Task.isCancelled { _ = try? await phone.client.storedChannels() } }
    try await phone.client.startOver()
    screen.cancel()
    gate.open()
    await #expect(throws: DillaError.self) { try await send.value }
    #expect(phone.keys.isEmpty)
    #expect(!FileManager.default.fileExists(atPath: phone.store))
    let connections = phone.wire.connections
    try await Task.sleep(for: .seconds(1))
    #expect(phone.wire.connections == connections)
    #expect(!FileManager.default.fileExists(atPath: phone.store))

    // The server takes the join, and the phone does not hear of it.
    phone.wire.once {
      if case .answer(let line, _) = $0, line.hasSuffix("/resync") { return .cut }
      return .pass
    }
    phone.wire.forget()
    try await phone.signIn()
    try await phone.client.connect()
    #expect(phone.wire.count("POST", "/resync") == 2)
    // It reads what comes after its join, and not what was before.
    let before = try await phone.entries().count
    try await World.peer("send", ["n": 2])
    try await phone.client.send("here", to: channel)
    let after = ContinuousClock.now + .seconds(20)
    while try await phone.entries().count < before + 3, ContinuousClock.now < after { try await Task.sleep(for: .milliseconds(50)) }
    let entries = try await phone.entries()
    #expect(entries.count == before + 3 && Set(entries.map(\.hash)).count == entries.count)
    await phone.client.disconnect()
  }
}

/// A phone of the second account.
private struct Phone {
  let keys = MemoryKeys()
  let wire = Wire()
  let client: DillaClient
  let store: String

  init() throws {
    let data = try World.newFolder()
    store = data.appendingPathComponent("store.db").path
    let wire = wire
    client = try DillaClient(
      server: #require(URL(string: World.sync.secret("server"))), data: data, keys: keys, allowLoopback: true, rows: 8,
      socket: { wire.open($0) })
  }

  private static let shared = Mutex<Phone?>(nil)

  /// The suite's phone, signed in, connected and with everything the desktop has. Its frames pass untouched.
  static func online() async throws -> Phone {
    let phone = try shared.withLock { shared in
      let phone = try shared ?? Phone()
      shared = phone
      return phone
    }
    phone.wire.rule { _ in .pass }
    let isNew = !FileManager.default.fileExists(atPath: phone.store)
    if isNew { try await phone.signIn() }
    try await phone.client.connect()
    if isNew { try await World.peer("send", ["n": 1]) }  // Two empty ledgers agree on nothing.
    try await phone.agrees()
    return phone
  }

  func signIn() async throws {
    try await client.signIn(
      user: World.sync.secret("username"), password: World.sync.secret("password"), code: Codes.sync.next(),
      recoveryKey: World.sync.secret("recovery_key"))
  }

  func channel() async throws -> Data {
    let servers = try await client.servers()
    try #require(servers.count == 1 && servers[0].channels.count == 1)
    return servers[0].channels[0].id
  }

  func group() async throws -> Data {
    let servers = try await client.servers()
    return try #require(servers.first?.channels.first?.group)
  }

  func entries() async throws -> [LedgerEntry] {
    guard let channel = try await client.storedChannels().first else { return [] }
    return try await ledger(client, channel)
  }

  func sent() async throws -> Int { try await entries().count }

  /// Whether this phone shows what the desktop shows, neither more nor less.
  func compare() async throws -> Bool { try await counts()["clean"] as? Bool == true }

  /// How many messages are missing, doubled and so on.
  private func counts() async throws -> [String: Any] {
    let shown = try await entries().map { [$0.seq, $0.hash, $0.state] as [Any] }
    return try await World.peer("compare", ["shown": shown])
  }

  /// Waits until it does. Answers how many messages that are.
  @discardableResult
  func agrees() async throws -> Int {
    let end = ContinuousClock.now + .seconds(20)
    while try await !compare() {
      guard ContinuousClock.now < end else {
        Issue.record("the ledgers differ: \(try await counts().filter { $0.key != "id" })")
        throw TooLate()
      }
      try await Task.sleep(for: .milliseconds(50))
    }
    return try await sent()
  }
}

/// Opens once, for whoever waits.
private final class Gate: Sendable {
  private let isOpen = Mutex(false)
  func open() { isOpen.withLock { $0 = true } }
  func wait() async { while !isOpen.withLock({ $0 }) { try? await Task.sleep(for: .milliseconds(10)) } }
}

/// The connections of a phone, and what is to happen on them.
private final class Wire: Sendable {
  enum Passing {
    /// A request on its way out, as "METHOD /route".
    case asks(String)
    /// Its answer, on its way in.
    case answer(String, Frame)
    /// Anything the server says unasked.
    case frame(Frame)
  }

  enum Act {
    case pass
    /// Only inwards.
    case instead([Frame])
    /// The connection breaks before it passes.
    case cut
  }

  typealias Rule = @Sendable (Passing) async -> Act
  private let now = Mutex<Rule>({ _ in .pass })
  private let asked = Mutex<[String]>([])
  private let opened = Mutex(0)

  var connections: Int { opened.withLock { $0 } }
  func rule(_ rule: @escaping Rule) { now.withLock { $0 = rule } }

  /// Until it first does something.
  func once(_ rule: @escaping Rule) {
    let done = Mutex(false)
    self.rule {
      guard !done.withLock({ $0 }) else { return .pass }
      let act = await rule($0)
      if case .pass = act { return act }
      done.withLock { $0 = true }
      return act
    }
  }

  func act(on passing: Passing) async -> Act {
    if case .asks(let line) = passing { asked.withLock { $0.append(line) } }
    return await now.withLock { $0 }(passing)
  }

  func forget() { asked.withLock { $0 = [] } }
  func lines() -> [String] { asked.withLock { $0 } }

  /// How many requests there were since `forget`, for a route that ends so, whatever it asks for.
  func count(_ method: String, _ end: String) -> Int {
    lines().count { $0.hasPrefix(method + " ") && $0.prefix { $0 != "?" }.hasSuffix(end) }
  }

  func open(_ url: URL) -> GatewaySocket {
    opened.withLock { $0 += 1 }
    return Socket(LiveSocket(url), self)
  }

  private final class Socket: GatewaySocket {
    private let live: LiveSocket
    private let wire: Wire
    private let requests = Mutex<[Data: String]>([:])
    private let ready = Mutex<[Frame]>([])

    init(_ live: LiveSocket, _ wire: Wire) { (self.live, self.wire) = (live, wire) }

    func send(_ data: Data) async throws {
      let frame = try Frame(decoding: data)
      if frame.op == Frame.Op.request {
        let line = try frame[1].text() + " " + frame[2].text()
        requests.withLock { $0[frame.payload[0].encoded] = line }
        if case .cut = await wire.act(on: .asks(line)) { return await live.shut() }
      }
      try await live.send(data)
    }

    func receive() async throws -> Data {
      while true {
        if let next = ready.withLock({ $0.isEmpty ? nil : $0.removeFirst() }) { return next.encoded }
        let data = try await live.receive()
        let frame = try Frame(decoding: data)
        let line = frame.op == Frame.Op.response ? requests.withLock { $0[frame.payload[0].encoded] } : nil
        switch await wire.act(on: line.map { .answer($0, frame) } ?? .frame(frame)) {
        case .pass: return data
        case .instead(let frames): ready.withLock { $0 = frames }
        case .cut:
          await live.shut()
          throw DillaError(code: "E_NETWORK")
        }
      }
    }

    func shut() async { await live.shut() }
  }
}
