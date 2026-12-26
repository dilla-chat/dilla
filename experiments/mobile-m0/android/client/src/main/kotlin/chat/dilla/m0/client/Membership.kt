// area: catching up, joining, repair and sending text
package chat.dilla.m0.client

import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import uniffi.m0_core_ffi.GroupRow
import kotlin.random.Random

internal const val ACTIVE = 2uL
internal const val NEEDS_RESYNC = 3uL

/** Getting into a group, back into it, and committing who else comes and goes (protocol/01 § Joining, 02 § Invariants 3 to 8). */
internal class Membership(
    private val core: CoreDispatcher,
    private val connection: Connection,
    private val trust: Trust,
    private val policy: ULong,
    private val patience: Patience,
) {
    /** Groups this phone went back into on this connection. Once is enough, or a server could keep it at that forever. */
    private val repaired = HashSet<Id>()

    suspend fun row(group: Id): GroupRow? = core.run { it.groups() }.firstOrNull { it.groupId.contentEquals(group.bytes) }

    /** Into the group by a commit of this phone's own, as a new device or in place of the leaf it had. */
    suspend fun join(group: Id, community: ByteArray?, channel: ByteArray) {
        discard(group) // Left by a program that was killed on the way.
        var tries = 0
        while (true) {
            try {
                val info = connection.ask("GET", "/v1/groups/${group.hex}/info")
                val tree = connection.ask("GET", "/v1/groups/${group.hex}/tree")
                val commit = core.run { it.groupJoinExternal(group.bytes, community, channel, policy, info, tree) }
                val seq = Cbor.decode(connection.ask("POST", "/v1/groups/${group.hex}/resync", commit)).items(2)[0].uint()
                return core.run { it.groupJoined(group.bytes, seq) }
            } catch (e: Exception) {
                // An answer that was lost is no harm: the next try takes the place of the leaf it made.
                withContext(NonCancellable) { discard(group) }
                if (e !is DillaError || !passes(e) || ++tries == TRIES) throw e
                delay(if (e.status == 425) patience.frozen else Random.nextLong(JITTER))
            }
        }
    }

    /** The group moved on between the reading and the commit, or waits for a member's. */
    private fun passes(e: DillaError) = e.status in setOf(409, 422, 425) && e.code != "E_REMOVE_PENDING" || e == DillaError(Origin.CORE, "E_CORE_INPUT")

    private suspend fun discard(group: Id) {
        if (row(group)?.state in setOf<ULong?>(0u, 1u)) core.run { it.groupDiscard(group.bytes) }
    }

    /** Back into a group this phone lost the thread of. The messages it has stay. */
    suspend fun repair(group: Id) {
        val row = row(group) ?: return
        if (row.kind == CALL || !repaired.add(group)) throw OUT
        join(group, row.communityId, row.targetId)
    }

    /** Commits what is proposed. Until somebody has, nobody can send. True: nothing is left to commit. */
    suspend fun commit(group: Id, catchUp: suspend (Id) -> Unit): Boolean {
        repeat(TRIES) {
            val row = row(group)?.takeIf { it.state == ACTIVE } ?: return false
            val proposals = connection.ask("GET", "/v1/groups/${group.hex}/proposals")
            val open = Cbor.decode(proposals).items().any { it.items(5)[4].uint() == 0uL }
            if (!open && row.proposalsPending == 0uL) return true
            trust.judgeAdds(group, proposals)
            val body = core.run { it.commitBuild(group.bytes, proposals) }
            try {
                connection.ask("POST", "/v1/groups/${group.hex}/commit", body)
                core.run { it.commitConfirm(group.bytes) }
                return true
            } catch (e: DillaError) {
                // Whoever's commit was taken, this phone's own too when only the answer was lost, is found by catching up.
                catchUp(group)
                abort(group)
                if (e.status != null && e.status != 409) return false
            }
            delay(Random.nextLong(JITTER))
        }
        return false
    }

    /** After catching up: a commit of this phone's own that is not there was not taken. */
    suspend fun abort(group: Id) {
        if (row(group)?.pendingCommit?.let { it != 0uL } == true) core.run { it.commitAbort(group.bytes) }
    }

    companion object {
        private const val TRIES = 5
        private const val JITTER = 400L
        val OUT get() = DillaError("E_OUT_OF_GROUP")
    }
}
