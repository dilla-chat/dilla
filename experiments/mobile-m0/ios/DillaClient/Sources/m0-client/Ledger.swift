// area: none
import DillaClient
import Foundation
import m0_core_ffi

/// What the check compares: every message shown, in its order, as [seq, hash, state]. The contract stands in check-b.mjs.
struct LedgerEntry: Equatable {
  let seq: UInt64
  let hash: String
  let state: String

  /// Nil for a row this phone cannot read, and for one that is no message.
  init?(_ row: TimelineRow) throws {
    guard row.status != 1, let id = row.msgId else { return nil }
    let (deleted, edited) = (row.status == 2, row.editedSeq > 0)
    seq = row.seq
    state = deleted ? "deleted" : edited ? "edited" : "live"
    hash = try shortHash(bytes: edited && !deleted ? Data(row.body.utf8) : id).map { String(format: "%02x", $0) }.joined()
  }
}

/// `E_REMOVALS_UNREAD` lasts for as long as the client asks the server what was removed, so this waits for a while.
func shownLedger(_ client: DillaClient, _ channel: Data) async throws -> [LedgerEntry] {
  let end = ContinuousClock.now + .seconds(20)
  while true {
    do {
      return try await ledger(client, channel)
    } catch let error as DillaError where error == DillaError(code: "E_REMOVALS_UNREAD") && ContinuousClock.now < end {
      try await Task.sleep(for: .milliseconds(50))
    }
  }
}

func ledger(_ client: DillaClient, _ channel: Data) async throws -> [LedgerEntry] {
  var (all, before) = ([LedgerEntry](), UInt64(0))
  while true {
    let page = try await client.timeline(of: channel, before: before, limit: 200)
    guard let first = page.first else { return all }
    all = try page.compactMap(LedgerEntry.init) + all
    before = first.seq
  }
}
