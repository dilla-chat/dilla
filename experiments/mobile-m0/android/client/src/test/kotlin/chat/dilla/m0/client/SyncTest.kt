package chat.dilla.m0.client

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.joinAll
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.ClassRule
import org.junit.Rule
import org.junit.Test
import org.junit.rules.Timeout
import uniffi.m0_core_ffi.RemovalEntry
import uniffi.m0_core_ffi.TimelineRow
import uniffi.m0_core_ffi.shortHash
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch

/**
 * One phone and a desktop in one channel. The server and the messages are real, and a script stands between the phone and the
 * server. The desktop knows what was sent, so it is what a phone's ledger is held against.
 */
class SyncTest {
    companion object {
        @JvmField @ClassRule val world = World("M0_SYNC_SECRETS", keepsTime = true)

        /** One device for all tests: an account holds eight. */
        private val phone by lazy { runBlocking { Phone(world.secret("server"), world).also { it.signIn() } } }
        private lateinit var group: ByteArray
        private lateinit var channel: ByteArray
        private const val POST = "POST /v1/groups/"
    }

    @get:Rule val limit: Timeout = Timeout.seconds(100)
    private val script get() = phone.script

    @Before fun connected(): Unit = runBlocking {
        phone.client.connect()
        val room = phone.client.servers().single().channels.single()
        group = checkNotNull(room.group)
        channel = room.id
    }

    @After fun left(): Unit = runBlocking {
        script.incoming = { frame, _ -> listOf(frame) }
        script.outgoing = { true }
        script.unreachable = 0
        phone.wire.faults.clear()
        script.patience = Patience(first = 50)
        phone.rows = 256
        phone.restart()
        script.asked.clear()
    }

    private fun desktopSends(n: Int = 1) = world.desktop("""{"op":"send","n":$n}""")

    private suspend fun shown(): List<TimelineRow> = phone.client.timeline(group).filter { it.status != 1uL && it.msgId != null }

    /**
     * What check-b.mjs compares: place, short hash and state. A message that was deleted before the phone read it came without its
     * content, so the phone knows its place and not its id. The desktop knows both and misses it here.
     */
    private suspend fun agrees(): Boolean {
        val entries = try { shown() } catch (e: DillaError) { if (e == DillaError("E_REMOVALS_UNREAD")) return false else throw e }.map {
            val edited = it.status == 0uL && it.editedSeq != 0uL
            val hash = shortHash(if (edited) it.body.toByteArray() else it.msgId!!).hex()
            """[${it.seq},"$hash","${if (it.status == 2uL) "deleted" else if (edited) "edited" else "live"}"]"""
        }
        val empty = phone.client.timeline(group).count { it.status == 2uL && it.msgId == null }
        val verdict = world.desktop("""{"op":"compare","shown":[${entries.joinToString(",")}]}""")
        return verdict["missing"].asInt == empty && listOf("doubled", "out_of_order", "stale", "unknown").all { verdict[it].asInt == 0 }
    }

    private suspend fun agreesSoon() {
        val end = System.nanoTime() + 30_000_000_000
        while (!agrees()) {
            assertTrue("the ledgers differ after 30 s", System.nanoTime() < end)
            delay(100)
        }
    }

    private fun askedFor(what: String) = script.asked.count { it.contains(what) }
    private fun posts() = script.asked.count { it.startsWith(POST) && it.endsWith("/message") }

    @Test fun bothSidesReadEachOther(): Unit = runBlocking {
        desktopSends(3)
        agreesSoon()
        repeat(3) { phone.client.send("text $it", channel) }
        agreesSoon()
        assertEquals(6, shown().size.coerceAtMost(6))
        world.desktop("""{"op":"edit","which":"newest"}""")
        world.desktop("""{"op":"delete","which":"oldest"}""")
        agreesSoon()
    }

    @Test fun aLiveFrameBelowNextSeqIsDropped(): Unit = runBlocking {
        val live = CompletableDeferred<Frame>()
        script.incoming = { frame, _ -> if (frame.op == Frame.MESSAGE) live.complete(frame); listOf(frame) }
        desktopSends()
        val seen = live.await()
        agreesSoon()
        script.asked.clear()
        script.say(seen)
        script.say(seen)
        desktopSends()
        agreesSoon()
        assertEquals("pages read", 0, askedFor("/messages?"))
    }

    @Test fun aGapStartsACatchUpAndAppliesOnce(): Unit = runBlocking {
        var lost = 0
        script.asked.clear()
        script.incoming = { frame, _ -> if (frame.op == Frame.MESSAGE && lost++ < 2) emptyList() else listOf(frame) }
        val before = shown().size
        desktopSends(3)
        agreesSoon()
        assertEquals(before + 3, shown().size)
        assertEquals("catch-ups", 1, askedFor("/messages?"))
    }

