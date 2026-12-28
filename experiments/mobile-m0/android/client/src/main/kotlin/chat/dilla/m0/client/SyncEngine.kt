// area: catching up, joining, repair and sending text
package chat.dilla.m0.client

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlin.random.Random

/**
 * Keeps the store level with the server for as long as one connection lasts. The core decides and stores: what a message says,
 * whether it is the next one, whether it was seen before. This fetches, in the right order, and one thing at a time.
 *
 * - **Catching up** reads messages and membership changes from the first one the store lacks, page by page.
 * - **Live**, the next one is applied. One below it was seen before and is dropped, and one above it says that some are missing,
 *   so the group is caught up instead.
 */
internal class SyncEngine(
    private val core: CoreDispatcher,
    private val connection: Connection,
    private val trust: Trust,
    instance: SignIn.Instance,
    private val unread: Unread,
    outcomes: Outcomes,
    private val seats: Seats,
    private val patience: Patience,
    /** How many messages to ask for at a time. The server gives 256 at the most. */
    private val rows: Int,
    /** The server is asked over TLS. */
    secure: Boolean,
) {
    private lateinit var scope: CoroutineScope

    /** Whoever holds it works on groups. */
    private val lane = Mutex()
    private val membership = Membership(core, connection, trust, instance.policy, patience)
    private val removals = Removals(core, connection, trust)
    private val sender: Sender = Sender(core, connection, trust, membership, outcomes, patience, ::later, ::reread)
    private val calls = Calls(core, connection, trust, instance, seats, { voice[it] }, ::catchUp, secure)
    private val failures = HashMap<Id, Int>()
    private val refused = HashSet<Id>()

    /** The voice channels, and the server each is in. */
    @Volatile private var voice = mapOf<Id, ByteArray>()

    /** Groups with a cursor to be saved, and groups this phone will commit for if nobody else does. */
    private val saving = HashSet<Id>()
    private val volunteering = HashSet<Id>()

    /** Until the connection ends, and then throws why. `ready`: it can be asked. `online`: every group has had its turn. */
    suspend fun run(ready: () -> Unit, online: () -> Unit): Unit = coroutineScope {
        scope = this
        ready()
        lane.withLock {
            enter()
            groups().forEach { attempt(it) { refresh(it) } }
            tellOfCalls()
        }
        online()
        for (frame in connection.frames) lane.withLock {
            take(frame)
            if (connection.missed.getAndSet(false)) groups().forEach { attempt(it) { refresh(it) } }
            tellOfCalls()
        }
    }

    /** After the end of the connection: the deletions nobody got to. What the store does not take now, it takes on the next one. */
    suspend fun leave() = unread.deletedIn().forEach {
        try {
            delete(it, all = true)
        } catch (_: DillaError) {
            // It is kept, and the group is not shown.
        }
    }

    /**
     * Has the store delete what the server deleted of `group`. Of a message the phone lacks it would not remember that, so this
     * leaves it for after the catch-up and answers false. With `all`, nothing more comes on this connection, and on the next one
     * the server gives the message as deleted.
     */
    private suspend fun delete(group: Id, all: Boolean = false): Boolean {
        val row = membership.row(group)
        for (seq in unread.deleted(group)) {
            // Out of the group: there is nothing the core would change.
            if (row != null && row.state <= NEEDS_RESYNC) {
                if (!all && seq >= row.nextSeq) continue
                core.run { it.messageDeleted(group.bytes, seq) }
            }
            unread.taken(group, seq)
        }
        return unread.deleted(group).isEmpty()
    }

    suspend fun servers() = connection.servers()

    /** Joining a call or leaving one. Nothing else is done with groups meanwhile. */
    suspend fun <T> inCalls(body: suspend (Calls) -> T): T = lane.withLock { body(calls) }
    suspend fun ringStands(channel: Id) = calls.ringStands(channel)

    private suspend fun tellOfCalls() {
        if (!seats.isEmpty) seats.tell(core.run { it.groups() }, trust.trouble == null)
    }

    /** Fetches what `group` lacks. When this returns, it may be shown. */
    suspend fun bringUpToDate(group: Id) = lane.withLock { refresh(group) }

    /** Lets a leaf that blocked a send be looked at again. */
    suspend fun judge() = lane.withLock { trust.judge(again = true) }

    /**
     * Sends what waits, in a group that is caught up. Without that nobody knows whether the server has the message whose answer was
     * lost, and it would be sent twice. A group that is tried again sends then. Nobody tries one again that the server refused, so
     * this does. A failure is not the message's: it stays in the store for the next try.
     */
    suspend fun push(group: Id) = try {
        lane.withLock { if (group !in failures) attempt(group) { if (group in refused) refresh(group) else sender.drain(group) } }
    } catch (_: DillaError) {
    }

    /** The channels' groups, and those of the calls this phone is in. One of a call it was killed in is of no use any more. */
    private suspend fun groups() = core.run { it.groups() }.filter { it.state in ACTIVE..NEEDS_RESYNC }.associate { Id(it.groupId) to it.kind }
        .filter { (group, kind) -> kind == 0uL || group in seats }.keys

    /** Into every channel's group this phone is not in yet. */
    private suspend fun enter() {
        val held = groups()
        val servers = connection.servers()
        voice = servers.flatMap { server -> server.voice.map { Id(it.id) to server.id } }.toMap()
        for (server in servers) for (channel in server.channels) {
            val group = channel.group?.let(::Id)?.takeIf { it !in held } ?: continue
            into(group, server.id, channel.id)
        }
    }

    private suspend fun into(group: Id, community: ByteArray, channel: ByteArray): Unit = attempt(group, { into(group, community, channel) }) {
        if (group !in groups()) membership.join(group, community, channel)
        refresh(group)
    }

    /** One group in trouble holds up no other. It is tried again, later each time, unless the server refused it. */
    private suspend fun attempt(group: Id, again: suspend () -> Unit = { attempt(group) { refresh(group) } }, body: suspend () -> Unit) {
        try {
            body()
            failures.remove(group)
            refused.remove(group)
        } catch (e: DillaError) {
            if (connection.isOver || e == CoreDispatcher.SHUT) throw e
            if (e.isRefusal) {
                failures.remove(group)
                refused.add(group)
                return
            }
            if (e == Membership.OUT && group in seats) return // Nobody goes back into a call by itself.
            val count = failures.merge(group, 1, Int::plus) ?: 1
            after(maxOf(patience.again(count), Patience.asked(e.retryAfterMs))) {
                sender.resume(group)
                again()
            }
        }
    }

    private fun later(group: Id, ms: Long): Unit = after(ms) {
        sender.resume(group)
        attempt(group) { refresh(group) }
    }

    private fun after(ms: Long, body: suspend () -> Unit) {
        scope.launch {
            delay(ms)
            lane.withLock { body(); tellOfCalls() }
        }
    }

    private suspend fun refresh(group: Id) {
        try {
            catchUp(group)
        } catch (e: DillaError) {
            // The server has this phone in the group no more, or no more of what it missed.
            if (e.status != 404 && e.code != "E_PRUNED") throw e
            membership.repair(group)
            catchUp(group)
        }
        membership.abort(group)
        settle(group)
        saveCursor(group)
    }

    private suspend fun catchUp(group: Id) {
        if (membership.row(group)?.hasFeed == true) unread.mark(group) // What was missed may have been a removal.
        var before = 0uL
        var idle = 0
        while (true) {
            val from = membership.row(group)?.takeIf { it.state == ACTIVE }?.nextSeq ?: return
            val messages = page(group, "messages", from, rows)
            val handshakes = page(group, "handshakes", from, rows * 2)
            // The two are read one after the other. A message may stand between them that neither page has, so a change of the
            // members waits for the next turn unless a message after it was seen, or it was there a turn ago.
            val through = minOf(
                if (messages.full) messages.last else maxOf(messages.last, before),
                if (handshakes.full) handshakes.last else maxOf(handshakes.last, messages.last),
            )
            if (through >= from) core.run { it.groupApply(group.bytes, handshakes.rows, messages.rows, through) }
            if (!messages.full && !handshakes.full && handshakes.last <= through) return
            before = handshakes.last
            // One turn may only have looked. A server that shows the same page forever is not followed.
            if (membership.row(group)?.nextSeq != from) idle = 0 else if (++idle > 1) throw DillaError("E_DECODE")
        }
    }

    private class Page(val rows: ByteArray, val full: Boolean, val last: ULong)

    private suspend fun page(group: Id, what: String, from: ULong, limit: Int): Page {
        val rows = connection.ask("GET", "/v1/groups/${group.hex}/$what?from=$from&limit=$limit")
        val read = Cbor.decode(rows).items()
        return Page(rows, read.size >= limit, read.lastOrNull()?.items(5)?.get(0)?.uint() ?: 0u)
    }

    /** Until this is done, the group is not to be shown. */
    private suspend fun reconcile(group: Id) {
        if (membership.row(group)?.state == NEEDS_RESYNC) {
            membership.repair(group)
            catchUp(group)
        }
        trust.judge()
        val row = membership.row(group)
        if (row?.hasFeed != true) unread.forget(group)
        if (row?.state != ACTIVE) throw Membership.OUT
        delete(group)
        // The feed has what moderators removed. What else was deleted while the phone was away it cannot learn yet: from server
        // 0.7.0 on, it asks for that here too.
        unread.reading(group) { removals.read(group, patient = (failures[group] ?: 0) < patience.lists) }
    }

    private suspend fun reread(group: Id) {
        catchUp(group)
        reconcile(group)
    }

    /** What follows from what was applied. */
    private suspend fun settle(group: Id) {
        reconcile(group)
        sender.drain(group)
        if (membership.row(group)?.proposalsPending?.let { it > 0u } == true && volunteering.add(group)) volunteer(group)
        trust.trouble?.let { throw it }
    }

    /** The server asks one device to commit, and nudges the next after two seconds. The others wait a little and then do it. */
    private fun volunteer(group: Id) {
        val (least, most) = connection.volunteersAfter
        after(least + Random.nextLong(most + 1)) {
            volunteering.remove(group)
            attempt(group) { commit(group) }
        }
    }

    private suspend fun commit(group: Id) {
        if (membership.commit(group, ::reread)) settle(group)
    }

    private suspend fun take(frame: Frame) {
        if (frame.op == Frame.COMMUNITY_CHANGED) return enter()
        val group = frame.group ?: return
        val row = membership.row(group)?.takeIf { it.state == ACTIVE }
        // Whatever state the group is in. If it is about a message the phone lacks, that is fetched first.
        if (frame.op == Frame.DELETED) return attempt(group) { if (!delete(group)) refresh(group) else if (row != null) settle(group) }
        if (row == null) return
        attempt(group) {
            when (frame.op) {
                Frame.COMMIT_NEEDED -> {
                    connection.say(Frame.COMMIT_ACK, group, frame.payload.getOrNull(3) ?: throw DillaError("E_DECODE"))
                    commit(group)
                }
                Frame.HANDSHAKE, Frame.MESSAGE -> {
                    val seq = frame.payload.firstOrNull()?.uint() ?: throw DillaError("E_DECODE")
                    if (seq < row.nextSeq) return@attempt
                    if (seq > row.nextSeq || !applied(group, frame, seq)) return@attempt refresh(group)
                    settle(group)
                    if (saving.add(group)) after(patience.cursor) { saving.remove(group); attempt(group) { saveCursor(group) } }
                }
            }
        }
    }

    /** False: the core would not take it as it came. */
    private suspend fun applied(group: Id, frame: Frame, seq: ULong): Boolean {
        val none = Cbor.of().encoded
        val row = if (frame.op == Frame.HANDSHAKE) frame.payload else {
            // As `/messages` has it: no commitment, and not deleted.
            val (_, epoch, device, blob, tag) = frame.payload.takeIf { it.size >= 7 } ?: return false
            listOf(frame.payload[0], epoch, device, blob, Cbor.Null, tag, frame.payload[5], Cbor.Uint(0u), frame.payload[6])
        }
        val rows = Cbor.of(Cbor.Items(row)).encoded
        return try {
            core.run { if (frame.op == Frame.HANDSHAKE) it.groupApply(group.bytes, rows, none, seq) else it.groupApply(group.bytes, none, rows, seq) }
            true
        } catch (e: DillaError) {
            if (e == CoreDispatcher.SHUT) throw e
            false
        }
    }

    /** The server keeps what a device has not read, so it is told how far this one came. */
    private suspend fun saveCursor(group: Id) {
        if (membership.row(group)?.state != ACTIVE) return
        val body = core.run { it.cursorBody(group.bytes) }
        val (seq, epoch) = (Cbor.decode(body) as? Cbor.Items ?: return).items(2)
        connection.ask("POST", "/v1/groups/${group.hex}/cursor", body)
        core.run { it.cursorAcked(group.bytes, seq.uint(), epoch.uint()) }
    }

    /**
     * Before the connection is ended on purpose, and beside whatever is under way: the store says how far each group came. What
     * fails is saved the next time, and never keeps the connection from ending.
     */
    suspend fun saveCursors() = try {
        for (group in groups()) try { saveCursor(group) } catch (_: DillaError) { }
    } catch (_: DillaError) {
    }
}
