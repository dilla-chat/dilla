// area: servers, channels and the timeline
import Foundation
import m0_core_ffi

/// A server of the account's, and its text channels in their order.
public struct ServerRow: Sendable {
  public struct ChannelRow: Sendable {
    public let id: Data
    public let name: String
    /// Whose messages it shows. Nil while nobody has opened the channel yet, and when the store has it bound to another group.
    public let group: Data?
  }

  public let id: Data
  public let name: String
  public let channels: [ChannelRow]

  /// Reads both lists with `get`. A channel that is not end-to-end encrypted, or is no text channel, is left out.
  ///
  /// Which group belongs to a channel is the store's to say: it was bound when the group was made, and its members signed that. A server
  /// that names the group of another channel would have a text for the one read in the other. `stored` are the store's groups.
  static func load(_ get: @Sendable (String) async throws -> Data, stored: @Sendable () async throws -> [GroupRow])
    async throws -> (servers: [ServerRow], groups: [Data: SyncEngine.Channel])
  {
    var (servers, groups) = ([ServerRow](), [Data: SyncEngine.Channel]())
    for community in try Cbor(decoding: await get("/v1/communities")).array(0) {
      let parts = try community.array(4)
      let (id, name, policy) = try (parts[0].bytes(16), parts[1].text(), parts[3].uint())
      var rows: [(position: UInt64, row: ChannelRow)] = []
      let list = try Cbor(decoding: await get("/v1/communities/\(id.hex)/channels")).array(0)
      let bound = try await stored()
      for row in list {
        let parts = try row.array(11)
        guard parts[1] == .uint(0), parts[2] == .uint(0) else { continue }
        let channel = try parts[0].bytes(16)
        let named = parts[10] == .null ? nil : try parts[10].bytes(16)
        let row = try ChannelRow(id: channel, name: parts[5].text(), group: named.flatMap { bound.allow($0, for: channel) ? $0 : nil })
        try rows.append((parts[7].uint(), row))
        if let group = row.group { groups[group] = .init(id: row.id, group: group, community: id, policy: policy) }
      }
      servers.append(ServerRow(id: id, name: name, channels: rows.sorted { $0.position < $1.position }.map(\.row)))
    }
    return (servers, groups)
  }
}

extension [GroupRow] {
  /// The group the store has for a channel. One that this phone left for good only when there is no other.
  func group(of channel: Data) -> GroupRow? {
    let all = filter { $0.kind == 0 && $0.targetId == channel }
    return all.first { $0.state != 4 } ?? all.first
  }

  /// Whether nothing here says that `group` is another channel's, or `channel` another group's.
  func allow(_ group: Data, for channel: Data) -> Bool {
    if let known = first(where: { $0.groupId == group }) { return known.kind == 0 && known.targetId == channel }
    return self.group(of: channel).map { $0.state == 4 } ?? true
  }
}
