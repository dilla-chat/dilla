// area: catching up, joining, repair and sending text
import Foundation
import Synchronization

/// The groups that may hold what was removed since. They are not shown, with a connection or without one, until the feed of what
/// moderators removed was read to its end, and until the store took every deletion the server told of. The server tells of each
/// once, and what an author deleted is in no feed.
///
/// It lives as long as the client and longer than a connection or an open store. It is not in the store: after a new start and before
/// the first connection the phone shows what it has, a text that was removed meanwhile too.
final class Unread: Sendable {
  /// How many deletions may wait for the store before a connection ends.
  static let most = 4096

  private struct State {
    var count: UInt64 = 0
    /// For each group the last reason to read its feed, and the last one that was followed.
    var asked: [Data: UInt64] = [:]
    var done: [Data: UInt64] = [:]
    /// What the server deleted and the store did not take yet, by group.
    var told: [Data: Set<UInt64>] = [:]

    func isUnread(_ group: Data) -> Bool { asked[group] != done[group] || told[group] != nil }

    mutating func mark(_ group: Data) {
      count += 1
      asked[group] = count
    }
  }

  private let state = Mutex(State())

  func contains(_ group: Data) -> Bool { state.withLock { $0.isUnread(group) } }

  /// There may be something new in the group's feed.
  func mark(_ groups: some Sequence<Data>) { state.withLock { state in groups.forEach { state.mark($0) } } }

  /// Something was missed, and nobody knows in which group.
  func markAll() { state.withLock { state in state.asked.keys.forEach { state.mark($0) } } }

  /// The server deleted a message. Answers false when too many wait; this one is kept even so.
  func delete(_ group: Data, _ seq: UInt64) -> Bool {
    state.withLock {
      if $0.asked[group] != nil { $0.mark(group) }
      $0.told[group, default: []].insert(seq)
      return $0.told.values.reduce(0) { $0 + $1.count } <= Unread.most
    }
  }

  func deleted(_ group: Data) -> Set<UInt64> { state.withLock { $0.told[group] ?? [] } }
  func deletedIn() -> [Data] { state.withLock { Array($0.told.keys) } }

  /// The store has it.
  func taken(_ group: Data, _ seq: UInt64) {
    state.withLock {
      $0.told[group]?.remove(seq)
      if $0.told[group]?.isEmpty == true { $0.told[group] = nil }
    }
  }

  /// Runs `read`, unless nobody asked for it. What is asked for while it runs is still to be read after it.
  func reading(_ group: Data, on _: isolated (any Actor)? = #isolation, _ read: () async throws -> Void) async throws {
    let (reason, done) = state.withLock { ($0.asked[group], $0.done[group]) }
    guard let reason, reason != done else { return }
    try await read()
    // Not after a `clear` meanwhile.
    state.withLock { if $0.asked[group] != nil { $0.done[group] = reason } }
  }

  /// What `rows` finds in the store. `E_REMOVALS_UNREAD` when there was a reason to read the feed before or while it looked.
  func show<T>(_ group: Data, on _: isolated (any Actor)? = #isolation, _ rows: () async throws -> T) async throws -> T {
    func reason() throws -> UInt64? {
      try state.withLock {
        guard !$0.isUnread(group) else { throw DillaError(.removalsUnread) }
        return $0.asked[group]
      }
    }
    let before = try reason()
    let found = try await rows()
    guard try reason() == before else { throw DillaError(.removalsUnread) }
    return found
  }

  /// The store is erased.
  func clear() { state.withLock { $0 = State() } }
}
