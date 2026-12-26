// area: servers, channels and the timeline
package chat.dilla.m0.client

/** A server the account is a member of. */
class ServerRow(val id: ByteArray, val name: String, val channels: List<ChannelRow>)

/** A text channel. `group` is where its messages are: null until somebody has written in it, and in one the server can read. */
class ChannelRow(val id: ByteArray, val name: String, val group: ByteArray?)

/** protocol/09 § Communities, § Channels. A server that goes meanwhile answers 404, and is left out. */
internal suspend fun Connection.servers(): List<ServerRow> = Cbor.decode(ask("GET", "/v1/communities")).items().mapNotNull { row ->
    val (id, name) = row.items(4)
    val channels = try {
        Cbor.decode(ask("GET", "/v1/communities/${id.bytes(16).hex()}/channels")).items().map { it.items(11) }
    } catch (e: DillaError) {
        if (e.status == 404) return@mapNotNull null
        throw e
    }
    ServerRow(id.bytes(), name.text(), channels.filter { it[1].uint() == TEXT }.map { ChannelRow(it[0].bytes(16), it[5].text(), (it[10] as? Cbor.Bytes)?.bytes(16)) })
}

private const val TEXT = 0uL
