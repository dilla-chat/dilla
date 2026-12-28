// area: trust: device lists and blocked sends
import Foundation
import Synchronization
import m0_core_ffi

/// Whose devices are in a group, and whether their accounts vouch for them (protocol/03 § Device lists). The server only
/// hands over signed lists, and the core judges them. A message of a device whose list was not read yet stays held in the core.
struct Trust: Sendable {
  let core: CoreActor
  let http: Http
  let requests = Requests()

  /// What a server may make a client read for one account.
  private enum Most {
    static let versions = 1024
    static let bytes = 4 << 20
    static let page = 64
  }

  /// The core's verdicts that say a device is off its account's list, or not the one it was.
  static let verdicts: Set<String> = ["E_DEVICE_UNLISTED", "E_DEVICE_REVOKED", "E_CREDENTIAL", "E_TIER_MISMATCH"]

  static let stale = DillaError(.listStale)
  /// Errors of the core's that are no word about a list.
  private static let ofTheStore: Set<String> = ["E_CORE_STORAGE", "E_CORE_RELOAD", "E_CORE_SHUT"]

  private func get(_ path: String, _ token: String, ok: Set<Int> = [200]) async throws -> (status: Int, body: Data) {
    try await requests.run { try await http.call("GET", path, token: token, ok: ok) }
  }

  // MARK: this account's own list

  /// Takes over a newer list of this account's from the server, a page at a time, after the core checked every signature and
  /// that each version stands on the one before. Answers whether this phone is still on it.
  func adoptOwnList(_ user: Data) async throws -> Bool {
    let token = try await token()
    let me = try await core.run { try $0.identity().deviceId }
    let own = try await Cbor(decoding: core.run { try $0.ownDeviceList() }).array(3)
    var version = try own[0].uint()
    var listed = try own[2].array(0).contains {
      let device = try $0.array(5)
      return try device[0].bytes(16) == me && device[4] == .null
    }
    guard let head = try await head(user, token) else { return listed }
    while try version < head[0].uint() {
      let page = try await get("/v1/users/\(user.hex)/device-list?after=\(version)", token).body
      let status = try await Cbor(decoding: core.run { try $0.ownDeviceListUpdate(historyBody: page) }).array(2)
      let now = try status[0].uint()
      guard now > version else { throw Trust.stale }
      version = now
      listed = try status[1].uint() != 0
    }
    return listed
  }

  // MARK: the lists of others

  /// The newest list the server has of an account: `[version, list, signature, hash of the one before, attestation?, keys?]`.
  private func head(_ user: Data, _ token: String) async throws -> [Cbor]? {
    let answer = try await get("/v1/users/\(user.hex)/device-list", token, ok: [200, 404])
    guard answer.status == 200 else { return nil }
    let head = try Cbor(decoding: answer.body).array(4)
    _ = try (head[0].uint(), head[1].bytes(), head[2].bytes(64), head[3].bytes(32))
    return head
  }

  /// The newest list, and the signed versions from `cached` (0: the first) up to it, with none left out. When a new one
  /// appears meanwhile, all of it is read once more.
  private func history(_ user: Data, from cached: UInt64) async throws -> (head: [Cbor], rows: [Cbor]) {
    let token = try await token()
    for _ in 0..<2 {
      guard let head = try await head(user, token) else { throw Trust.stale }
      let (newest, last) = try (head[0].uint(), Cbor.array(Array(head.prefix(4))))
      guard newest >= cached, newest - cached <= Most.versions else { throw Trust.stale }
      var (rows, bytes) = ([Cbor](), 0)
      var after = cached > 0 ? cached - 1 : 0
      if newest == cached {
        (rows, after) = ([last], newest)
      }
      while after < newest {
        let page = try await get("/v1/users/\(user.hex)/device-list?after=\(after)", token).body
        let got = try Cbor(decoding: page).array(1)
        bytes += page.count
        guard got.count <= Most.page, bytes <= Most.bytes else { throw Trust.stale }
        for row in got where after < newest {
          let parts = try row.array(4)
          guard parts.count == 4, try parts[0].uint() == after + 1 else { throw Trust.stale }
          rows.append(row)
          after += 1
        }
      }
      guard rows.last == last else { throw Trust.stale }
      if try await self.head(user, token) == head { return (head, rows) }
    }
    throw Trust.stale
  }