    /** The server has the message, and the phone does not know it: with the connection gone, and with it still there. */
    @Test fun anAnswerLostOnSendDoesNotPostTwice(): Unit = runBlocking {
        for (cut in listOf(true, false)) {
            script.patience = Patience(answer = 1_000, echo = 1_000, first = 50)
            phone.restart()
            phone.client.connect()
            script.asked.clear()
            var lost = false
            script.incoming = { frame, route ->
                val answer = route?.endsWith("/message") == true && !lost
                if (answer) lost = true
                if (answer && cut) script.cut()
                // Its echo does not come either.
                if (answer || frame.op == Frame.MESSAGE) emptyList() else listOf(frame)
            }
            val before = shown().size
            phone.client.send("once", channel)
            assertTrue(lost)
            assertEquals("posted, cut $cut", 1, posts())
            agreesSoon()
            assertEquals(before + 1, shown().size)
        }
    }

    /** The server has the first text and the phone does not know it. While the look for it fails, what is typed next waits too. */
    @Test fun aTextIsStoredOnceThoughTheLookForItFails(): Unit = runBlocking {
        for ((answers, killed) in listOf(listOf(503) to false, listOf(503) to true, listOf(403) to false, listOf(503, 403) to false)) {
            val left = ArrayDeque(answers)
            script.patience = Patience(echo = 100, first = 50)
            phone.restart()
            phone.client.connect()
            script.asked.clear()
            var lost = false
            var fails = true
            script.incoming = { frame, route ->
                when {
                    route?.endsWith("/message") == true && !lost -> { lost = true; script.cut(); emptyList() }
                    route?.contains("/messages?") == true && lost && fails ->
                        listOf(script.refusal(frame, if (left.size > 1) left.removeFirst() else left.first()))
                    else -> listOf(frame)
                }
            }
            val typed = List(4) { "$answers $killed $it" }
            val sending = ArrayList<Job>()
            fun type(n: Int) { sending += launch(Dispatchers.Default) { failure { phone.client.send(typed[n], channel) } } }

            type(0)
            eventually { lost && askedFor("/messages?") > 0 }
            if (killed) { phone.restart(); phone.client.connect() }
            for (n in 1..2) {
                val looks = askedFor("/messages?")
                type(n)
                eventually { askedFor("/messages?") > looks + if (left.first() == 503) 1 else 0 }
            }
            fails = false
            type(3)
            eventually { failure { shown() } == null && shown().takeLast(4).map { it.body } == typed }
            assertEquals("posts, $answers, killed $killed", 4, posts())
            agreesSoon()
            sending.joinAll()
        }
    }

    /** Somebody deletes older messages while the look for a text fails. That has the group settled, and is no reason to send. */
    @Test fun aNoticeDuringAFailedLookSendsNothingTwice(): Unit = runBlocking {
        desktopSends(3)
        agreesSoon()
        val before = shown().size
        script.patience = Patience(echo = 100, first = 50)
        phone.restart()
        phone.client.connect()
        script.asked.clear()
        var lost = false
        var fails = true
        script.incoming = { frame, route ->
            when {
                route?.endsWith("/message") == true && !lost -> { lost = true; script.cut(); emptyList() }
                route?.contains("/messages?") == true && lost && fails -> listOf(script.refusal(frame, 503))
                else -> listOf(frame)
            }
        }
        val sending = launch(Dispatchers.Default) { failure { phone.client.send("once", channel) } }
        eventually { lost && askedFor("/messages?") > 0 }
        repeat(3) {
            val (feeds, looks) = askedFor(feed) to askedFor("/messages?")
            world.desktop("""{"op":"delete","which":"newest"}""")
            // The notice was followed, and the wait for an echo is over.
            eventually { askedFor(feed) > feeds && askedFor("/messages?") > looks + 1 }
        }
        assertEquals("posts while the look fails", 1, posts())
        fails = false
        sending.join()
        agreesSoon()
        assertEquals(1, posts())
        eventually { failure { shown() } == null } // A look may still be under way, and hides the group.
        assertEquals(before + 1, shown().size)
    }

    /** The server never had it. It is looked for, and then sent again. */
    @Test fun aSendThatNeverArrivedIsSentAgain(): Unit = runBlocking {
        for (cut in listOf(true, false)) {
            script.patience = Patience(answer = 1_000, echo = 200, first = 50)
            phone.restart()
            phone.client.connect()
            script.asked.clear()
            var lost = false
            script.outgoing = { route ->
                val first = route.endsWith("/message") && !lost
                if (first) lost = true
                if (first && cut) script.cut()
                !first
            }
            val before = shown().size
            phone.client.send("again", channel)
            assertEquals("posted, cut $cut", 2, posts())
            assertTrue("looked for it twice", askedFor("/messages?") >= 2)
            agreesSoon()
            assertEquals(before + 1, shown().size)
        }
    }

    /** Whatever the phone was asking for when it was closed. */
    @Test fun closingInTheMiddleOfAPageLosesNothing(): Unit = runBlocking {
        var at = 0
        while (true) {
            phone.client.disconnect()
            desktopSends(2)
            var asked = 0
            var closing: Job? = null
            script.incoming = { frame, route ->
                if (route != null && asked++ == at) closing = launch { phone.client.disconnect() }
                listOf(frame)
            }
            val ended = failure { phone.client.connect() }
            closing?.join() ?: break
            if (ended != null) assertEquals(CoreDispatcher.SHUT, ended)
            at++
        }
        println("closed at each of $at answers")
        assertTrue(at > 5)
        agreesSoon()
    }

