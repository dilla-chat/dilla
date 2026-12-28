// area: none
// What a push may do before iOS ends it: the text of a notification, without the app. No area of the projection has it.
import Foundation
import Synchronization
import m0_core_ffi

public enum PushKind: String, Codable, Sendable { case directMessage = "dm", channel }

/// What the test push says, in clear and with throwaway ids: where a message is, and not what it says.
public struct PushRecord: Codable, Sendable {
  public var kind: PushKind
  public var channel: Data
  /// The server of a channel. A direct message has none.
  public var server: Data?
  public var sender: Data
  /// The message's seq in the channel's group.
  public var position: UInt64

  public init(kind: PushKind, channel: Data, server: Data?, sender: Data, position: UInt64) {
    (self.kind, self.channel, self.server, self.sender, self.position) = (kind, channel, server, sender, position)
  }
}

public enum WakeOutcome: Sendable, Equatable {
  /// Who wrote and where, which the push says already.
  case text(kind: PushKind)
  /// The message is there and is for this person, found so many milliseconds after the push.
  case mention(ms: Int)
  /// The words that say nothing, and a code for why. The message waits for the app.
  case generic(reason: String)
}

/// Where the time went, in milliseconds. `totalMs` is more than the sum: it has the waiting for another wake, and the closing.
public struct WakeReport: Codable, Sendable {
  /// `text`, `mention`, or the code of a generic text.
  public var outcome = ""
  /// Waiting for the store's lock, opening the store, the session that was refused and its renewal, the feed of removals, and the
  /// rest: connecting, the group's messages and changes, and the lists of whoever is new in it and of the sender.
  public var totalMs = 0, lockMs = 0, openMs = 0, sessionMs = 0, feedMs = 0, readMs = 0
  /// Over the gateway and over HTTP.
  public var requests = 0
  /// The most memory this process ever had: resident on Linux, the footprint iOS counts on a phone.
  public var peakBytes: UInt64 = 0
}

/// One push, from its arrival to the words on the screen. Nothing of it changes the store but what the core does in one transaction
/// each, so it can end between any two calls.
public struct Wake {
  /// How long the app may still hold the store. Then this wake says something general: the message is there when the app is.
  static let lockWait = Duration.milliseconds(200)
  private static let turns = Turns()

  /// `client` makes a client on the app's own store, with the role `.notification`. It is not asked for a direct message.
  public static func run(push: PushRecord, client: @Sendable () throws -> DillaClient, deadline: Duration) async -> (WakeOutcome, WakeReport) {
    let began = ContinuousClock.now
    var report = WakeReport()
    var outcome = WakeOutcome.text(kind: push.kind)
    if push.kind != .directMessage {
      do {
        let end = began + deadline
        let turn = try await turns.take(until: end)
        do {
          try await client().look(for: push, until: end, &report)
          outcome = .mention(ms: (ContinuousClock.now - began).ms)
        } catch {
          outcome = .generic(reason: (error as? DillaError)?.code ?? "E_OTHER")
        }
        await turns.leave(turn)
      } catch {
        outcome = .generic(reason: (error as? DillaError)?.code ?? "E_OTHER")
      }
    }
    switch outcome {
    case .text: report.outcome = "text"
    case .mention: report.outcome = "mention"
    case .generic(let reason): report.outcome = reason
    }
    (report.totalMs, report.peakBytes) = ((ContinuousClock.now - began).ms, Memory.peak())
    return (outcome, report)
  }
}

/// The wakes of one process, one after another in their order: a store is open once.
private actor Turns {
  private var waiting: [UInt64] = []
  private var last: UInt64 = 0

  func take(until end: ContinuousClock.Instant) async throws -> UInt64 {
    last += 1
    let mine = last
    waiting.append(mine)
    while waiting.first != mine {
      guard ContinuousClock.now < end else {
        leave(mine)
        throw DillaError(.deadline)
      }
      try? await Task.sleep(for: .milliseconds(5))
    }
    return mine
  }

  func leave(_ turn: UInt64) { waiting.removeAll { $0 == turn } }
}

extension DillaClient {
  /// Returns when the message is in the store, still stands, and is for this person. The store is closed again then.
  fileprivate func look(for push: PushRecord, until end: ContinuousClock.Instant, _ report: inout WakeReport) async throws {
    let start = ContinuousClock.now
    var opening = start
    let core: CoreActor
    while true {
      opening = .now
      do {
        core = try await opened(create: false)
        break
      } catch let error as DillaError where error == DillaError(.core, "E_STORE_LOCKED") {
        report.lockMs = (ContinuousClock.now - start).ms
        guard ContinuousClock.now + .milliseconds(5) < min(start + Wake.lockWait, end) else { throw error }
        try await Task.sleep(for: .milliseconds(5))
      }
    }
    report.lockMs = (opening - start).ms
    report.openMs = (ContinuousClock.now - opening).ms

    // From here on nothing new is asked of the core or of the server once the time is over. What the core is at it finishes.
    await core.stop(at: end)
    let working = Task { try await self.look(at: push, core) }
    let late = Task {
      try await Task.sleep(until: end, clock: .continuous)
      working.cancel()
      await self.halt()
    }
    let reading = ContinuousClock.now
    let found = await working.result
    late.cancel()
    let (all, spent) = (ContinuousClock.now - reading, await spent())
    (report.sessionMs, report.feedMs, report.requests) = (spent.session.ms, spent.feed.ms, spent.requests)
    report.readMs = (all - spent.session - spent.feed).ms
    let isOver = ContinuousClock.now >= end
    await halt()
    await disconnect()
    if case .failure = found, isOver { throw DillaError(.deadline) }
    try found.get()
  }

  private func look(at push: PushRecord, _ core: CoreActor) async throws {
    // The push names a channel. Its group is the one the store has for it, as everywhere.
    guard let group = try await core.run({ try $0.groups().group(of: push.channel) }) else { throw DillaError(.unknownChannel) }
    try await read(group.groupId, for: push.sender, core)
    // The removals are read, or this throws.
    let rows = try await engine?.timeline(group.groupId, before: push.position &+ 1, limit: 1) ?? []
    guard let row = rows.last, row.seq == push.position else { throw DillaError(code: "E_NO_MESSAGE") }
    guard row.status == 0 else { throw DillaError(code: row.status == 2 ? "E_MESSAGE_DELETED" : "E_MESSAGE_UNREADABLE") }
    // The server says who wrote, and theirs is the list that was read.
    guard row.senderUser == push.sender else { throw DillaError(code: "E_OTHER_SENDER") }
    guard row.mention != 0 else { throw DillaError(code: "E_NO_MENTION") }
  }
}

extension Duration {
  var ms: Int { Int(components.seconds) * 1_000 + Int(components.attoseconds / 1_000_000_000_000_000) }
}

public enum Memory {
  /// The most this process ever used, in bytes. 0 when the system does not say.
  public static func peak() -> UInt64 {
    #if canImport(Darwin)
      var info = task_vm_info_data_t()
      var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
      let result = withUnsafeMutablePointer(to: &info) {
        $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count) }
      }
      return result == KERN_SUCCESS ? UInt64(max(info.ledger_phys_footprint_peak, 0)) : 0
    #else
      guard let status = try? String(contentsOfFile: "/proc/self/status", encoding: .utf8) else { return 0 }
      let line = status.split(separator: "\n").first { $0.hasPrefix("VmHWM:") }
      return (line?.split(whereSeparator: \.isWhitespace).dropFirst().first.flatMap { UInt64($0) } ?? 0) * 1024
    #endif
  }
}