  // MARK: who is in a group

  /// One device in one group, as the core knows it now. When something about it changes it is another one of these.
  struct Leaf: Hashable {
    let group: Data
    let index: UInt32
    let user: Data
    /// The version of the user's list the core has, 0 for none.
    let cached: UInt64
    let reason: String
  }

  /// Every device the core asks a list for, in all groups.
  private func pending() async throws -> [Leaf] {
    try await Cbor(decoding: core.run { try $0.pendingLeaves() }).array(0).map {
      let parts = try $0.array(5)
      return try Leaf(
        group: parts[0].bytes(16), index: UInt32(clamping: parts[1].uint()), user: parts[2].bytes(16), cached: parts[3].uint(),
        reason: parts[4].text())
    }
  }

  /// Reads the list of every account the core asks about in `group`, but for the devices in `known`, and lets go the messages
  /// that waited for one. Answers what was judged, and by account what is left to try again and why. What is wrong with one account's
  /// list costs that account only. When the network gives no answer to one, the others are not asked for: the group waits for this.
  ///
  /// The core also names everybody whose list it has, to be read again on every connection. In a channel of 200 that is most of the
  /// time and memory of a notification, so with `again` it is done for these people only.
  func settle(_ group: Data, known: Set<Leaf>, again: Set<Data>? = nil) async throws -> (judged: Set<Leaf>, left: [Data: DillaError]) {
    let leaves = try await pending().filter {
      $0.group == group && !known.contains($0) && (again?.contains($0.user) != false || $0.reason != "ready-refresh")
    }
    var (judged, left) = (Set<Leaf>(), [Data: DillaError]())
    for (user, leaves) in Dictionary(grouping: leaves, by: \.user) {
      do {
        var (head, rows) = try await history(user, from: leaves.map(\.cached).min() ?? 0)
        await attested(user, head)
        for leaf in leaves {
          let (list, signed, now) = try (head[1].bytes(), Cbor.array(rows).encoded, now)
          do {
            let verdict = try await core.run {
              try $0.deviceListIngest(
                group: leaf.group, leafIndex: leaf.index, requestedUser: leaf.user, historyBody: signed, headList: list, now: now)
            }
            while try await core.run({ try $0.revalidatePending(group: leaf.group, leafIndex: leaf.index, limit: 256) }) == 256 {}
            judged.insert(leaf)
            // The core has this version now, and wants no older one.
            let version = try Cbor(decoding: verdict).array(1)[0].uint()
            let rest = try rows.filter { try $0.array(1)[0].uint() >= version }
            if !rest.isEmpty { rows = rest }
          } catch let error as DillaError where error.origin == .core {
            left[user] = error  // This device stays blocked, and says nothing about the account's others.
          }
        }
      } catch let error as DillaError where error != DillaError(.core, "E_CORE_SHUT") {
        left[user] = error
        if error == DillaError(.network) || error == DillaError(.timeout) { break }
      }
    }
    return (judged, left)
  }

  /// What the account's head says it is, a person's or a Bot's. Without it, or with a wrong one, the core does without.
  private func attested(_ user: Data, _ head: [Cbor]) async {
    guard head.count > 4, let attestation = try? head[4].bytes() else { return }
    try? await core.run { try $0.accountKindIngest(userId: user, attestation: attestation) }
  }

  /// Before a commit: the lists of the accounts whose devices `proposals` add. A device that is not on its list is left out by the
  /// core when it builds the commit.
  func judgeAdds(_ group: Data, _ proposals: Data) async throws {
    let adds = try await Cbor(decoding: core.run { try $0.proposedAdds(group: group, proposalsBody: proposals) }).array(0)
    for add in adds {
      let parts = try add.array(3)
      let (index, user) = try (parts[0].uint(), parts[1].bytes(16))
      let (head, rows) = try await history(user, from: parts[2].uint())
      await attested(user, head)
      let (list, signed, now) = try (head[1].bytes(), Cbor.array(rows).encoded, now)
      do {
        _ = try await core.run {
          try $0.deviceListIngestAdd(
            group: group, proposalsBody: proposals, index: index, requestedUser: user, historyBody: signed, headList: list, now: now)
        }
      } catch let error as DillaError where error.origin == .core && Trust.verdicts.contains(error.code) {}
    }
  }