    /** More than one page can hold, with another device's way into the group in the middle of it. */
    @Test fun aLongAbsenceIsCaughtUpPageByPage(): Unit = runBlocking {
        desktopSends()
        agreesSoon()
        phone.client.disconnect()
        desktopSends(5)
        Phone(world.secret("server"), world).run {
            signIn()
            client.connect()
            client.disconnect()
        }
        desktopSends(5)
        phone.rows = 3
        phone.restart()
        script.asked.clear()
        phone.client.connect()
        assertTrue(agrees())
        assertEquals(0, script.asked.count { it.contains("/messages?") && !it.endsWith("&limit=3") })
        assertTrue("${askedFor("/messages?")} pages", askedFor("/messages?") >= 4)
    }

    /** A phone that was away does not know what was removed, so it says nothing before it does. */
    @Test fun aRemovalFeedIsReadBeforeAGroupIsShown(): Unit = runBlocking {
        phone.client.disconnect()
        desktopSends()
        val reached = CompletableDeferred<Unit>()
        val go = CompletableDeferred<Unit>()
        script.incoming = { frame, route -> if (route?.contains(feed) == true) { reached.complete(Unit); go.await() }; listOf(frame) }
        val connecting = async { phone.client.connect() }
        reached.await()
        assertEquals(unread, failure { phone.client.timeline(group) })
        go.complete(Unit)
        connecting.await()
        agreesSoon()

        // A feed that cannot be read, or that hides an entry: every way to it says no.
        val proof = Cbor.Items(List(8) { Cbor.Bytes(ByteArray(16)) }) // One the client can read, so that only the gap is wrong.
        val gap = Cbor.of(Cbor.of(Cbor.of(Cbor.Uint(1000u), Cbor.Bytes(proof.encoded), Cbor.Bytes(ByteArray(64)), Cbor.Uint(1u))), Cbor.Uint(1000u))
        val refusal = Cbor.of(Cbor.Text("E_UNAVAILABLE"), Cbor.Text(""), Cbor.Null)
        for ((status, body, error) in listOf(
            Triple(503uL, refusal, DillaError(Origin.INSTANCE, "E_UNAVAILABLE")), Triple(200uL, gap, DillaError("E_DECODE")),
        )) {
            script.incoming = { frame, route ->
                listOf(if (route?.contains(feed) == true) Frame(frame.op, null, listOf(frame.payload[0], Cbor.Uint(status), Cbor.Bytes(body.encoded))) else frame)
            }
            assertEquals(error, failure { phone.client.bringUpToDate(group) })
            assertEquals(unread, failure { phone.client.timeline(group) })
            script.incoming = { frame, _ -> listOf(frame) }
            assertTrue(phone.client.bringUpToDate(group).isNotEmpty())
        }
    }

    /**
     * A moderator removes a message that the phone showed before it went away, and one it never had. The feed names both, with
     * proofs by a device the phone has to look up. Then a third while it is there.
     */
    @Test fun whatAModeratorRemovedIsRemoved(): Unit = runBlocking {
        fun removed() = world.desktop("""{"op":"remove","which":"newest"}""")
        phone.client.send("removed", channel)
        agreesSoon()
        val place = shown().last().seq
        phone.client.disconnect()
        removed()
        assertEquals(0uL, shown().first { it.seq == place }.status) // Nobody could tell it.
        world.desktop("""{"op":"send","n":1,"other":true}""")
        removed()
        script.incoming = { frame, _ -> if (frame.op == Frame.DELETED) emptyList() else listOf(frame) }
        phone.client.connect()
        assertEquals(listOf(2uL, 2uL), phone.client.timeline(group).takeLast(2).map { it.status })
        assertEquals("", shown().first { it.seq == place }.body)
        agreesSoon()

        // Read from where the feed was left, and by its notice.
        phone.client.send("removed", channel)
        agreesSoon() // The desktop has it.
        script.incoming = { frame, _ -> listOf(frame) }
        removed()
        agreesSoon()
        assertEquals(2uL, shown().last().status)
    }

    /**
     * Two moderators whose removal the phone reads when they have left. One it had seen, and that one signs with a device made
     * since, so the phone has to ask for the newer list. The other came and went meanwhile: nothing can be checked then, and the
     * message is hidden all the same.
     */
    @Test fun aModeratorWhoHasLeftIsBelieved(): Unit = runBlocking {
        val entries = CopyOnWriteArrayList<RemovalEntry>()
        script.incoming = { frame, route ->
            if (route?.contains(feed) == true) Cbor.decode(frame.payload[2].bytes()).items(2)[0].items().forEach {
                val (revision, proof, signature, accepted) = it.items(4)
                entries.add(RemovalEntry(revision.uint(), proof.bytes(), signature.bytes(64), accepted.uint()))
            }
            listOf(frame)
        }
        for (seen in listOf(true, false)) {
            val name = "moderator$seen"
            if (!seen) phone.client.disconnect()
            world.desktop("""{"op":"moderator","name":"$name"}""")
            if (seen) {
                desktopSends()
                agreesSoon()
                phone.client.disconnect()
            }
            val before = shown().last().seq
            world.desktop("""{"op":"remove","by":"$name","device":"${if (seen) "new" else "same"}"}""")
            entries.clear()
            phone.client.connect()
            val removed = phone.client.timeline(group).last()
            assertTrue(removed.seq > before)
            assertEquals(2uL, removed.status)
            agreesSoon()
            // The list the core has of who signed. The new device came with the second.
            val version = suspend { phone.core { it.removalActorHistoryVersion(group, entries.last()) } }
            if (seen) assertEquals(2uL, version()) else assertEquals(DillaError(Origin.CORE, "E_CORE_INPUT"), failure { version() })
        }
    }

