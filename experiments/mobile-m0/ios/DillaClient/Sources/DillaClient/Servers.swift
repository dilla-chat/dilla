// area: servers, channels and the timeline
import Foundation

/// A server of the account's, and its text channels in their order.
public struct ServerRow: Sendable {
  public struct ChannelRow: Sendable {
    public let id: Data
    public let name: String
    /// Whose messages it shows. Nil while nobody has opened the channel yet.
    public let group: Data?
  }

  public let id: Data
  public let name: String
  public let channels: [ChannelRow]

  /// Reads both lists with `get`. A channel that is not end-to-end encrypted, or is no text channel, is left out.
  static func load(_ get: @Sendable (String) async throws -> Data) async throws -> (servers: [ServerRow], groups: [Data: SyncEngine.Channel]) {
    var (servers, groups) = ([ServerRow](), [Data: SyncEngine.Channel]())
    for community in try Cbor(decoding: await get("/v1/communities")).array(0) {
      let parts = try community.array(4)
      let (id, name, policy) = try (parts[0].bytes(16), parts[1].text(), parts[3].uint())
      var rows: [(position: UInt64, row: ChannelRow)] = []
      for channel in try Cbor(decoding: await get("/v1/communities/\(id.hex)/channels")).array(0) {
        let parts = try channel.array(11)
        guard parts[1] == .uint(0), parts[2] == .uint(0) else { continue }
        let row = try ChannelRow(id: parts[0].bytes(16), name: parts[5].text(), group: parts[10] == .null ? nil : parts[10].bytes(16))
        try rows.append((parts[7].uint(), row))
        if let group = row.group { groups[group] = .init(id: row.id, group: group, community: id, policy: policy) }
      }
      servers.append(ServerRow(id: id, name: name, channels: rows.sorted { $0.position < $1.position }.map(\.row)))
    }
    return (servers, groups)
  }
}
