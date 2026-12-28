// area: catching up, joining, repair and sending text
import Foundation
import m0_core_ffi

/// Keeps the groups of the channels up to date over one connection at a time. The core decides and keeps everything; this asks the
/// server for what comes next, hands it over in order, and starts again from the store whenever something does not fit.
///
/// One rule carries most of it: a group's `nextSeq` in the store is the only place that says how far this phone is. A frame below it
/// is old, a frame above it is a gap, and a connection that ends at any moment is made up for by asking from there.
actor SyncEngine {
  struct Channel: Sendable {
    let id: Data
    let group: Data
    let community: Data
    let policy: UInt64
  }

  /// The most rows the server gives at once (protocol/09): messages, twice as many handshakes, and removals.
  static let mostRows = 256, mostRemovals = 250
  /// How often in a row a group waits for the list of somebody who removed something, 14 s in all.
  static let patience = 3

  let core: CoreActor
  private let rows: Int
  private let trust: Trust
  /// The groups whose rows or whose people changed. For the screens: read again.
  nonisolated let changes: AsyncStream<Data>
  private let changed: AsyncStream<Data>.Continuation

  private(set) var gateway: Gateway?
  private(set) var servers: [ServerRow] = []
  /// By group.
  private(set) var channels: [Data: Channel] = [:]
  private let unread: Unread
  /// How often in a row a group could not be brought up to date.
  private var failures: [Data: Int] = [:]
  /// How often in a row somebody's list could not be read or did not vouch for them.
  private var doubts: [Data: Int] = [:]
  private var judged: Set<Trust.Leaf> = []
  /// For a notification: whose list could not be read or did not vouch for them, and why.
  private var unvouched: [Data: DillaError] = [:]
  /// Everybody whose list the core has is read again, or for a notification, which has no time for that, only these.
  private var authors: Set<Data>?
  /// The epoch whose people were judged.
  private var peopled: [Data: UInt64] = [:]
  private var lanes: [Data: [(turn: UInt64, begin: CheckedContinuation<Void, any Error>)]] = [:]
  private var turns: UInt64 = 0
  private var timers: [String: Task<Void, Never>] = [:]
  /// A connection stands and everything was asked for once.
  private var isLive = false
  /// The server put this phone off the account.
  private(set) var revoked = false

  /// Nothing more is begun.
  private var resting = false
  /// How long after a lost answer the server may still be at work on a message.
  private(set) var secondLook = Duration.seconds(5)
  func look(after wait: Duration) { secondLook = wait }

  /// For the report of a wake: what reading the removals took, and the requests of connections that were let go.
  private(set) var feedTime = Duration.zero
  private var askedBefore: UInt64 = 0
  func asked() async -> UInt64 { await askedBefore + (gateway?.asked ?? 0) }

  init(core: CoreActor, http: Http, unread: Unread, rows: Int) {
    self.rows = rows
    self.unread = unread
    self.core = core
    self.trust = Trust(core: core, http: http)
    (changes, changed) = AsyncStream.makeStream(bufferingPolicy: .bufferingNewest(256))
  }

  // MARK: a connection

  /// Reads what there is and brings every group up to date. A group that cannot be is tried again later, and does not keep the
  /// others waiting. Throws when the connection ends or the phone is no longer the account's.
  func begin(_ gateway: Gateway) async throws {
    try await take(gateway)
    (judged, peopled) = ([], [:])
    do {
      try await checkOwnList()
      try await loadServers()
    } catch {
      await gateway.close()  // Nobody will follow it.
      throw error
    }
    for group in channels.keys { await tend(group) }
    if let ended = await gateway.ended { throw ended }
    isLive = !resting
  }

  private func take(_ gateway: Gateway) async throws {
    if resting { await gateway.close() }
    guard !resting else { throw DillaError(.notConnected) }
    (self.gateway, isLive) = (gateway, false)
    Task { for await _ in gateway.deletions { await self.deletedAtOnce() } }
  }

  /// The store can take a deletion of what it has at any time, and once it has it no end of the program can undo that. The group stays
  /// closed until its turn, and a screen that shows it is told.
  private func deletedAtOnce() async {
    for group in unread.deletedIn() {
      changed.yield(group)
      try? await delete(group)
    }
  }

  /// Waits until a connection has caught up. Throws when none will come.
  func connected() async throws {
    while !isLive {
      guard !resting, !revoked else { throw DillaError(revoked ? .revoked : .notConnected) }
      try await Task.sleep(for: .milliseconds(50))
    }
  }

  /// Takes frames until the connection ends.
  func follow(_ gateway: Gateway) async {
    for await frame in gateway.frames {
      if frame.op == Frame.Op.communityChanged {
        later("servers", .milliseconds(200)) { await self.serversChanged() }
      } else if frame.op == Frame.Op.accountChanged {
        later("account", .zero) { try? await self.checkOwnList() }
      } else if let group = frame.group, channels[group] != nil || frame.op == Frame.Op.deleted {
        do { try await took(frame, group) } catch { await tend(group) }
      }
      if await gateway.hasMissed() {
        try? await checkOwnList()
        await serversChanged()
        for group in channels.keys { await tend(group) }
      }
    }
    if self.gateway === gateway { (self.gateway, isLive) = (nil, false) }
  }

  /// Only for `group`, and nothing after it.
  func bringUpToDate(_ group: Data, _ gateway: Gateway) async throws {
    try await take(gateway)
    try await loadServers()
    guard channels[group] != nil else { throw DillaError(.unknownChannel) }
    try await lane(group) { try await self.upToDate(group) }
  }

  /// The same, for a message of `sender`'s that is to be announced. It reads the lists of those who wrote what this stores, and throws
  /// when it could not read the sender's: by an older one a device may still be good that its owner revoked.
  func bringUpToDate(_ group: Data, _ gateway: Gateway, for sender: Data) async throws {
    authors = [sender]
    let from = try await row(group)?.nextSeq ?? 0
    try await bringUpToDate(group, gateway)
    if let error = unvouched[sender] { throw error }
    guard judged.contains(where: { $0.group == group && $0.user == sender }) else { throw Trust.stale }
    // The rows are stored already, and good until the core knows better. Without an answer the app asks again.
    let wrote = try await writers(group, from: from).subtracting([sender])
    guard !wrote.isEmpty else { return }
    authors = wrote
    try await lane(group) { try await self.judge(group) }
  }

  /// Who wrote or changed something at or after `from`. Not whoever reacted, and not who changed what lies further back than the page
  /// that has `from`.
  private func writers(_ group: Data, from: UInt64) async throws -> Set<Data> {
    var (writers, before) = (Set<Data>(), UInt64(0))
    while true {
      let (seq, limit) = (before, UInt32(50))
      let rows = try await core.run { try $0.timeline(group: group, beforeSeq: seq, limit: limit) }
      for row in rows where max(row.seq, row.editedSeq) >= from {
        if let user = row.senderUser { writers.insert(user) }
      }
      guard let first = rows.first?.seq, first > from, rows.count == limit else { return writers }
      before = first
    }
  }

  /// Reads the lists that are due in `group`, and answers whether anything is left to try again.
  @discardableResult private func judge(_ group: Data) async throws -> Bool {
    let (new, left) = try await trust.settle(group, known: judged, again: authors)
    judged.formUnion(new)
    if authors != nil { unvouched = left }
    return !left.isEmpty
  }

  /// Says how far this phone is and lets the connection go. What is on its way ends with an error, and the core keeps what it has.
  /// No server can make it last longer than a second: iOS ends an app that is suspended with an open store. A call of the core's that
  /// runs is waited for, however long it takes.
  func rest() async {
    (resting, isLive) = (true, false)
    // First of all, since a group may be waiting for one list after another. Whoever is still at work, also for a caller nobody can
    // stop, gets no more answers over HTTP either.
    trust.requests.end()
    for timer in timers.values { timer.cancel() }
    timers = [:]
    if let gateway {
      let telling = Task { for group in channels.keys { try? await lane(group) { try await self.tellCursor(group) } } }
      let late = Task {
        do { try await Task.sleep(for: .seconds(1)) } catch { return }
        telling.cancel()  // It may wait for a turn that does not come,
        await gateway.close()  // or for an answer.
      }
      await telling.value
      late.cancel()
      await gateway.close()
      self.gateway = nil
    }
    changed.finish()
  }

  /// Ends the connection at once and tells the server nothing: a notification has no time for more.
  func halt() async {
    (resting, isLive) = (true, false)
    for timer in timers.values { timer.cancel() }
    timers = [:]
    askedBefore = await asked()
    await gateway?.close()
    gateway = nil
    trust.requests.end()
  }

  /// After a connection: the deletions nobody got to. What the store does not take now is kept, and its group is not shown.
  func leave() async {
    for group in unread.deletedIn() { try? await delete(group) }
  }

  private func checkOwnList() async throws {
    guard let user = try await core.run({ try $0.identity().userId }) else { throw DillaError(.notSignedIn) }
    let listed: Bool
    do {
      listed = try await trust.adoptOwnList(user)
    } catch let error as DillaError where error != DillaError(.core, "E_CORE_SHUT") {
      return  // Nothing was learned. The next connection asks again.
    }
    if !listed {
      revoked = true
      await gateway?.close()
      throw DillaError(.revoked)
    }
  }

  /// Runs `body` after `wait`, unless the same is waiting already.
  func later(_ name: String, _ wait: Duration, _ body: @escaping @Sendable () async -> Void) {
    guard timers[name] == nil, !resting else { return }
    timers[name] = Task {
      do { try await Task.sleep(for: wait) } catch { return }
      timers[name] = nil
      await body()
    }
  }

  /// One at a time in a group, in the order they came. `body` must not ask for the same lane. Who is cancelled waits no longer.
  func lane<T: Sendable>(_ group: Data, _ body: @Sendable () async throws -> T) async throws -> T {
    if lanes[group] == nil {
      lanes[group] = []
    } else {
      turns += 1
      let turn = turns
      try await withTaskCancellationHandler {
        try await withCheckedThrowingContinuation { (begin: CheckedContinuation<Void, any Error>) in
          guard !Task.isCancelled else { return begin.resume(throwing: CancellationError()) }
          lanes[group]?.append((turn, begin))
        }
      } onCancel: {
        Task { await self.stopWaiting(turn, in: group) }
      }
    }
    defer {
      if lanes[group]?.isEmpty == false { lanes[group]?.removeFirst().begin.resume() } else { lanes[group] = nil }
    }
    return try await body()
  }

  private func stopWaiting(_ turn: UInt64, in group: Data) {
    guard let place = lanes[group]?.firstIndex(where: { $0.turn == turn }) else { return }  // It has its turn already.
    lanes[group]?.remove(at: place).begin.resume(throwing: CancellationError())
  }

  func ask(_ method: String, _ route: String, _ body: Data = Data(), key: Data? = nil, patient: Bool = true) async throws -> Data {
    guard let gateway else { throw DillaError(.notConnected) }
    return try await gateway.call(method, route, body, key: key, patient: patient)
  }

  // MARK: servers and channels

  private func loadServers() async throws {
    let stored = { @Sendable [core] in try await core.run { try $0.groups() } }
    let (servers, channels) = try await ServerRow.load({ try await self.ask("GET", $0) }, stored: stored)
    (self.servers, self.channels) = (servers, channels)
  }

  private func serversChanged() async {
    let before = Set(channels.keys)
    guard (try? await loadServers()) != nil else { return }
    for group in channels.keys where !before.contains(group) { await tend(group) }
    channels.keys.forEach { changed.yield($0) }
  }

  // MARK: up to date

  func row(_ group: Data) async throws -> GroupRow? {
    try await core.run { try $0.groups().first { $0.groupId == group } }
  }

  /// Whether this phone is in every channel's group and nothing is waiting to be tried again.
  func isUpToDate() async throws -> Bool {
    let active = try await core.run { try Set($0.groups().filter { $0.state == 2 }.map(\.groupId)) }
    return failures.isEmpty && channels.keys.allSatisfy { active.contains($0) && !unread.contains($0) }
  }

  /// Rows of a group from the store, the newest `limit` before `seq` (0: of all), if it may be shown.
  func timeline(_ group: Data, before seq: UInt64, limit: UInt32) async throws -> [TimelineRow] {
    try await unread.show(group) { try await core.run { try $0.timeline(group: group, beforeSeq: seq, limit: limit) } }
  }

  /// Brings a group up to date and sends what waits, now and if need be again and again, more and more seldom.
  func tend(_ group: Data) async {
    guard !resting else { return }
    do {
      try await lane(group) {
        try await self.upToDate(group)
        try await self.drain(group)
      }
      failures[group] = nil
    } catch {
      // The next connection begins with this.
      guard let gateway, await gateway.ended == nil, channels[group] != nil else { return }
      failures[group, default: 0] += 1
      later("tend " + group.hex, .seconds(min(60, 1 << min(failures[group] ?? 1, 6)))) { await self.tend(group) }
    }
  }

  /// In the group's lane, as all below.
  func upToDate(_ group: Data) async throws {
    // Once more after a rejoin: the core may have found on the way that it lost the group.
    for _ in 0..<2 {
      if try await row(group)?.state != 2 { try await join(group) }
      do {
        try await catchUp(group)
      } catch let error as DillaError where error.status == 410 {
        // What comes next was deleted: this phone was away for longer than the server keeps it.
        try await join(group)
        continue
      }
      if try await row(group)?.state == 2 { return try await settle(group) }
    }
    throw DillaError(.outOfGroup)
  }

  /// Rows from `from` on, and the seq of the last.
  private func page(_ what: String, _ group: Data, _ from: UInt64, _ limit: Int) async throws -> (raw: Data, full: Bool, last: UInt64) {
    let raw = try await ask("GET", "/v1/groups/\(group.hex)/\(what)?from=\(from)&limit=\(limit)")
    let rows = try Cbor(decoding: raw).array(0)
    guard rows.count <= limit else { throw DillaError.decode }
    return (raw, rows.count == limit, try rows.last?.array(1)[0].uint() ?? 0)
  }

  /// Messages and handshakes share one count and come over two routes, so each page says only how far the other may be applied: a
  /// message is never applied before the handshake that made its epoch.
  private func catchUp(_ group: Data) async throws {
    unread.mark([group])  // What was missed may have been a removal.
    let told = unread.deleted(group)
    var (seen, idle) = (UInt64(0), 0)
    while let row = try await row(group), row.state == 2 {
      let from = row.nextSeq
      let messages = try await page("messages", group, from, rows)
      let handshakes = try await page("handshakes", group, from, 2 * rows)
      let through = min(
        messages.full ? messages.last : max(messages.last, seen),
        handshakes.full ? handshakes.last : max(handshakes.last, messages.last))
      if through >= from {
        try await apply(group, from, handshakes.raw, messages.raw, through)
      }
      seen = handshakes.last
      if !messages.full, !handshakes.full, handshakes.last <= through {
        // The pages were asked for after the server told of these: they say it too, or there is no such message.
        return try await delete(group, lacking: told)
      }
      // Twice nothing new, and the server still says there is more.
      idle = through >= from ? 0 : idle + 1
      guard idle < 3 else { throw DillaError.decode }
    }
  }

  private func apply(_ group: Data, _ from: UInt64, _ handshakes: Data, _ messages: Data, _ through: UInt64) async throws {
    let result = try await Cbor(decoding: core.run {
      try $0.groupApply(group: group, handshakes: handshakes, messages: messages, through: through)
    }).array(6)
    guard try result[2].uint() > from || result[0].uint() != 2 else { throw DillaError.decode }
  }

  /// Has the store delete what the server deleted of the group. Of a message this phone lacks it would not remember that, so such a
  /// one is kept until a catch-up brought it, but for those in `lacking`.
  private func delete(_ group: Data, lacking: Set<UInt64> = []) async throws {
    let row = try await row(group)
    for seq in unread.deleted(group) {
      // The core has no group, or one it left for good, and changes nothing there.
      if let row, row.state < 4 {
        if seq < row.nextSeq {
          _ = try await core.run { try $0.messageDeleted(group: group, seq: seq) }
        } else if !lacking.contains(seq) {
          continue
        }
      }
      unread.taken(group, seq)
    }
  }

  /// After new rows: the people of the epoch, the removals, and only then the screens. Then what the group asks of its members.
  private func settle(_ group: Data) async throws {
    guard let row = try await row(group), row.state == 2 else { throw DillaError(.outOfGroup) }
    if peopled[group] != row.epoch {
      if try await judge(group) {
        doubts[group, default: 0] += 1
        later("trust " + group.hex, .seconds(min(300, 5 << min(doubts[group] ?? 1, 7) / 2))) { await self.settleAgain(group) }
      } else {
        doubts[group] = nil
        peopled[group] = row.epoch
      }
    }
    try await delete(group)
    try await unread.reading(group) { try await readRemovals(group) }
    changed.yield(group)
    if row.proposalsPending > 0, let gateway {
      let wait = gateway.backoff.ms + .random(in: 0...gateway.backoff.jitter)
      later("commit " + group.hex, .milliseconds(wait)) { await self.commitDue(group) }
    }
    later("cursor " + group.hex, .seconds(30)) { try? await self.lane(group) { try await self.tellCursor(group) } }
  }

  /// Nothing new came, so nothing has to be hidden for it.
  private func settleAgain(_ group: Data) async {
    do { try await lane(group) { try await self.settle(group) } } catch { await tend(group) }
  }

  /// Tells the server how far this phone is, so that it can forget the rest one day.
  private func tellCursor(_ group: Data) async throws {
    guard try await row(group)?.state == 2 else { return }
    let body = try await core.run { try $0.cursorBody(group: group) }
    guard case .array(let cursor) = try Cbor(decoding: body) else { return }  // nothing new to tell
    _ = try await ask("POST", "/v1/groups/\(group.hex)/cursor", body)
    let (seq, epoch) = try (Cbor.array(cursor).array(2)[0].uint(), cursor[1].uint())
    try await core.run { try $0.cursorAcked(group: group, lastSeq: seq, lastEpoch: epoch) }
  }

  // MARK: frames

  private func took(_ frame: Frame, _ group: Data) async throws {
    switch frame.op {
    case Frame.Op.handshake:
      let row = Cbor.array(Array(frame.payload.prefix(5)))
      try await lane(group) { try await self.arrived(group, frame[0].uint(), handshake: row) }
    case Frame.Op.message:
      let parts = frame.payload
      guard parts.count >= 6 else { throw DillaError.decode }
      // As the route gives a row: with a commitment, which a live one does not name, and a mark for a deleted one.
      let row = Cbor.array(parts[0..<4] + [.null] + parts[4..<6] + [.uint(0)] + parts.dropFirst(6).prefix(1))
      try await lane(group) { try await self.arrived(group, frame[0].uint(), message: row) }
    case Frame.Op.deleted:
      try await lane(group) { try await self.deletedSome(group) }
    case Frame.Op.commitNeeded:
      try await gateway?.post(Frame(Frame.Op.commitAck, group: group, [frame[3]]))
      // Asked for: not after the wait of one that was not.
      timers.removeValue(forKey: "commit " + group.hex)?.cancel()
      later("commit " + group.hex, .zero) { await self.commitDue(group) }
    default: break
    }
  }

  /// The gateway has noted what. If it is about a message this phone lacks, that is fetched first.
  private func deletedSome(_ group: Data) async throws {
    try await delete(group)
    guard channels[group] != nil else { return }
    if try await row(group)?.state == 2, unread.deleted(group).isEmpty { try await settle(group) } else { try await upToDate(group) }
  }

  private func arrived(_ group: Data, _ seq: UInt64, handshake: Cbor? = nil, message: Cbor? = nil) async throws {
    guard let row = try await row(group), row.state == 2 else { return try await upToDate(group) }
    if seq < row.nextSeq { return }
    guard seq == row.nextSeq else { return try await upToDate(group) }
    let (handshakes, messages) = (Cbor.array(handshake.map { [$0] } ?? []).encoded, Cbor.array(message.map { [$0] } ?? []).encoded)
    do {
      try await apply(group, seq, handshakes, messages, seq)
    } catch let error as DillaError where error.origin == .core {
      return try await upToDate(group)
    }
    guard try await self.row(group)?.state == 2 else { return try await upToDate(group) }
    try await settle(group)
  }

  /// The removals moderators signed (protocol/09, `…/moderation/removals`), from the last one this phone has.
  private func readRemovals(_ group: Data) async throws {
    let began = ContinuousClock.now
    defer { feedTime += ContinuousClock.now - began }
    var after = try await core.run { try $0.ingestRemovals(group: group, entries: []) }
    for _ in 0..<8 {
      let raw = try await ask("GET", "/v1/groups/\(group.hex)/moderation/removals?after=\(after)&limit=\(SyncEngine.mostRemovals)")
      let answer = try Cbor(decoding: raw).array(2)
      let entries = try answer[0].array(0).map {
        let row = try $0.array(4)
        return try RemovalEntry(revision: row[0].uint(), proof: row[1].bytes(), signature: row[2].bytes(64), acceptedAt: row[3].uint())
      }
      guard entries.count <= SyncEngine.mostRemovals, entries.enumerated().allSatisfy({ $1.revision == after + UInt64($0) + 1 }),
        try answer[1].uint() == after + UInt64(entries.count)
      else { throw DillaError.decode }
      try await trust.judgeRemovers(group, entries, judged: judged, isOver: failures[group, default: 0] >= SyncEngine.patience)
      for entry in entries {
        guard try await core.run({ try $0.ingestRemovals(group: group, entries: [entry]) }) == entry.revision else { throw DillaError.decode }
        after = entry.revision
      }
      if entries.count < SyncEngine.mostRemovals { return }
    }
    throw DillaError(.tooLarge)  // More the next time.
  }

  /// The people of the group, once more from the server.
  func judgeAgain(_ group: Data) async throws {
    judged = judged.filter { $0.group != group }
    peopled[group] = nil
    try await settle(group)
  }

  func shown(_ group: Data) { changed.yield(group) }

  // MARK: joining

  func rejoin(_ group: Data) async throws {
    try await join(group)
    try await upToDate(group)
  }

  /// Joins a channel's group, or joins it again, by a commit of this phone's own (protocol/02 § Invariants, 5). The history from
  /// before it stays unread.
  private func join(_ group: Data) async throws {
    guard let channel = channels[group] else { throw DillaError(.unknownChannel) }
    let path = "/v1/groups/\(group.hex)"
    for attempt in 1... {
      // One that was cut short, or refused. The server may have taken it: then this phone's old place is replaced.
      if let state = try await row(group)?.state, state < 2 { try await core.run { try $0.groupDiscard(group: group) } }
      do {
        let (info, tree) = (try await ask("GET", path + "/info"), try await ask("GET", path + "/tree"))
        let commit = try await core.run {
          try $0.groupJoinExternal(
            group: group, community: channel.community, channel: channel.id, policy: channel.policy, infoBody: info, treeBody: tree)
        }
        let seq = try await Cbor(decoding: ask("POST", path + "/resync", commit)).array(2)[0].uint()
        return try await core.run { try $0.groupJoined(group: group, seq: seq) }
      } catch let error as DillaError {
        // Somebody else changed the group between the reading and the commit, or has to change it first.
        let moved = error == DillaError(.core, "E_CORE_INPUT") || [409, 422, 425].contains(error.status)
        guard moved, attempt < 6 else {
          if error.status != nil { try? await core.run { try $0.groupDiscard(group: group) } }
          throw error
        }
        try await Task.sleep(for: .milliseconds(error.status == 425 ? 1_000 : .random(in: 50...400)))
      }
    }
  }

  // MARK: commits

  private func commitDue(_ group: Data) async {
    do { try await lane(group) { try await self.commit(group) } } catch { await tend(group) }
  }

  /// Makes one epoch of the changes that were proposed: who joins, and who is out.
  func commit(_ group: Data) async throws {
    let path = "/v1/groups/\(group.hex)"
    for attempt in 1... {
      guard var row = try await row(group), row.state == 2 else { return }
      if row.pendingCommit != 0 {
        // One whose answer never came. Had the server taken it, it would be among the handshakes.
        try await catchUp(group)
        try await settle(group)
        guard let now = try await self.row(group) else { throw DillaError(.outOfGroup) }
        if now.pendingCommit != 0 { try await core.run { try $0.commitAbort(group: group) } }
        row = now
      }
      let proposals = try await ask("GET", path + "/proposals")
      let due = try Cbor(decoding: proposals).array(0).contains { try $0.array(5)[4] == .uint(0) }
      guard due || row.proposalsPending > 0 else { return }
      try await trust.judgeAdds(group, proposals)
      let commit = try await core.run { try $0.commitBuild(group: group, proposalsBody: proposals) }
      do {
        _ = try await ask("POST", path + "/commit", commit)
        _ = try await core.run { try $0.commitConfirm(group: group) }
        return try await settle(group)
      } catch let error as DillaError {
        // Without an answer it may stand: catching up shows this phone its own commit, and it is kept until then.
        guard error.status != nil else { throw error }
        try await core.run { try $0.commitAbort(group: group) }
        guard error.status == 409, attempt < 5 else { throw error }
        try await catchUp(group)
        try await settle(group)
        try await Task.sleep(for: .milliseconds(.random(in: 0...400)))
      }
    }
  }
}