    /**
     * Whatever the server says about a moderator's list, the channel opens, and what they removed is not shown. It waits a little
     * for an answer that may still come. `known`: the phone has a list of theirs, and they signed with a newer device.
     */
    @Test fun noListClosesAChannelForGood() = opensWhatever(
        true, Wire.Fault.Failed(DillaError("E_DEVICE_LIST_STALE")) to 200, Wire.refused(503) to 200, Wire.refused(503) to 1,
    )

    @Test fun norDoOtherPeoplesLists() = opensWhatever(false, Wire.refused(404) to 200, Wire.refused(503) to 200)

    private fun opensWhatever(known: Boolean, vararg cases: Pair<Wire.Fault, Int>): Unit = runBlocking {
        for ((case, which) in cases.withIndex()) {
            val (fault, times) = which
            val n = "$known$case"
            script.patience = Patience(first = 50)
            phone.restart()
            if (known) phone.client.connect()
            world.desktop("""{"op":"moderator","name":"lists$n"}""")
            if (known) {
                desktopSends()
                agreesSoon()
                phone.client.disconnect()
            }
            var entry: RemovalEntry? = null
            script.incoming = { frame, route ->
                if (route?.contains(feed) == true) Cbor.decode(frame.payload[2].bytes()).items(2)[0].items().lastOrNull()?.let {
                    val (revision, proof, signature, accepted) = it.items(4)
                    // One refusal, and of the list that is asked for because of this entry.
                    if (times == 1 && entry == null) phone.wire.faults.add("GET /v1/users/" to fault)
                    entry = RemovalEntry(revision.uint(), proof.bytes(), signature.bytes(64), accepted.uint())
                }
                listOf(frame)
            }
            world.desktop("""{"op":"remove","by":"lists$n","device":"${if (known) "new" else "same"}"}""")
            if (times > 1) phone.wire.faults.addAll(List(times) { "GET /v1/users/" to fault })
            phone.client.connect()
            eventually { failure { shown() } == null }
            assertEquals("case $n", 2uL, phone.client.timeline(group).last().status)
            if (times == 1) assertEquals(2uL, phone.core { it.removalActorHistoryVersion(group, entry!!) }) // It was waited for.
            phone.wire.faults.clear()
            script.incoming = { frame, _ -> listOf(frame) }
            phone.restart()
            phone.client.connect()
            agreesSoon()
        }
    }

    /** The phone is new, and who removed something is in the group. Their list may still come, and is waited for a little. */
    @Test fun aMembersListIsNotWaitedForForever(): Unit = runBlocking {
        phone.client.send("removed", channel)
        agreesSoon()
        world.desktop("""{"op":"remove","which":"newest"}""")
        val new = Phone(world.secret("server"), world).also { it.signIn() }
        try {
            new.wire.faults.addAll(List(500) { "GET /v1/users/" to Wire.refused(503) })
            new.client.connect()
            assertEquals(DillaError("E_REMOVALS_UNREAD"), failure { new.client.timeline(group) })
            eventually { failure { new.client.timeline(group) } == null }
        } finally {
            new.client.disconnect()
        }
    }

    /** The first entry of a page cannot be checked, for a reason of its own. The moderator's list is fetched for the next one. */
    @Test fun anEntryWithAFaultCostsItselfOnly(): Unit = runBlocking {
        repeat(2) { phone.client.send("removed $it", channel) }
        agreesSoon()
        var notices = 0
        var entries = 0
        script.incoming = { frame, route ->
            when {
                frame.op == Frame.DELETED && notices++ == 0 -> emptyList()
                route?.contains(feed) == true -> {
                    val (rows, last) = Cbor.decode(frame.payload[2].bytes()).items(2)
                    entries = rows.items().size
                    // Accepted after it had run out.
                    val changed = rows.items().mapIndexed { i, row -> if (i == 0) Cbor.Items(row.items().take(3) + Cbor.Uint(1uL shl 62)) else row }
                    listOf(script.answer(frame, 200, Cbor.of(Cbor.Items(changed), last)))
                }
                else -> listOf(frame)
            }
        }
        world.desktop("""{"op":"remove","which":"newest"}""")
        eventually { notices == 1 }
        phone.wire.seen.clear()
        world.desktop("""{"op":"remove","which":"newest"}""")
        eventually { entries == 2 && failure { shown() } == null }
        assertEquals(listOf(2uL, 2uL), phone.client.timeline(group).takeLast(2).map { it.status })
        assertTrue(phone.wire.seen.any { it.contains("/device-list") })
    }

