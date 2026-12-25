// area: trust: device lists and blocked sends
import Foundation
import m0_core_ffi

/// Whose devices are in a group, and whether their accounts vouch for them (protocol/03 § Device lists). The server only
/// hands over signed lists, and the core judges them. A message of a device whose list was not read yet stays held in the core.
struct Trust: Sendable {
  let core: CoreActor
  let http: Http

  /// What a server may make a client read for one account.
  private enum Most {
    static let versions = 1024
    static let bytes = 4 << 20
    static let page = 64
  }

  /// The core's verdicts that say a device is off its account's list, or not the one it was.
  static let verdicts: Set<String> = ["E_DEVICE_UNLISTED", "E_DEVICE_REVOKED", "E_CREDENTIAL", "E_TIER_MISMATCH"]

  private static let stale = DillaError(.listStale)

  // MARK: this account's own list

  /// Takes over a newer list of this account's from the server, a page at a time, after the core checked every signature and
  /// that each version stands on the one before. Answers whether this phone is still on it.
  func adoptOwnList(_ user: Data, _ token: String) async throws -> Bool {
    let me = try await core.run { try $0.identity().deviceId }
    let own = try await Cbor(decoding: core.run { try $0.ownDeviceList() }).array(3)
    var version = try own[0].uint()
    var listed = try own[2].array(0).contains {
      let device = try $0.array(5)
      return try device[0].bytes(16) == me && device[4] == .null
    }
    guard let head = try await head(user, token) else { return listed }
    while try version < head[0].uint() {
      let page = try await http.call("GET", "/v1/users/\(user.hex)/device-list?after=\(version)", token: token).body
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
    let answer = try await http.call("GET", "/v1/users/\(user.hex)/device-list", token: token, ok: [200, 404])
    guard answer.status == 200 else { return nil }
    let head = try Cbor(decoding: answer.body).array(4)
    _ = try (head[0].uint(), head[1].bytes(), head[2].bytes(64), head[3].bytes(32))
    return head
  }

  /// The newest list, and the signed versions from `cached` (0: the first) up to it, with none left out. When a new one
  /// appears meanwhile, all of it is read once more.
  private func history(_ user: Data, from cached: UInt64, _ token: String) async throws -> (head: [Cbor], rows: Data) {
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
        let page = try await http.call("GET", "/v1/users/\(user.hex)/device-list?after=\(after)", token: token).body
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
      if try await self.head(user, token) == head { return (head, Cbor.array(rows).encoded) }
    }
    throw Trust.stale
  }

  private var now: UInt64 { UInt64(Date().timeIntervalSince1970) }
}
