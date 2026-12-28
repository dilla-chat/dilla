// area: calls: joining, leaving and following one
package chat.dilla.m0.client

import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext
import uniffi.m0_core_ffi.GroupRow
import uniffi.m0_core_ffi.M0Core
import java.security.SecureRandom
import java.util.concurrent.ConcurrentHashMap

internal const val CALL = 1uL

/**
 * A place in a call. `core` and `group` are what the sound takes its keys from, and `url` and `token` are for the sound server.
 * The keys themselves never leave the core. The core is closed by `DillaClient.disconnect`, and the call has none from then on.
 */
class CallSeat internal constructor(val core: M0Core, val group: ByteArray, val call: ByteArray, val url: String, val token: String)

/**
 * Starts the call of a voice channel or a direct message, or joins the one there is. It is tried once: a refusal is thrown with
 * its code, and nothing of the call stays on this phone. E_IN_A_CALL until `leaveCall`, also when this phone was taken out.
 */
suspend fun DillaClient.joinCall(channel: ByteArray): CallSeat = online().inCalls { it.join(Id(channel)) }

/**
 * `moved` gets a call group's id each time its members or their trust changed, after the core has applied it. The app then has
 * the sound take the new key, or give up the old one when the core refuses. It runs on a thread of the client, which waits.
 */
@Suppress("RedundantSuspendModifier") // As in the Swift client.
suspend fun DillaClient.onCallCommit(moved: (ByteArray) -> Unit) {
    seats.moved = moved
}

/**
 * Leaves the call, and ends it when nobody else is in it. The app ends the sound first. The phone forgets the call whatever the
 * server answers; only with E_OFFLINE nothing was done.
 */
suspend fun DillaClient.leaveCall(seat: CallSeat) = online().inCalls { it.leave(Id(seat.group), Id(seat.call)) }

/**
 * Whether a ring is still worth ringing for: the channel's call goes on, and no device of this account is in it. Nothing tells
 * a phone that asks whether the ring ran out or was declined elsewhere: that the server says to connected devices only.
 */
suspend fun DillaClient.ringStillStands(channel: ByteArray): Boolean = online().ringStands(Id(channel))

/** The calls this phone is in, for as long as the client is. A connection may end meanwhile. */
internal class Seats {
    @Volatile var moved: (ByteArray) -> Unit = {}

    /** For each group, what the app was told of last. */
    private val told = ConcurrentHashMap<Id, State>()

    private data class State(val epoch: ULong, val state: ULong, val judged: Boolean)

    val isEmpty get() = told.isEmpty()
    operator fun contains(group: Id) = told.containsKey(group)
    fun leave(group: Id) { told.remove(group) }
    fun clear() = told.clear()

    /** `judged`: the core knows of every member whether to trust it, or it is no use to ask again. */
    fun take(row: GroupRow, judged: Boolean) { told[Id(row.groupId)] = State(row.epoch, row.state, judged) }

    /** A phone that is no member any more is told of too: the core then refuses the key. Of a call without a row it is not. */
    fun tell(rows: List<GroupRow>, judged: Boolean) {
        for (row in rows) {
            val now = State(row.epoch, row.state, judged)
            if (told.replace(Id(row.groupId), now).let { it == null || it == now }) continue
            try {
                moved(row.groupId)
            } catch (_: Exception) {
                // The app's own trouble, and no reason to end the connection.
            }
        }
    }
}

