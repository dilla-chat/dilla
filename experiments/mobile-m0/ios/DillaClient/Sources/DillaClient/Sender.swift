// area: catching up, joining, repair and sending text
import Foundation
import m0_core_ffi

/// Sending. The core's outbox holds every message until the server has it, across connections and restarts; this empties it, one
/// message at a time in a group.
extension SyncEngine {
  private struct Waiting {
    let id: Data
    /// 0 to be sent, 1 on its way: sent once, and not answered; 2 given up.
    let state: UInt64
    /// Why it was given up.
    let error: String
  }

  /// Answers when the server has the message, however many connections that takes. `DillaClient.send` says what the errors mean.
  func send(_ text: String, to group: Data) async throws {
    let request = Cbor.array([.uint(0), .null, .text(text), .array([]), .null]).encoded
    let id = try await lane(group) { try await self.prepare(group, request) }
    // From here on the store has it, whatever else goes wrong.
    let refusal: String?
    do {
      refusal = try await deliver(id, group)
    } catch is DillaError {
      throw DillaError(revoked ? .revoked : .queued)
    }
    if let refusal { throw DillaError(code: "E_NOT_SENT_" + refusal.trimmingPrefix("E_")) }
  }

  /// Tries until the server has it, or refused it: then this answers why.
  private func deliver(_ id: Data, _ group: Data) async throws -> String? {
    var pause = 100
    while true {
      try await connected()
      var wait = Duration.zero
      do {
        try await lane(group) { try await self.drain(group) }
      } catch let error as DillaError where error.status == 429 {
        wait = .milliseconds(min(error.retryAfterMs ?? 1_000, 60_000))
      } catch let error as DillaError where error.origin != .core {
        // Everything from here on starts at the store again.
        pause = min(pause * 2, 30_000)
        wait = .milliseconds(pause)
      }
      guard let left = try await outbox(group).first(where: { $0.id == id }) else { return nil }
      if left.state == 2 { return left.error }
      try await Task.sleep(for: wait)
    }
  }

  private func prepare(_ group: Data, _ request: Data) async throws -> Data {
    let now = UInt64(Date().timeIntervalSince1970)
    let prepare: @Sendable (M0Core) throws -> Data = { try $0.sendPrepare(group: group, request: request, now: now) }
    let answer: Data
    do {
      answer = try await core.run(prepare)
    } catch let error as DillaError where error.origin == .core && Trust.verdicts.contains(error.code) {
      try await judgeAgain(group)
      answer = try await core.run(prepare)
    }
    return try Cbor(decoding: answer).array(1)[0].bytes(16)
  }

  private func outbox(_ group: Data) async throws -> [Waiting] {
    try await Cbor(decoding: core.run { try $0.outbox(group: group) }).array(0).map {
      let parts = try $0.array(8)
      return try Waiting(id: parts[0].bytes(16), state: parts[1].uint(), error: parts[2].text())
    }
  }

  /// Sends what the outbox holds, in its order. In the group's lane.
  func drain(_ group: Data) async throws {
    var tries: [Data: Int] = [:]
    var judgedAgain = false
    var rejoined = Set<Data>()
    while let next = try await outbox(group).first(where: { $0.state != 2 }) {
      let id = next.id
      // Out of the group nothing can be sent. That is no fault of the message's: it waits until the phone is back in.
      if try await row(group)?.state != 2 { try await upToDate(group) }
      tries[id, default: 0] += 1
      if next.state == 1 {
        // Its answer was lost, so nobody knows whether the server has it. The group says it: catching up takes this phone's own
        // message out of the outbox. The server may still be at work on it, hence a second look, and only then it is sent again.
        try await upToDate(group)
        guard try await isOnItsWay(id, group) else { continue }
        try await Task.sleep(for: secondLook)
        try await upToDate(group)
        guard try await isOnItsWay(id, group) else { continue }
        try await core.run { try $0.sendRequeue(msgId: id) }
      }
      guard tries[id, default: 0] <= 8 else {
        try await giveUp(id, "E_TOO_MANY_TRIES", group)
        continue
      }

      let body: Data
      do {
        body = try await Cbor(decoding: core.run { try $0.sendEncrypt(msgId: id) }).array(2)[1].bytes()
      } catch let error as DillaError where error.origin == .core {
        if error.code == "E_CORE_SHUT" { throw error }
        if error.code == "E_CORE_STATE", let row = try await row(group), row.proposalsPending > 0 || row.pendingCommit > 0 {
          try await commit(group)  // The group has to change before anybody may write in it.
        } else if Trust.verdicts.contains(error.code), !judgedAgain {
          judgedAgain = true
          try await judgeAgain(group)
        } else {
          try await giveUp(id, error.code, group)
        }
        continue
      }

      do {
        // The same bytes are the same message to the server, and only they are.
        let key = try id + shortHash(bytes: body)
        let answer = try await ask("POST", "/v1/groups/\(group.hex)/message", body, key: key, patient: false)
        do {
          try await core.run { _ = try $0.sendConfirm(msgId: id, response: answer) }
        } catch let error as DillaError where error.origin == .core && error.code != "E_CORE_SHUT" {
          try await upToDate(group)
        }
        shown(group)
      } catch let error as DillaError where error.origin == .instance {
        if error.code == "E_LEAF_NOT_CURRENT", !rejoined.insert(id).inserted {
          try await giveUp(id, error.code, group)  // Each rejoin is a commit that everybody in the group has to take.
        } else {
          try await refused(id, group, error)
        }
      }
    }
  }

  private func isOnItsWay(_ id: Data, _ group: Data) async throws -> Bool {
    try await outbox(group).contains { $0.id == id && $0.state == 1 }
  }

  /// The server's answer to a message it did not take. What goes back into the outbox is sealed anew when its turn comes. What is
  /// thrown ends this turn: whoever began it tries again, more and more seldom, and other groups go on meanwhile.
  private func refused(_ id: Data, _ group: Data, _ error: DillaError) async throws {
    func again() async throws { try await core.run { try $0.sendRequeue(msgId: id) } }
    switch error.status ?? 0 {
    case 422 where error.rule == "epoch":
      try await upToDate(group)
      if try await isOnItsWay(id, group) { try await again() }
    case 425:
      try await again()
      try await commit(group)
      try await Task.sleep(for: .milliseconds(500))
    case 403 where error.code == "E_LEAF_NOT_CURRENT":
      try await again()
      try await rejoin(group)
    case 401, 429:
      try await again()
      throw error
    // As a lost answer, and no fault of the message's: a full disk is mended some day, and until then it waits.
    case 500...: throw error
    default: try await giveUp(id, error.code, group)
    }
  }

  private func giveUp(_ id: Data, _ code: String, _ group: Data) async throws {
    try await core.run { try $0.sendFail(msgId: id, error: code) }
    shown(group)
  }
}