    /** The message itself got lost on the way, so there is nothing to delete yet. */
    @Test fun aNoticeAboutAMessageThePhoneLacksIsFollowed(): Unit = runBlocking {
        desktopSends()
        agreesSoon()
        script.incoming = { frame, _ -> if (frame.op == Frame.MESSAGE) emptyList() else listOf(frame) }
        val before = phone.client.timeline(group).last().seq
        world.desktop("""{"op":"send","n":1,"other":true}""")
        world.desktop("""{"op":"remove","which":"newest"}""")
        eventually { failure { phone.client.timeline(group) } == null && phone.client.timeline(group).last().let { it.seq > before && it.status == 2uL } }
        agreesSoon()
    }

    /** Whatever ends a connection, another one is made: later each time, and never at the same moment as everybody else's. */
    @Test fun aConnectionThatEndsIsMadeAgain(): Unit = runBlocking {
        script.opened.clear()
        script.unreachable = 4
        script.cut()
        desktopSends()
        // It waits in the store meanwhile.
        phone.client.send("later", channel)
        agreesSoon()
        val waits = script.opened.zipWithNext { a, b -> (b - a) / 1_000_000 }
        assertEquals(4, waits.size)
        waits.forEachIndexed { i, ms -> assertTrue("$waits", ms >= 100L shl i) }
        // And after each of the next ones, however it was ended.
        for (code in listOf("E_CLOSED_4000", "E_CLOSED_4010", "E_TOO_LARGE")) {
            val before = script.opened.size
            script.end(DillaError(Origin.INSTANCE, code))
            eventually { script.opened.size > before && failure { phone.client.servers() } == null }
        }
        desktopSends()
        agreesSoon()
    }

    /** Closed while the request is out, and while it waits to look for the message again. */
    @Test fun aMessageThatDidNotGetOutWaitsForTheNextConnection(): Unit = runBlocking {
        for (looking in listOf(false, true)) {
            script.patience = if (looking) Patience(answer = 200, echo = 60_000) else Patience()
            phone.restart()
            phone.client.connect()
            script.asked.clear()
            val before = shown().size
            script.outgoing = { route -> !route.endsWith("/message") }
            val sending = async { failure { phone.client.send("queued", channel) } }
            eventually { if (looking) askedFor("/messages?") > 0 && failure { phone.client.timeline(group) } == null else posts() > 0 }
            phone.client.disconnect()
            assertEquals(DillaError("E_QUEUED"), withTimeout(5_000) { sending.await() })
            assertEquals(DillaError("E_OFFLINE"), failure { phone.client.send("offline", channel) })
            assertEquals(DillaError("E_OFFLINE"), failure { phone.client.bringUpToDate(group) })
            // What it has is there without a connection.
            assertEquals(before, shown().size)
            script.outgoing = { true }
            script.patience = Patience(echo = 100)
            phone.restart()
            phone.client.connect()
            eventually { posts() == 2 }
            agreesSoon()
            assertEquals(before + 1, shown().size)
        }
    }

    /** Each one is a request, and in a large server there are many: not with every message. */
    @Test fun aDeviceListIsReadOnce(): Unit = runBlocking {
        fun read() = phone.wire.seen.count { it.contains("/device-list") }
        assertTrue(read() > 0)
        val before = read()
        desktopSends(3)
        phone.client.send("text", channel)
        phone.client.bringUpToDate(group)
        agreesSoon()
        assertEquals(before, read())
    }

    @Test fun aSessionThatRanOutIsReplaced(): Unit = runBlocking {
        phone.client.disconnect()
        val old = phone.core { it.sessionStore("A".repeat(43), 4_000_000_000u, 4_000_000_000u); "A".repeat(43) }
        phone.client.connect()
        assertTrue(phone.token() != old)
        agreesSoon()
        // And not without end, when the server takes none.
        phone.client.disconnect()
        script.incoming = { frame, _ -> if (frame.op == Frame.READY) throw DillaError(Origin.INSTANCE, "E_CLOSED_4003") else listOf(frame) }
        val opened = script.opened.size
        assertEquals(DillaError("E_SESSION_REFUSED"), failure { phone.client.connect() })
        assertEquals(opened + 2, script.opened.size)
    }