/** Calls over one connection. Whoever works on groups waits meanwhile: `SyncEngine.inCalls` sees to that. */
internal class Calls(
    private val core: CoreDispatcher,
    private val connection: Connection,
    private val trust: Trust,
    private val instance: SignIn.Instance,
    private val seats: Seats,
    /** A voice channel's server. Null: it is a direct message, or none of this account's. */
    private val serverOf: (Id) -> ByteArray?,
    private val catchUp: suspend (Id) -> Unit,
    /** The server is asked over TLS. Then the sound server is too, or whoever listens on the way gets into its room. */
    private val secure: Boolean,
) {
    /** protocol/09 § Voice: the call's group, the live call, and `[user, device, flags]` of each device in it. */
    private class Now(val group: Id?, val live: Boolean, val users: List<Id>)

    private suspend fun now(channel: Id): Now {
        val (group, call, people) = Cbor.decode(connection.ask("GET", "/v1/channels/${channel.hex}/call")).items(3)
        return Now((group as? Cbor.Bytes)?.let { Id(it.bytes(16)) }, call is Cbor.Bytes, people.items().map { Id(it.items(3)[0].bytes(16)) })
    }

    suspend fun ringStands(channel: Id): Boolean {
        val me = Id(core.run { it.identity() }.userId ?: throw DillaError("E_NOT_SIGNED_IN"))
        return now(channel).run { live && me !in users }
    }

    suspend fun join(channel: Id): CallSeat {
        if (!seats.isEmpty) throw DillaError("E_IN_A_CALL")
        val there = now(channel).group
        val server = serverOf(channel)
        // The store takes one call group for a channel. One of a call that is over, or that this phone was killed in, goes.
        for (row in rows()) if (row.targetId.contentEquals(channel.bytes)) {
            if (row.state <= JOINING || Id(row.groupId) != there) drop(row)
        }
        val group = there ?: Id(ByteArray(16).also(SecureRandom()::nextBytes))
        try {
            if (there == null) register(group, server, channel) else enter(group, server, channel)
            catchUp(group) // Somebody may have come or gone since.
            trust.judge()
            val seat = start(channel, group)
            // The server moves whoever is silent out of a voice channel's call. This form says that a phone cannot tell. Without a
            // live call it does nothing and answers the same, so it comes after the start.
            if (server != null) {
                connection.ask("POST", "/v1/communities/${server.hex()}/afk/activity", Cbor.of(Cbor.Bytes(channel.bytes), Cbor.Uint(1u)).encoded)
            }
            seats.take(row(group) ?: throw DillaError("E_OUT_OF_GROUP"), trust.trouble == null)
            return seat
        } catch (e: Throwable) {
            withContext(NonCancellable) { giveUp(group) }
            throw e
        }
    }

    private suspend fun register(group: Id, server: ByteArray?, channel: Id) {
        val body = core.run { it.callGroupCreate(group.bytes, server, channel.bytes, instance.policy, instance.signer) }
        val next = Cbor.decode(connection.ask("POST", "/v1/groups", body)).items(2)[1].uint()
        core.run { it.groupRegistered(group.bytes, next) }
    }

    /** By a commit of this phone's own, which goes out only when the core trusts every member. */
    private suspend fun enter(group: Id, server: ByteArray?, channel: Id) {
        val info = connection.ask("GET", "/v1/groups/${group.hex}/info")
        val tree = connection.ask("GET", "/v1/groups/${group.hex}/tree")
        val commit = core.run { it.callGroupJoinExternal(group.bytes, server, channel.bytes, instance.policy, info, tree) }
        trust.judge()
        core.run { it.callJoinCheck(group.bytes) }
        val seq = Cbor.decode(connection.ask("POST", "/v1/groups/${group.hex}/resync", commit)).items(2)[0].uint()
        core.run { it.groupJoined(group.bytes, seq) }
    }

    /** `[]`: this phone names no video it can decode. The servers for the way round a firewall are not used here. */
    private suspend fun start(channel: Id, group: Id): CallSeat {
        val call = Cbor.decode(connection.ask("POST", "/v1/channels/${channel.hex}/calls", Cbor.of().encoded)).items(4)
        if (!call[1].bytes(16).contentEquals(group.bytes)) throw DillaError("E_OTHER_GROUP") // Its key is not the room's.
        val url = call[2].text()
        if (!url.startsWith("wss://") && !(url.startsWith("ws://") && !secure)) throw DillaError("E_INSECURE")
        return CallSeat(core.handle(), group.bytes, call[0].bytes(16), url, call[3].text())
    }

    /** After a join that failed: what the server has of it goes too, as far as it answers. */
    private suspend fun giveUp(group: Id) {
        val row = try { row(group) } catch (_: DillaError) { null } ?: return
        try {
            if (row.state == ACTIVE) propose(group)
        } catch (_: DillaError) {
            // It sees that nobody is in the room, and has the others take the leaf out.
        }
        try { drop(row) } catch (_: DillaError) { }
    }

    suspend fun leave(group: Id, call: Id) {
        seats.leave(group)
        val row = row(group) ?: return
        try {
            // It ends only when nobody else has a leaf in it, which the server looks at under the lock every commit takes.
            val why = try {
                connection.ask("DELETE", "/v1/calls/${call.hex}?if_alone=1")
                return
            } catch (e: DillaError) {
                e
            }
            // Nobody can take out its own leaf: it asks, and another member commits it. Whatever kept the call from ending: the
            // others would go on writing to a device that is gone.
            if (row.state == ACTIVE) propose(group)
            if (why != OTHERS) throw why
        } finally {
            withContext(NonCancellable) { drop(row) }
        }
    }

    private suspend fun propose(group: Id) {
        val body = core.run { it.callLeaveProposal(group.bytes) }
        try {
            connection.ask("POST", "/v1/groups/${group.hex}/proposal", body)
        } catch (e: DillaError) {
            if (e != PENDING) throw e // The server saw the sound end, and has proposed it itself.
        }
    }

    private suspend fun rows() = core.run { it.groups() }.filter { it.kind == CALL && it.state < GONE }
    private suspend fun row(group: Id) = rows().firstOrNull { it.groupId.contentEquals(group.bytes) }
    private suspend fun drop(row: GroupRow) = core.run { if (row.state <= JOINING) it.groupDiscard(row.groupId) else it.callGroupForget(row.groupId) }

    private companion object {
        const val JOINING = 1uL
        const val GONE = 4uL
        val OTHERS = DillaError(Origin.INSTANCE, "E_CALL_NOT_ALONE")
        val PENDING = DillaError(Origin.INSTANCE, "E_REMOVE_PENDING")
    }
}
