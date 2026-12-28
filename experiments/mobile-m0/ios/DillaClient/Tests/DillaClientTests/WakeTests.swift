import Foundation
import Synchronization
import Testing

@testable import DillaClient
@testable import m0_client

private typealias Phone = SyncPhone

extension SyncTests {
  /// A push while the app is closed, on its store. Among the tests of `SyncTests`, since they share the phone and the desktop.
  @Suite struct WakeTests {
    @Test func aDirectMessageNeedsNoStore() async throws {
      let phone = try await Phone.online()
      await phone.client.disconnect()
      let changed = { try FileManager.default.attributesOfItem(atPath: phone.store)[.modificationDate] as? Date }
      let before = try #require(try changed())
      let push = PushRecord(kind: .directMessage, channel: Data(count: 16), server: nil, sender: Data(count: 16), position: 1)
      let asked = Shared(false)
      let (outcome, report) = await Wake.run(
        push: push,
        client: {
          asked.set(true)
          throw DillaError(code: "E_TEST")
        }, deadline: .seconds(5))
      #expect(outcome == .text(kind: .directMessage))
      #expect(report.outcome == "text" && report.requests == 0)
      #expect(!asked.get())
      #expect(try changed() == before)
    }

    @Test func aMentionReadsTheFeedFirst() async throws {
      let phone = try await Phone.online()
      let push = try await phone.mentioned()
      phone.wire.forget()
      let (outcome, report) = await phone.wakes(push)
      guard case .mention = outcome else { return #expect(report.outcome == "mention") }
      let lines = phone.wire.lines()
      let feed = try #require(lines.firstIndex { $0.contains("/moderation/removals") })
      #expect(try feed > #require(lines.lastIndex { $0.contains("/messages?") }))
      #expect(report.sessionMs == 0 && report.requests >= lines.count)

      // And it is not only asked: without its answer nothing is shown.
      let second = try await phone.mentioned()
      phone.wire.rule {
        guard case .answer(let line, let frame) = $0, line.contains("/moderation/removals") else { return .pass }
        let refusal = Cbor.bytes(Cbor.array([.text("E_INTERNAL"), .text(""), .null]).encoded)
        return .instead([Frame(Frame.Op.response, [frame.payload[0], .uint(500), refusal])])
      }
      let (hidden, _) = await phone.wakes(second)
      #expect(hidden == .generic(reason: "E_INTERNAL"))
    }

    /// The core has the lists of the others. In a channel of 200 people reading them again took 18 s.
    @Test func onlyTheSendersListIsReadAgain() async throws {
      let phone = try await Phone.online()
      var push = try await phone.mentioned()
      let others = try await phone.client.opened().run { try Set(Cbor(decoding: $0.pendingLeaves()).array(0).map { try $0.array(5)[2].bytes(16) }) }
      #expect(others.count > 1)
      await phone.client.disconnect()
      phone.web.begin { _ in nil }
      let (_, report) = await phone.wakes(push)
      #expect(report.outcome == "mention")
      #expect(Set(phone.web.users()) == [push.sender.hex])
      push.sender = try #require(others.first { $0 != push.sender })
      let (other, _) = await phone.wakes(push)
      #expect(other == .generic(reason: "E_OTHER_SENDER"))
    }

    /// The phone has an older list of the sender's, by which the message is good. That is not enough: the device may be revoked since.
    @Test(arguments: [DillaError(.instance, "E_INTERNAL", status: 503), DillaError(.network), .decode])
    func withoutTheSendersListNothingIsAnnounced(fault: DillaError) async throws {
      let phone = try await Phone.online()
      let push = try await phone.mentioned()
      let sender = push.sender.hex
      phone.web.begin { $0 == sender ? fault : nil }
      let (outcome, _) = await phone.wakes(push)
      phone.web.begin { _ in nil }
      #expect(outcome == .generic(reason: fault.code))
      // The message is in the store since, and is announced once the list was read.
      let (_, second) = await phone.wakes(push)
      #expect(second.outcome == "mention")
    }

    /// What the wake stores of others stays, so their lists are read as well, and nobody else's.
    @Test func theListsOfWhoeverWroteAreRead() async throws {
      let phone = try await Phone.online()
      await phone.client.disconnect()
      try await World.peer("send", ["n": 1, "other": true])
      let push = try await phone.mentioned()
      phone.web.begin { _ in nil }
      let (_, report) = await phone.wakes(push)
      #expect(report.outcome == "mention")
      let asked = Set(phone.web.users())
      let rows = try await phone.client.timeline(of: push.channel, limit: 2)
      #expect(rows.count == 2 && asked.count == 2)
      #expect(asked == Set(rows.compactMap { $0.senderUser?.hex }))

      // Without the other's list the mention still stands.
      try await phone.client.connect()
      await phone.client.disconnect()
      try await World.peer("send", ["n": 1, "other": true])
      let next = try await phone.mentioned()
      let sender = next.sender.hex
      phone.web.begin { $0 == sender ? nil : DillaError(.instance, "E_INTERNAL", status: 503) }
      let (_, without) = await phone.wakes(next)
      phone.web.begin { _ in nil }
      #expect(without.outcome == "mention")
    }

    @Test func anExpiredSessionIsRenewedOnce() async throws {
      let phone = try await Phone.online()
      let push = try await phone.mentioned()
      try await phone.client.opened().run {
        try $0.sessionStore(token: String(repeating: "x", count: 43), expires: 4_000_000_000, idleExpires: 4_000_000_000)
      }
      await phone.client.disconnect()
      let before = phone.wire.connections
      let (_, report) = await phone.wakes(push)
      #expect(report.outcome == "mention")
      #expect(report.sessionMs > 0)
      #expect(phone.wire.connections == before + 2)
      let (_, second) = await phone.wakes(push)
      #expect(second.outcome == "mention" && second.sessionMs == 0)
    }

    @Test func aHeldLockGivesTheGenericText() async throws {
      let phone = try await Phone.online()
      let push = try await phone.mentioned()
      _ = try await phone.client.opened()
      phone.wire.forget()
      let (outcome, report) = await phone.wakes(push)
      #expect(outcome == .generic(reason: "E_STORE_LOCKED"))
      // It waited for the app, and not for longer than it may.
      #expect((100...200).contains(report.lockMs))
      #expect(phone.wire.lines().isEmpty)
      // The message is there for the app.
      try await phone.client.connect()
      try await phone.agrees()
    }

    @Test func twoWakesInOneProcessQueue() async throws {
      let phone = try await Phone.online()
      let push = try await phone.mentioned()
      // Longer than a wake waits for the lock.
      phone.wire.rule {
        if case .answer(let line, _) = $0, line.contains("/messages?") { try? await Task.sleep(for: .milliseconds(600)) }
        return .pass
      }
      async let first = phone.wakes(push)
      async let second = phone.wakes(push)
      let reports = await [first.1, second.1]
      #expect(reports.map(\.outcome) == ["mention", "mention"])
      #expect(reports.allSatisfy { $0.lockMs < 100 })
    }

    @Test func aDeadlineStopsBetweenTwoCoreCalls() async throws {
      let phone = try await Phone.online()
      let push = try await phone.mentioned()
      let group = try await phone.client.opened().run { try #require($0.groups().group(of: push.channel)) }
      await phone.client.disconnect()
      phone.wire.rule {
        if case .answer(let line, _) = $0, line.contains("/messages?") { try? await Task.sleep(for: .seconds(4)) }
        return .pass
      }
      let (outcome, report) = await phone.wakes(push, within: .seconds(2))
      #expect(outcome == .generic(reason: "E_DEADLINE"))
      #expect((2_000..<3_500).contains(report.totalMs))
      phone.wire.rule { _ in .pass }
      // The store is free, and as it was.
      let after = try await phone.client.opened().run { try #require($0.groups().group(of: push.channel)) }
      #expect(after.nextSeq == group.nextSeq)
      // The core itself begins nothing after the deadline either, and still closes.
      let core = try await phone.client.opened()
      await core.stop(at: .now)
      await #expect(throws: DillaError(code: "E_DEADLINE")) { try await core.run { try $0.groups().count } }
      await phone.client.disconnect()
      try await phone.client.connect()
      try await phone.agrees()
    }
  }

  /// After `WakeTests`, since a suite of the same parent comes in the order of the files: from here on the phone is a new one that has
  /// nothing of what was before, and its first join goes wrong.
  @Suite struct Erased {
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
}

extension Phone {
  /// Closes the app, and answers the push for a message that names everybody.
  fileprivate func mentioned() async throws -> PushRecord {
    let channel = try #require(await client.storedChannels().first)
    let me = try await client.opened().run { try $0.identity().userId }
    let desktop = try #require(await client.timeline(of: channel, limit: 200).compactMap(\.senderUser).last { $0 != me })
    await client.disconnect()
    try await World.peer("send", ["mention": true])
    let entries = try #require(await World.peer("ledger")["entries"] as? [[Any]])
    let seq = try #require(entries.last?.first as? NSNumber).uint64Value
    return PushRecord(kind: .channel, channel: channel, server: Data(count: 16), sender: desktop, position: seq)
  }

  fileprivate func wakes(_ push: PushRecord, within deadline: Duration = .seconds(20)) async -> (WakeOutcome, WakeReport) {
    let (server, web, wire, keys) = (try? World.sync.secret("server"), web, wire, keys)
    let data = URL(fileURLWithPath: store).deletingLastPathComponent()
    return await Wake.run(
      push: push,
      client: {
        guard let url = server.flatMap(URL.init) else { throw DillaError(code: "E_TEST") }
        return DillaClient(
          server: url, data: data, keys: keys, role: .notification, allowLoopback: true, exchange: { try await web.exchange($0, $1) },
          socket: { wire.open($0) })
      }, deadline: deadline)
  }
}