  /// Before a page of the removal feed: the lists of those who removed something. They may have left the group since.
  ///
  /// No entry may stop the feed for good, since that closes the channel. What the core cannot check it hides, and no more, and it never
  /// looks at an entry again. So this throws while a list may still come: when nobody answered, or not now, about a moderator the core
  /// knows, and when one who is in the group is not among `judged`. With `isOver` it waits for nothing. A list that came and is of no
  /// use, and a refusal for good, change nothing: the core judges by the list it has.
  func judgeRemovers(_ group: Data, _ entries: [RemovalEntry], judged: Set<Leaf>, isOver: Bool) async throws {
    var byActor: [Data: [RemovalEntry]] = [:]
    for entry in entries {
      let proof = try Cbor(decoding: entry.proof).array(8)
      guard try proof[5].bytes(16) == group else { throw DillaError.decode }
      try byActor[proof[2].bytes(16), default: []].append(entry)
    }
    for (actor, entries) in byActor {
      // An entry with a fault of its own says nothing about the moderator's others.
      var known: (entry: RemovalEntry, version: UInt64)?
      for entry in entries where known == nil {
        do {
          known = try await (entry, core.run { try $0.removalActorHistoryVersion(group: group, entry: entry) })
        } catch let error as DillaError where error == DillaError(.core, "E_CORE_INPUT") {}
      }
      guard let known else {
        let comes = try await pending().contains { $0.group == group && $0.user == actor && !judged.contains($0) }
        guard !comes || isOver else { throw Trust.stale }
        continue
      }
      do {
        let (head, rows) = try await history(actor, from: known.version)
        await attested(actor, head)
        let (list, signed) = try (head[1].bytes(), Cbor.array(rows).encoded)
        _ = try await core.run {
          try $0.refreshRemovalActorHistory(group: group, entry: known.entry, historyBody: signed, headList: list)
        }
      } catch let error as DillaError {
        let status = error.status ?? 0
        let isUnanswered = status >= 500 || [401, 425, 429].contains(status) || [DillaError(.network), DillaError(.timeout)].contains(error)
        let isUseless =
          error.origin == .core
          ? !Trust.ofTheStore.contains(error.code)
          : (error.status != nil && !isUnanswered) || [.decode, Trust.stale, DillaError(.tooLarge)].contains(error)
        guard isUseless || (isUnanswered && isOver) else { throw error }
      }
    }
  }

  /// The session's token as it is now: it may have been renewed since the connection was made.
  private func token() async throws -> String {
    guard let session = try await core.run({ try $0.session() }) else { throw DillaError(.notSignedIn) }
    return try session.token.reveal()
  }

  private var now: UInt64 { UInt64(Date().timeIntervalSince1970) }
}

/// The requests over HTTP that belong to a connection, whoever asked for them. They end with it: the task of a caller who sends is not
/// the client's to cancel, and what it waits for would keep the store open.
final class Requests: Sendable {
  typealias Answer = (status: Int, body: Data)
  private let state = Mutex<(isOver: Bool, count: UInt64, running: [UInt64: Task<Answer, any Error>])>((false, 0, [:]))

  func run(_ request: @escaping @Sendable () async throws -> Answer) async throws -> Answer {
    let (number, task) = try state.withLock { state in
      guard !state.isOver else { throw DillaError(.network) }
      state.count += 1
      let task = Task { try await request() }
      state.running[state.count] = task
      return (state.count, task)
    }
    defer { state.withLock { $0.running[number] = nil } }
    do {
      return try await withTaskCancellationHandler { try await task.value } onCancel: { task.cancel() }
    } catch is CancellationError where !Task.isCancelled {
      throw DillaError(.network)
    }
  }

  /// `E_NETWORK` for whoever waits, and for whoever asks after this.
  func end() {
    state.withLock { state in
      state.isOver = true
      state.running.values.forEach { $0.cancel() }
    }
  }
}