    /** Somebody comes and somebody goes. The phone reads the newcomer, and commits as well when it is asked to. */
    @Test fun aGroupThatChangesIsFollowed(): Unit = runBlocking {
        val group = Id(group)
        // The server asks the desktop. A phone that is asked at the same time may win, or lose to it.
        script.incoming = { frame, _ ->
            if (frame.op == Frame.HANDSHAKE && frame.payload[2] == Cbor.Uint(0u)) {
                listOf(frame, Frame(Frame.COMMIT_NEEDED, group, listOf(frame.payload[1], Cbor.of(), Cbor.Uint(2000u), Cbor.Uint(1u))))
            } else listOf(frame)
        }
        val epoch = phone.core { it.groups() }.first { it.communityId != null }.epoch
        script.asked.clear()
        val own = phone.me().userId!!.hex()
        fun readOwn() = phone.wire.seen.count { it.contains("$own/device-list") }
        val before = readOwn()
        // The newcomer's lists cannot be read at first, and nothing else happens in the group that would make the phone look again.
        phone.wire.faults.addAll(List(3) { "GET /v1/users/" to Wire.refused(503) })
        world.desktop("""{"op":"add_member"}""")
        eventually(20) { phone.wire.faults.isEmpty() && Cbor.decode(phone.core { it.pendingLeaves() }).items().all { it.items(5)[3].uint() > 0u } }
        // Another device of anybody's may be in an old one's place now, so all are looked at again.
        eventually { readOwn() > before }
        world.desktop("""{"op":"remove_member"}""")
        desktopSends()
        agreesSoon()
        phone.client.send("after it", channel)
        agreesSoon()
        assertTrue(phone.core { it.groups() }.first { it.communityId != null }.epoch >= epoch + 2u)
        println("the phone sent ${askedFor("/commit")} commits")
        assertTrue(askedFor("/commit") > 0)
    }

    /** The server was only slow: it stores the message after the phone looked for it in vain. */
    @Test fun aMessageThatArrivesLateIsNotPostedTwice(): Unit = runBlocking {
        script.patience = Patience(answer = 500, echo = 1_500, first = 50)
        phone.restart()
        phone.client.connect()
        script.asked.clear()
        script.outgoing = { route -> !route.endsWith("/message") }
        script.incoming = { frame, route ->
            if (route?.contains("/messages?") == true) launch { delay(300); script.letGo() }
            // Neither the answer nor the echo comes.
            if (frame.op == Frame.MESSAGE) emptyList() else listOf(frame)
        }
        val before = shown().size
        phone.client.send("late", channel)
        assertEquals(1, posts())
        agreesSoon()
        assertEquals(before + 1, shown().size)
    }

    /** What the server answers in place of taking a message, and how often it is asked again. */
    @Test fun aRefusedMessageIsTriedAsOftenAsItIsWorth(): Unit = runBlocking {
        script.patience = Patience(frozen = 200, first = 50)
        phone.restart()
        phone.client.connect()
        suspend fun refused(times: Int, status: Int, code: String, vararg then: Pair<Int, String>): Pair<Throwable?, Int> {
            script.asked.clear()
            script.refusals.addAll(List(times) { status to code } + then)
            return (failure { phone.client.send("refused", channel) } to posts()).also { script.refusals.clear() }
        }
        assertEquals(DillaError("E_NOT_SENT_FORBIDDEN") to 1, refused(1, 403, "E_FORBIDDEN"))
        assertEquals(DillaError("E_NOT_SENT_COMMIT_REQUIRED") to 6, refused(9, 425, "E_COMMIT_REQUIRED"))
        // A group that waited for a commit has moved on after it.
        assertEquals(null to 5, refused(3, 425, "E_COMMIT_REQUIRED", 422 to "E_COMMIT_INVALID"))
        // Nobody spins, however long the server says the same.
        val began = System.nanoTime()
        assertEquals(null to 4, refused(3, 401, "E_UNAUTHENTICATED"))
        assertTrue(System.nanoTime() - began >= 600_000_000)
        assertEquals(null to 2, refused(1, 429, "E_RATE_LIMITED"))
        agreesSoon()
    }

    private val unread = DillaError("E_REMOVALS_UNREAD")
    private val feed = "/moderation/removals"

    /** The phone went back into the group and lost the thread again at once. */
    @Test fun aGroupThatCouldNotBeRepairedIsNotShown(): Unit = runBlocking {
        phone.client.send("soon gone", channel)
        agreesSoon()
        val place = shown().last().seq
        script.asked.clear()
        script.incoming = { frame, route ->
            listOf(if (route?.contains("/handshakes?") != true) frame else {
                val from = route.substringAfter("from=").substringBefore('&').toULong()
                val epoch = phone.core { it.groups() }.first { it.communityId != null }.epoch
                script.answer(frame, 200, Cbor.of(Cbor.of(Cbor.Uint(from), Cbor.Uint(epoch), Cbor.Uint(1u), Cbor.Null, Cbor.Bytes(ByteArray(40)))))
            })
        }
        assertEquals(DillaError("E_OUT_OF_GROUP"), failure { phone.client.bringUpToDate(group) })
        assertEquals(1, askedFor("/resync"))
        assertEquals(NEEDS_RESYNC, phone.core { it.groups() }.first { it.communityId != null }.state)
        assertEquals(unread, failure { phone.client.timeline(group) })
        // The server deletes a message while the group is like that. It says so once.
        val told = CompletableDeferred<Unit>()
        val broken = script.incoming
        script.incoming = { frame, route -> if (frame.op == Frame.DELETED) told.complete(Unit); broken(frame, route) }
        script.ask("DELETE", "/v1/groups/${group.hex()}/messages/$place")
        withTimeout(10_000) { told.await() }
        phone.client.servers() // Asked and answered after it.
        phone.client.disconnect()
        assertEquals(unread, failure { phone.client.timeline(group) })
        // Another connection, and it is well again.
        script.incoming = { frame, _ -> listOf(frame) }
        phone.client.connect()
        assertEquals(2uL, phone.client.timeline(group).first { it.seq == place }.status)
    }

