// area: servers, channels and the timeline
package chat.dilla.m0.client

/** A server the account is a member of. */
class ServerRow(val id: ByteArray, val name: String, val channels: List<ChannelRow>, val voice: List<ChannelRow>)

/**
 * A text or a voice channel. `group` is where a text channel's messages are: null until somebody has written in it, and in one
 * the server can read. A voice channel has none here: `joinCall` asks for the call's. The one the server moves the silent to is
 * left out, since nobody can join a call there.
 */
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
    fun of(kind: ULong) = channels.filter { it[1].uint() == kind && it[7].uint() != AFK }
        .map { ChannelRow(it[0].bytes(16), it[5].text(), (it[10] as? Cbor.Bytes)?.takeIf { kind == TEXT }?.bytes(16)) }
    ServerRow(id.bytes(), name.text(), of(TEXT), of(VOICE))
}

private const val TEXT = 0uL
private const val VOICE = 1uL

/** The place no other channel can have (protocol/09 § Channels). */
private const val AFK = 0x4000_0000uL
