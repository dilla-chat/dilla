// area: catching up, joining, repair and sending text
package chat.dilla.m0.client

import kotlinx.coroutines.CompletableDeferred
import java.util.concurrent.ConcurrentHashMap

/** A message that waits in the store: 0 in line, 1 on its way, 2 refused. */
internal class Outgoing(val id: Id, val state: ULong, val error: String)

internal suspend fun CoreDispatcher.outbox(group: Id): List<Outgoing> = Cbor.decode(run { it.outbox(group.bytes) }).items().map { row ->
    val (id, state, error) = row.items(3)
    Outgoing(Id(id.bytes(16)), state.uint(), error.text())
}

/** Who waits for which message. A connection may end meanwhile, and the next one answers. */
internal class Outcomes {
    private class Waiting(val group: Id, val done: CompletableDeferred<Unit> = CompletableDeferred())

    private val all = ConcurrentHashMap<Id, Waiting>()

    fun expect(group: Id, message: Id): CompletableDeferred<Unit> = all.getOrPut(message) { Waiting(group) }.done

    /** What is in the store no more, the server has. */
    fun settle(group: Id, left: List<Outgoing>) {
        for ((id, waiting) in all) if (waiting.group == group) {
            val row = left.firstOrNull { it.id == id }
            if (row == null) waiting.done.complete(Unit)
            if (row?.state == FAILED) waiting.done.completeExceptionally(DillaError("E_NOT_SENT_${row.error.removePrefix("E_")}"))
            if (waiting.done.isCompleted) all.remove(id)
        }
    }

    fun end(why: DillaError) {
        for ((id, waiting) in all) if (all.remove(id, waiting)) waiting.done.completeExceptionally(why)
    }

    companion object {
        const val FAILED: ULong = 2u
    }
}

/**
 * Sends what waits in the store, one message at a time in each group. After an answer that was lost nobody knows whether the
 * server has the message, so it is looked for first, twice with a while in between, and only then sent again.
 */
internal class Sender(
    private val core: CoreDispatcher,
    private val connection: Connection,
    private val trust: Trust,
    private val membership: Membership,
    private val outcomes: Outcomes,
    private val patience: Patience,
    /** Catches the group up after so many milliseconds, and sends on. */
    private val later: (Id, Long) -> Unit,
    private val catchUp: suspend (Id) -> Unit,
) {
    /** Until when each group waits, by the clock its timer goes by. */
    private val paused = HashMap<Id, Long>()

    /** Messages on their way that a first look did not find. */
    private val lookedFor = HashSet<Id>()

    /** How often each message met each refusal. */
    private val tries = HashMap<Id, HashMap<String, Int>>()

    /** Ends a pause that is over. A group is tried again for other reasons too, and those shorten nothing. */
    fun resume(group: Id) {
        if (paused[group]?.let { it - System.nanoTime() <= 0 } == true) paused.remove(group)
    }

    /** The group is caught up. */
    suspend fun drain(group: Id) {
        while (true) {
            val rows = core.outbox(group)
            outcomes.settle(group, rows)
            if (group in paused || membership.row(group)?.state != ACTIVE) return
            val onItsWay = rows.firstOrNull { it.state == 1uL }
            if (onItsWay != null) {
                if (lookedFor.add(onItsWay.id)) return pause(group, patience.echo)
                // The second look, here and not at whoever called: it may be long since they looked, or that failed. If this one
                // fails, nothing is sent.
                catchUp(group)
                lookedFor.remove(onItsWay.id)
                if (core.outbox(group).any { it.id == onItsWay.id && it.state == 1uL }) requeue(onItsWay.id)
                continue
            }
            post(group, rows.firstOrNull { it.state == 0uL }?.id ?: return)
        }
    }

    private fun pause(group: Id, ms: Long) {
        paused[group] = System.nanoTime() + ms * 1_000_000
        later(group, ms)
    }

    private suspend fun post(group: Id, message: Id) {
        val body = try {
            Cbor.decode(core.run { it.sendEncrypt(message.bytes) }).items(2)[1].bytes()
        } catch (e: DillaError) {
            return blocked(group, message, e)
        }
        val answer = try {
            connection.ask("POST", "/v1/groups/${group.hex}/message", body)
        } catch (e: DillaError) {
            return refused(group, message, e)
        }
        try {
            core.run { it.sendConfirm(message.bytes, answer) }
        } catch (e: DillaError) {
            if (e == CoreDispatcher.SHUT) throw e
            pause(group, 0) // It said something else than that it has the message.
        }
    }

    /** The core did not let it out. */
    private suspend fun blocked(group: Id, message: Id, e: DillaError) {
        val row = membership.row(group)
        when {
            e == CoreDispatcher.SHUT -> throw e
            e in Trust.VERDICTS && again(message, e, 1) -> trust.judge(again = true)
            e.code != "E_CORE_STATE" || row == null || !again(message, e) -> fail(message, e.code)
            row.proposalsPending != 0uL && membership.commit(group, catchUp) -> Unit
            else -> pause(group, patience.frozen)
        }
    }

    private suspend fun refused(group: Id, message: Id, e: DillaError) {
        if (e.status == null || e.status >= 500) return pause(group, 0)
        when {
            // The group moved on, or waits for a commit.
            (e.code == "E_COMMIT_INVALID" || e.status == 425) && again(message, e) -> {
                requeue(message)
                pause(group, if (e.status == 425) patience.frozen else 0)
            }
            e.status == 429 -> {
                requeue(message)
                pause(group, Patience.asked(e.retryAfterMs).coerceAtLeast(1000))
            }
            e.status == 401 -> { // The connection is about to end.
                requeue(message)
                pause(group, patience.frozen)
            }
            e.code == "E_LEAF_NOT_CURRENT" && again(message, e, 1) -> {
                requeue(message)
                membership.repair(group)
            }
            else -> fail(message, if (e.status == 425) "E_COMMIT_REQUIRED" else e.code)
        }
    }

    private suspend fun requeue(message: Id) = core.run { it.sendRequeue(message.bytes) }

    private suspend fun fail(message: Id, code: String) {
        tries.remove(message)
        core.run { it.sendFail(message.bytes, code) }
    }

    private fun again(message: Id, e: DillaError, most: Int = 5) =
        (tries.getOrPut(message, ::HashMap).merge(e.code, 1, Int::plus) ?: 1) <= most
}