    /** The phone was told that something is deleted. The connection ends as it asks what, and before it could ask. */
    @Test fun aNoticeOutlivesItsConnection(): Unit = runBlocking {
        for (busy in listOf(false, true)) {
            phone.client.send("soon gone", channel)
            val seq = shown().last().seq
            val told = CompletableDeferred<Unit>()
            script.outgoing = { route -> !(busy && route.endsWith("/message")) }
            script.incoming = { frame, route ->
                if (frame.op == Frame.DELETED) told.complete(Unit)
                if (route?.contains(feed) == true) { script.unreachable = Int.MAX_VALUE; script.cut(); emptyList() } else listOf(frame)
            }
            script.asked.clear()
            // One thing at a time: this waits for its answer, and the notice waits for this.
            val sending = async { if (busy) failure { phone.client.send("text", channel) } }
            if (busy) eventually { posts() == 1 }
            script.ask("DELETE", "/v1/groups/${group.hex()}/messages/$seq")
            withTimeout(10_000) { told.await() }
            if (busy) { script.unreachable = Int.MAX_VALUE; script.cut() }
            eventually { failure { phone.client.servers() } == DillaError("E_OFFLINE") }
            assertEquals("busy $busy", unread, failure { phone.client.timeline(group) })
            phone.client.disconnect()
            assertEquals("busy $busy", unread, failure { phone.client.timeline(group) })
            sending.await()
            script.unreachable = 0
            script.outgoing = { true }
            script.incoming = { frame, _ -> listOf(frame) }
            phone.client.connect()
            agreesSoon()
        }
    }

    /** As soon as there is a connection there is somebody to ask, so nothing is shown before the answer. */
    @Test fun nothingIsShownWhileThePhoneConnects(): Unit = runBlocking {
        desktopSends()
        agreesSoon()
        phone.restart()
        assertTrue(phone.client.timeline(group).isNotEmpty()) // Nobody could tell it otherwise.
        val held = CountDownLatch(1)
        val asked = CompletableDeferred<Unit>()
        script.incoming = { frame, route ->
            // The store is at work on something else for a while.
            if (frame.op == Frame.READY) {
                val busy = CompletableDeferred<Unit>()
                launch(Dispatchers.IO) { phone.client.core.run { busy.complete(Unit); held.await() } }
                busy.await()
            }
            if (route?.contains(feed) == true) asked.await()
            listOf(frame)
        }
        val connecting = async { phone.client.connect() }
        eventually { failure { phone.client.servers() } == null }
        val shown = async(start = CoroutineStart.UNDISPATCHED) { failure { phone.client.timeline(group) } }
        held.countDown()
        assertEquals(unread, shown.await())
        assertEquals(unread, failure { phone.client.timeline(group) })
        asked.complete(Unit)
        connecting.await()
        assertTrue(phone.client.timeline(group).isNotEmpty())
    }

    /** A direct message that only the phone knows. Its id is above a channel's, so it is caught up last. */
    private suspend fun direct(): ByteArray {
        val direct = ByteArray(16) { -1 }
        if (direct.hex() in script.ownGroups) return direct
        script.ownGroups.add(direct.hex())
        val signer = SignIn(phone.http) { 0 }.instance()
        phone.core {
            it.groupCreate(direct, null, ByteArray(16) { 6 }, signer.policy, signer.signer)
            it.groupRegistered(direct, 1u)
        }
        return direct
    }

    /**
     * The phone connects and has caught up its channel. The next group's page never comes, and nobody takes a frame before it
     * does. Meanwhile the server deletes `n` messages of the phone's, and `body` gets their places once the phone was told.
     */
    private suspend fun deletedWhileThePhoneIsBusy(n: Int, flood: Boolean = false, body: suspend (List<ULong>) -> Unit): Unit = coroutineScope {
        repeat(n) { phone.client.send("soon gone", channel) }
        val places = shown().takeLast(n).map { it.seq }
        val next = direct().hex()
        phone.restart()
        val waits = CompletableDeferred<Unit>()
        val told = CompletableDeferred<Unit>()
        val later = CompletableDeferred<Unit>()
        var left = n
        script.incoming = { frame, route ->
            if (frame.op == Frame.DELETED && --left == 0) told.complete(Unit)
            if (told.isCompleted && frame.op == Frame.RESPONSE && frame.payload[0] == Script.OWN) later.complete(Unit)
            if (route?.contains("$next/messages?") == true) { waits.complete(Unit); emptyList() } else listOf(frame)
        }
        val connecting = async { failure { phone.client.connect() } }
        waits.await()
        assertEquals(null, failure { phone.client.timeline(group) })
        // As many as a phone keeps. They come before the next thing the server says.
        if (flood) repeat(4096) { script.say(Frame(Frame.DELETED, Id(group), listOf(Cbor.Uint(1_000_000uL + it.toUInt()), Cbor.Uint(1u)))) }
        if (flood) script.ask("GET", "/v1/communities")
        places.forEach { script.ask("DELETE", "/v1/groups/${group.hex()}/messages/$it") }
        withTimeout(10_000) { told.await() }
        // An answer that comes after the notices says that they are there.
        if (!flood) script.ask("GET", "/v1/communities")
        withTimeout(10_000) { if (flood) connecting.join() else later.await() }
        body(places)
        phone.client.disconnect()
        connecting.await()
        script.incoming = { frame, _ -> listOf(frame) }
    }

