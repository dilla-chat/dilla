import Foundation
import Synchronization
import Testing
import m0_core_ffi

#if canImport(FoundationNetworking)
  import FoundationNetworking
#endif

@testable import DillaClient
@testable import m0_client

/// Against the second test host and the desktop beside it, over a socket that can be told what to do with each frame. One after
/// another: they share a phone, signed in once.
@Suite(.serialized, .timeLimit(.minutes(2))) struct SyncTests {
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
    let began = ContinuousClock.now
    try await phone.client.send("again", to: phone.channel())
    #expect(ContinuousClock.now - began >= .seconds(5))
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

  /// The server gives the phone a change nobody can apply, whenever it is back in the group. What waits is not given up for that, and
  /// goes out as soon as the group is well, without anybody sending anything.
  @Test func aMessageWaitsUntilThePhoneIsBackInTheGroup() async throws {
    let phone = try await Phone.online()
    let (group, sent) = try await (phone.group(), phone.sent())
    await phone.client.disconnect()
    let request = Cbor.array([.uint(0), .null, .text("waits"), .array([]), .null]).encoded
    let now = UInt64(Date().timeIntervalSince1970)
    _ = try await phone.client.opened().run { try $0.sendPrepare(group: group, request: request, now: now) }
    let client = phone.client
    phone.wire.rule {
      guard case .answer(let line, let frame) = $0, line.contains("/handshakes?"), let id = frame.payload.first,
        let from = line.firstMatch(of: /from=(\d+)/).flatMap({ UInt64($0.1) }), let epoch = try? await client.engine?.row(group)?.epoch
      else { return .pass }
      let row = Cbor.array([.uint(from), .uint(epoch), .uint(1), .null, .bytes(Data(count: 40))])
      return .instead([Frame(Frame.Op.response, [id, .uint(200), .bytes(Cbor.array([row]).encoded)])])
    }
    phone.wire.forget()
    try await client.connect()
    #expect(phone.wire.count("POST", "/resync") >= 1)
    try await phone.showsNothing()
    func states() async throws -> [UInt64] {
      try await Cbor(decoding: client.opened().run { try $0.outbox(group: group) }).array(0).map { try $0.array(2)[1].uint() }
    }
    #expect(try await states() == [0])
    // As a `send` that is still at work does.
    let engine = try #require(await client.engine)
    await #expect(throws: DillaError(code: "E_OUT_OF_GROUP")) { try await engine.lane(group) { try await engine.drain(group) } }
    #expect(try await states() == [0])
    phone.wire.rule { _ in .pass }
    let end = ContinuousClock.now + .seconds(20)
    while try await !states().isEmpty, ContinuousClock.now < end { try await Task.sleep(for: .milliseconds(50)) }
    #expect(try await phone.agrees() == sent + 1)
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
    // The desktop makes the new key. The server's question is put in here, and by then there is nothing left to do, unless the
    // computer is so busy that the phone is first.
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
    print("the phone sent \(phone.wire.count("POST", "/commit")) commits")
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

  /// From the moment a connection stands there is somebody to ask, so nothing is shown before the answer.
  @Test func aRemovalFeedIsReadBeforeAGroupIsShown() async throws {
    let phone = try await Phone.online()
    let sent = try await phone.sent()
    await phone.client.disconnect()
    try await World.peer("send", ["n": 1])
    #expect(try await phone.sent() == sent)

    let (first, feed) = (Gate(), Gate())
    let asked = Mutex<[String]>([])
    phone.wire.rule {
      guard case .answer(let line, _) = $0 else { return .pass }
      asked.withLock { $0.append(line) }
      if line == "GET /v1/communities" { await first.wait() }
      if line.contains("/moderation/removals") { await feed.wait() }
      return .pass
    }
    let connecting = Task { try await phone.client.connect() }
    try await eventually(within: .seconds(20)) { asked.withLock { $0.isEmpty } ? nil : true }
    try await phone.showsNothing()
    first.open()
    try await eventually(within: .seconds(20)) { asked.withLock { $0.contains { $0.contains("/moderation/removals") } } ? true : nil }
    try await phone.showsNothing()
    // Nor when the phone lost its connection instead, and only looks at what it has.
    await phone.client.disconnect()
    try await phone.showsNothing()
    feed.open()
    await #expect(throws: DillaError.self) { try await connecting.value }
    try await phone.client.connect()
    #expect(try await phone.agrees() == sent + 1)
  }

  /// A moderator removes a message that the phone showed before it went away, and nothing new follows. The feed alone says so, with
  /// a proof by a device the phone has to look up. Then one it never had, and one while it is there.
  @Test func whatAModeratorRemovedIsRemoved() async throws {
    let phone = try await Phone.online()
    let place = try await phone.says("removed")
    await phone.client.disconnect()
    try await World.peer("remove", ["which": "newest"])
    #expect(try await phone.status(place) == 0)  // Nobody could tell it.
    // Its notice would do for the message, and is not to be had after a long absence.
    phone.wire.rule {
      if case .frame(let frame) = $0, frame.op == Frame.Op.deleted { return .instead([]) }
      return .pass
    }
    phone.wire.forget()
    try await phone.client.connect()
    let row = try await phone.row(place)
    let isEmpty = row.status == 2 && row.body.isEmpty
    #expect(isEmpty)
    #expect(phone.wire.count("GET", "/moderation/removals") == 1)
    let sent = try await phone.agrees()

    await phone.client.disconnect()
    try await World.peer("send", ["n": 1, "other": true])
    try await World.peer("remove", ["which": "newest"])
    try await phone.client.connect()
    #expect(try await phone.agrees() == sent)
    let never = try #require(await phone.client.timeline(of: phone.channel(), limit: 1).last)
    let isEmptyToo = never.seq > place && never.status == 2 && never.msgId == nil
    #expect(isEmptyToo)

    phone.wire.rule { _ in .pass }
    let last = try await phone.says("removed")
    try await World.peer("remove", ["which": "newest"])
    try await phone.agrees()
    #expect(try await phone.status(last) == 2)
  }

  /// The feed may have more than the notice says, so the group stays closed until it was read.
  @Test func aNoticeWhoseFeedCannotBeReadIsNotForgotten() async throws {
    let phone = try await Phone.online()
    let place = try await phone.says("removed")
    let refused = Mutex(0)
    phone.wire.rule {
      guard case .answer(let line, let frame) = $0, line.contains("/moderation/removals"), let id = frame.payload.first else { return .pass }
      refused.withLock { $0 += 1 }
      let refusal = Cbor.array([.text("E_UNAVAILABLE"), .text(""), .null]).encoded
      return .instead([Frame(Frame.Op.response, [id, .uint(503), .bytes(refusal)])])
    }
    try await World.peer("remove", ["which": "newest"])
    // The second time is the engine's own next try.
    try await eventually(within: .seconds(20)) { refused.withLock { $0 } >= 2 ? true : nil }
    try await phone.showsNothing()
    #expect(try await !phone.client.isUpToDate())
    phone.wire.rule { _ in .pass }
    try await phone.agrees()
    #expect(try await phone.status(place) == 2)
  }

  /// What its author deleted through the server is in no feed, and the server says it once. The phone is waiting for an answer then:
  /// the notice counts as it arrives and not when its turn comes, and it outlives the connection.
  @Test(arguments: [false, true]) func aNoticeNobodyGotToIsNotForgotten(storeIsShut: Bool) async throws {
    let phone = try await Phone.online()
    let busy = try await Busy(phone)
    let place = busy.place
    try await busy.delete()
    try await phone.soonShowsNothing()
    if storeIsShut { try await phone.client.opened().shut() }
    await phone.client.disconnect()
    try await busy.ends()
    try await phone.showsNothing()
    phone.wire.rule { _ in .pass }
    try await phone.client.connect()
    #expect(try await phone.status(place) == 2)
    try await phone.agrees()
  }

  /// More frames than wait for the engine. It does without some of them, and not without what they said.
  @Test func aFullQueueLosesNoDeletion() async throws {
    let phone = try await Phone.online()
    let busy = try await Busy(phone) { frame in
      // Old news, as often as there is room and more.
      let old = Frame(Frame.Op.message, group: frame.group, [.uint(1), .uint(0), .bytes(Data(count: 16)), .bytes(Data()), .bytes(Data()), .uint(0)])
      return Array(repeating: old, count: Gateway.queued + 8) + [frame]
    }
    let connections = phone.wire.connections
    try await busy.delete()
    try await phone.soonShowsNothing()
    try await busy.answered()
    try await phone.agrees()
    #expect(try await phone.status(busy.place) == 2)
    #expect(phone.wire.connections == connections)
  }

  /// More deletions than a phone keeps for its store. The connection ends, and the one that was too many is kept too.
  @Test func aFloodOfNoticesHidesNone() async throws {
    let phone = try await Phone.online()
    let busy = try await Busy(phone) { frame in
      (0..<UInt64(Unread.most)).map { Frame(Frame.Op.deleted, group: frame.group, [.uint(1_000_000 + $0), .uint(1)]) } + [frame]
    }
    let connections = phone.wire.connections
    try? await busy.delete()  // The answer may not come any more.
    try await busy.ends()
    // It makes the next connection by itself, and nothing of the flood is left.
    try await phone.agrees()
    #expect(phone.wire.connections == connections + 1)
    #expect(try await phone.status(busy.place) == 2)
    #expect(try await phone.client.isUpToDate())
  }

  // MARK: whose devices

  /// What is wrong with one person's list is no reason not to read the others'.
  @Test(arguments: ["E_DECODE", "E_TOO_LARGE", "E_REDIRECT"]) func oneBrokenListCostsItsOwnerOnly(code: String) async throws {
    let phone = try await Phone.online()
    let everybody = try await phone.listsAskedFor { _ in nil }
    #expect(Set(everybody).count > 2)
    let victim = Mutex<String?>(nil)
    // Whoever's turn comes first. The very first list is the account's own, read by itself.
    let asked = try await phone.listsAskedFor { user in
      user == everybody.first ? nil : victim.withLock { victim in
        victim = victim ?? user
        return victim == user ? DillaError(code: code) : nil
      }
    }
    let same = Set(asked) == Set(everybody)  // No ids in a report.
    #expect(same && victim.withLock { $0 } != nil)
    _ = try await phone.listsAskedFor { _ in nil }
    try await phone.agrees()
  }

  /// Asking for each person's list in vain takes as long as there are people. One failure says enough about the network.
  @Test(arguments: ["E_NETWORK", "E_TIMEOUT"]) func withoutANetworkNotEveryListIsAskedFor(code: String) async throws {
    let phone = try await Phone.online()
    let asked = try await phone.listsAskedFor { _ in DillaError(code: code) }
    // The account's own, and the first of the only group.
    #expect(asked.count == 2)
    _ = try await phone.listsAskedFor { _ in nil }
    try await phone.agrees()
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
  let web = Web()
  let client: DillaClient
  let store: String

  init() throws {
    let data = try World.newFolder()
    store = data.appendingPathComponent("store.db").path
    let (wire, web) = (wire, web)
    client = try DillaClient(
      server: #require(URL(string: World.sync.secret("server"))), data: data, keys: keys, allowLoopback: true,
      exchange: { try await web.exchange($0, $1) }, rows: 8,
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
    return try await shownLedger(client, channel)
  }

  /// Sends a message, and answers its place once the desktop has it.
  func says(_ text: String) async throws -> UInt64 {
    try await client.send(text, to: channel())
    try await agrees()
    return try #require(await entries().last).seq
  }

  func row(_ seq: UInt64) async throws -> TimelineRow {
    let channel = try #require(await client.storedChannels().first)
    return try #require(await client.timeline(of: channel, before: seq + 1, limit: 1).last { $0.seq == seq })
  }

  /// 2 is deleted. A failed expectation prints what it looked at, so it is not given the row.
  func status(_ seq: UInt64) async throws -> UInt64 { try await UInt64(row(seq).status) }

  /// The group may hold what was removed, and is closed.
  func showsNothing(_ at: SourceLocation = #_sourceLocation) async throws {
    let channel = try #require(await client.storedChannels().first)
    await #expect(throws: DillaError(code: "E_REMOVALS_UNREAD"), sourceLocation: at) {
      try await client.timeline(of: channel).count  // Rows would be printed, with their text.
    }
  }

  func soonShowsNothing(_ at: SourceLocation = #_sourceLocation) async throws {
    let (channel, end) = (try #require(await client.storedChannels().first), ContinuousClock.now + .seconds(5))
    while (try? await client.timeline(of: channel, limit: 1)) != nil, ContinuousClock.now < end { try await Task.sleep(for: .milliseconds(10)) }
    try await showsNothing(at)
  }

  /// Connects anew, and answers whose device lists it asked for, request by request. `fault` says what goes wrong with a person's.
  func listsAskedFor(_ fault: @escaping @Sendable (String) -> DillaError?) async throws -> [String] {
    await client.disconnect()
    web.begin(fault)
    try await client.connect()
    return web.users()
  }

  func sent() async throws -> Int { try await entries().count }

  /// Whether this phone shows what the desktop shows, neither more nor less.
  func compare() async throws -> Bool {
    do {
      return try await counts().allSatisfy { $0.value == 0 }
    } catch let error as DillaError where error == DillaError(code: "E_REMOVALS_UNREAD") {
      return false
    }
  }

  /// How many messages are missing, doubled and so on. One the server deleted before the phone read it came without its content: the
  /// phone knows its place and not its id, and the desktop, which has both, misses it.
  private func counts() async throws -> [String: Int] {
    let shown = try await entries()
    var empty = 0
    if let channel = try await client.storedChannels().first {
      empty = try await client.timeline(of: channel, limit: 200).count { $0.status == 2 && $0.msgId == nil }
    }
    let answer = try await World.peer("compare", ["shown": shown.map { [$0.seq, $0.hash, $0.state] as [Any] }])
    var counts: [String: Int] = [:]
    for what in ["missing", "doubled", "out_of_order", "stale", "unknown"] { counts[what] = try #require(answer[what] as? NSNumber).intValue }
    counts["missing", default: 0] -= empty
    return counts
  }

  /// Waits until it does. Answers how many messages that are.
  @discardableResult
  func agrees() async throws -> Int {
    let end = ContinuousClock.now + .seconds(20)
    while try await !compare() {
      guard ContinuousClock.now < end else {
        Issue.record("the ledgers differ: \(try await counts())")
        throw TooLate()
      }
      try await Task.sleep(for: .milliseconds(50))
    }
    return try await sent()
  }
}

/// A phone that waits for the answer to a message it sends. Nothing else gets a turn in the group meanwhile.
private struct Busy {
  /// Another message of the phone's, which every device has.
  let place: UInt64
  private let phone: Phone
  private let sending: Task<Void, any Error>
  private let release: Shared<Bool>

  /// `instead` makes the frames that arrive in place of the notice.
  init(_ phone: Phone, instead: @escaping @Sendable (Frame) -> [Frame] = { [$0] }) async throws {
    place = try await phone.says("soon gone")
    let channel = try await phone.channel()
    let (held, release) = (Shared<Frame?>(nil), Shared(false))
    phone.wire.rule {
      switch $0 {
      case .answer(let line, let frame) where line.hasPrefix("POST") && line.hasSuffix("/message"):
        held.set(frame)
        return .instead([])
      case .answer("GET /v1/communities", let frame) where release.get():
        release.set(false)
        return .instead([held.get(), frame].compactMap { $0 })
      case .frame(let frame) where frame.op == Frame.Op.deleted: return .instead(instead(frame))
      default: return .pass
      }
    }
    (self.phone, self.release) = (phone, release)
    sending = Task { try await phone.client.send("busy", to: channel) }
    try await eventually(within: .seconds(20)) { held.get() }
  }

  /// The author deletes the message through the server, as a member who may not send does.
  func delete() async throws {
    let (group, engine) = (try await phone.group(), try #require(await phone.client.engine))
    _ = try await engine.ask("DELETE", "/v1/groups/\(group.hex)/messages/\(place)")
  }

  /// The answer it waits for comes.
  func answered() async throws {
    release.set(true)
    _ = try await phone.client.engine?.ask("GET", "/v1/communities")
    try await sending.value
  }

  /// However it ends.
  func ends() async throws { _ = await sending.result }
}

/// A `Mutex` that can be kept in more than one place.
private final class Shared<T: Sendable>: Sendable {
  private let value: Mutex<T>
  init(_ value: T) { self.value = Mutex(value) }
  func get() -> T { value.withLock { $0 } }
  func set(_ new: T) { value.withLock { $0 = new } }
}

/// The phone's requests over HTTP. Of those for a device list it knows whose, and may let them fail.
private final class Web: Sendable {
  private let state = Mutex<(asked: [String], fault: @Sendable (String) -> DillaError?)>(([], { _ in nil }))

  func begin(_ fault: @escaping @Sendable (String) -> DillaError?) { state.withLock { $0 = ([], fault) } }

  /// Whose lists were asked for, once for each request.
  func users() -> [String] { state.withLock { $0.asked } }

  func exchange(_ request: URLRequest, _ limits: Http.Limits) async throws -> (Data, Int) {
    let parts = request.url?.path.split(separator: "/").map(String.init) ?? []
    if parts.count == 4, parts[1] == "users", parts[3] == "device-list" {
      let fault = state.withLock {
        $0.asked.append(parts[2])
        return $0.fault
      }
      if let error = fault(parts[2]) { throw error }
    }
    return try await Http.live(request, limits)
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