    /** Not when its turn comes: that may be a long time after. */
    @Test fun aNoticeCountsWhenItArrives(): Unit = runBlocking {
        deletedWhileThePhoneIsBusy(1) { eventually(5) { failure { phone.client.timeline(group) } == unread } }
    }

    /** What the server deleted for its author is in no feed, and nothing says it twice. */
    @Test fun aNoticeNobodyGotToIsNotForgotten(): Unit = runBlocking {
        lateinit var places: List<ULong>
        deletedWhileThePhoneIsBusy(2) { places = it }
        phone.client.connect()
        assertEquals(listOf(2uL, 2uL), shown().filter { it.seq in places }.map { it.status })
        agreesSoon()
    }

    /** The store cannot take it as the connection ends, and is well again later. */
    @Test fun aDeletionTheStoreCouldNotTakeIsKept(): Unit = runBlocking {
        lateinit var places: List<ULong>
        deletedWhileThePhoneIsBusy(1) { places = it; phone.client.core.shut() }
        assertEquals(unread, failure { phone.client.timeline(group) })
        phone.client.connect()
        assertEquals(listOf(2uL), shown().filter { it.seq in places }.map { it.status })
        agreesSoon()
    }

    /** More than the phone keeps. The connection ends, and the one that was too many is kept too. */
    @Test fun aFloodOfNoticesHidesNone(): Unit = runBlocking {
        lateinit var places: List<ULong>
        deletedWhileThePhoneIsBusy(1, flood = true) {
            places = it
            assertEquals(unread, failure { phone.client.timeline(group) })
        }
        phone.client.connect()
        assertEquals(listOf(2uL), shown().filter { it.seq in places }.map { it.status })
        agreesSoon()
    }

    /** What is wrong with one person's list is no reason not to read the others'. */
    @Test fun oneBrokenListCostsItsOwnerOnly(): Unit = runBlocking {
        fun asked() = phone.wire.seen.filter { it.contains("/device-list") }
        for (code in listOf(null, "E_DECODE", "E_TOO_LARGE")) {
            phone.restart()
            phone.wire.seen.clear()
            if (code != null) phone.wire.faults.add("GET /v1/users/" to Wire.Fault.Failed(DillaError(code)))
            phone.client.connect()
            if (code == null) everybody = asked().toSet().also { assertTrue(it.size > 1) }
            assertTrue("$code: ${asked().toSet().size} of ${everybody.size}", asked().toSet() == everybody) // No ids in a report.
            assertTrue(phone.wire.faults.isEmpty())
        }
    }

    private var everybody = setOf<String>()

    /** Asking each person's list in vain takes as long as there are people. One failure says enough about the network. */
    @Test fun withoutANetworkNotEveryListIsAskedFor(): Unit = runBlocking {
        script.patience = Patience(first = 20_000)
        phone.restart()
        phone.wire.seen.clear()
        phone.wire.faults.addAll(List(20) { "GET /v1/users/" to Wire.Fault.AnswerLost })
        phone.client.connect()
        // Each group has its turn, and each turn ends at the first.
        assertEquals(phone.client.groups().size, phone.wire.seen.count { it.contains("/device-list") })
    }

    /** The group is tried again for another reason, and the message waits for as long as it would have. */
    @Test fun nothingShortensTheWaitForAnEcho(): Unit = runBlocking {
        script.patience = Patience(echo = 2_000, first = 50)
        phone.restart()
        phone.client.connect()
        script.outgoing = { route -> !route.endsWith("/message") }
        val sending = async { phone.client.send("waits", channel) }
        eventually { posts() == 1 }
        var looked = 0L
        var posted = 0L
        phone.wire.faults.add("GET /v1/users/" to Wire.Fault.AnswerLost)
        script.outgoing = { route ->
            if (route.contains("/messages?") && looked == 0L) looked = System.nanoTime()
            if (route.endsWith("/message")) posted = System.nanoTime()
            true
        }
        script.cut()
        sending.await()
        assertTrue(phone.wire.faults.isEmpty())
        val waited = (posted - looked) / 1_000_000
        assertTrue("sent again after $waited ms", waited >= 2_000)
        agreesSoon()
    }

    /** It has no moderators and no feed. */
    @Test fun aDirectMessageWaitsForNoFeed(): Unit = runBlocking {
        val direct = direct()
        phone.restart()
        script.incoming = { frame, route -> listOf(if (route?.contains(feed) == true) script.refusal(frame, 503) else frame) }
        phone.client.connect()
        assertEquals(unread, failure { phone.client.timeline(group) })
        assertEquals(0, phone.client.timeline(direct).size)
        assertEquals(0, phone.client.bringUpToDate(direct).size)
        assertEquals(0, askedFor(direct.hex() + feed))
    }
}
