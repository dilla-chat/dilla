package chat.dilla.m0.client

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.ClassRule
import org.junit.Rule
import org.junit.Test
import org.junit.rules.Timeout
import java.util.concurrent.CopyOnWriteArrayList

/**
 * A phone in a call with the desktop and a third person. The call groups, the server and its sound server are real. The phone
 * sends no sound: that is m0-calls-ffi's.
 */
class CallsTest {
    companion object {
        @JvmField @ClassRule val world = World("M0_SYNC_SECRETS", keepsTime = true, calls = true)
        private val phone by lazy { runBlocking { Phone(world.secret("server"), world).also { it.signIn() } } }
        private lateinit var voice: ByteArray
        private const val REGISTER = "POST /v1/groups"
        private const val ENTER = "/resync"

        /** `call_ring` in protocol/02: `[call, channel, user, state, expires]`. */
        private const val RING = 53
    }

    @get:Rule val limit: Timeout = Timeout.seconds(100)
    private val client get() = phone.client
    private val script get() = phone.script
    private val seats = mutableListOf<CallSeat>()

    @Before fun connected(): Unit = runBlocking {
        client.connect()
        voice = client.servers().single().voice.single().id
        script.asked.clear()
    }

    /**
     * The call ends for the server too, or the next test finds it. So one goes after the other: who asks to be taken out needs a
     * member that stays and commits it.
     */
    @After fun over(): Unit = runBlocking {
        script.incoming = { frame, _ -> listOf(frame) }
        try {
            seats.forEach { client.leaveCall(it) }
            if (inCall) eventually { desktop("epoch")["people"].asInt == 1 }
        } finally {
            desktop("hang_up")
            phone.restart()
        }
    }

    private var inCall = false
    private fun call() = desktop("call").also { inCall = true }
    private suspend fun join() = client.joinCall(voice).also { seats.add(it) }

    private suspend fun calls() = phone.core { it.groups() }.filter { it.kind == 1uL && it.state < 4uL }
    private suspend fun epoch(seat: CallSeat) = calls().single { it.groupId.contentEquals(seat.group) }.epoch
    private fun desktop(op: String) = world.desktop("""{"op":"$op"}""")

    /** Both have the call's group at the same epoch, with so many people in it, the desktop by its key. */
    private suspend fun agree(seat: CallSeat, people: Int) = eventually {
        val theirs = desktop("epoch")
        theirs["people"].asInt == people && theirs["epoch"].asLong.toULong() == epoch(seat)
    }

    @Test fun theFirstOneInRegistersTheCallGroup(): Unit = runBlocking {
        val seat = join()
        assertTrue(REGISTER in script.asked)
        call()
        agree(seat, 2)
    }

    @Test fun aLaterOneJoinsByExternalCommit(): Unit = runBlocking {
        call()
        val seat = join()
        assertFalse(REGISTER in script.asked)
        assertEquals(1, script.asked.count { it.endsWith(ENTER) })
        assertTrue(seat.url.startsWith("ws"))
        assertEquals(3, seat.token.split(".").size)
        // It does nothing until the call is live, and answers the same.
        assertTrue(script.asked.indexOfFirst { it.endsWith("/afk/activity") } > script.asked.indexOfFirst { it.endsWith("/calls") })
        agree(seat, 2)
    }

    @Test fun aThirdPersonMovesTheEpochTwice(): Unit = runBlocking {
        val seat = join()
        call()
        agree(seat, 2)
        // What the core has when the app hears of it.
        val moved = CopyOnWriteArrayList<ULong>()
        client.onCallCommit { group -> if (group.contentEquals(seat.group)) moved.add(seat.core.groups().single { it.groupId.contentEquals(group) }.epoch) }
        val before = epoch(seat)
        desktop("third_join")
        agree(seat, 3)
        eventually { moved.contains(before + 1u) }
        desktop("third_leave")
        agree(seat, 2)
        eventually { moved.contains(before + 2u) }
    }

    @Test fun leavingForgetsTheGroup(): Unit = runBlocking {
        call()
        val seat = join()
        agree(seat, 2)
        client.leaveCall(seat)
        assertEquals(0, calls().size)
        eventually { desktop("epoch")["people"].asInt == 1 }
    }

    @Test fun aRingStandsUntilItIsOver(): Unit = runBlocking {
        val rung = CompletableDeferred<ByteArray>()
        script.incoming = { frame, _ -> if (frame.op == RING) rung.complete(frame.payload[1].bytes(16)); listOf(frame) }
        desktop("ring")
        val direct = rung.await()
        assertTrue(client.ringStillStands(direct))
        desktop("hang_up")
        assertFalse(client.ringStillStands(direct))
    }

    @Test fun nobodyElseInItEndsTheCall(): Unit = runBlocking {
        val seat = join()
        client.leaveCall(seat)
        assertEquals(0, calls().size)
        assertFalse(client.ringStillStands(voice))
        assertFalse(script.asked.any { it.endsWith("/proposal") })
    }

    @Test fun aRefusedJoinLeavesNothing(): Unit = runBlocking {
        call()
        for (route in listOf(ENTER, "/calls")) {
            script.incoming = { frame, asked -> listOf(if (asked?.endsWith(route) == true) script.refusal(frame, 403) else frame) }
            assertEquals(DillaError(Origin.INSTANCE, "E_TEST"), failure { join() })
            assertEquals(0, calls().size)
        }
        script.incoming = { frame, _ -> listOf(frame) }
        eventually { desktop("epoch")["people"].asInt == 1 }
    }

    /**
     * The phone's commit tells the others that it is there, so it knows first who they are. This one is new, and nobody's list can
     * be read.
     */
    @Test fun nobodyIsJoinedWhomTheCoreDoesNotKnow(): Unit = runBlocking {
        call()
        val new = Phone(world.secret("server"), world).also { it.signIn() }
        try {
            new.wire.faults.addAll(List(500) { "GET /v1/users/" to Wire.refused(403) })
            new.client.connect()
            new.script.asked.clear()
            val why = failure { new.client.joinCall(voice) }
            assertTrue("$why", why is DillaError && why.origin == Origin.CORE)
            assertFalse(new.script.asked.any { it.endsWith(ENTER) })
            assertEquals(0, new.core { it.groups() }.count { it.kind == 1uL && it.state < 4uL })
        } finally {
            new.client.disconnect()
        }
    }

    /** The keys are the group's, and the token is the room's. The sound server is asked over TLS if the server is, and over WebSocket. */
    @Test fun aTokenForAnotherRoomIsRefused(): Unit = runBlocking {
        call()
        for ((place, other, code) in listOf(
            Triple(1, Cbor.Bytes(ByteArray(16) { 7 }), "E_OTHER_GROUP"), Triple(2, Cbor.Text("http://127.0.0.1:1"), "E_INSECURE"),
        )) {
            script.incoming = { frame, asked ->
                val changed = if (asked?.endsWith("/calls") != true) null else
                    Cbor.decode(frame.payload[2].bytes()).items(4).mapIndexed { i, was -> if (i == place) other else was }
                listOf(changed?.let { script.answer(frame, 200, Cbor.Items(it)) } ?: frame)
            }
            assertEquals(DillaError(code), failure { join() })
            assertEquals(0, calls().size)
        }
        script.incoming = { frame, _ -> listOf(frame) }
        eventually { desktop("epoch")["people"].asInt == 1 }
    }

    /** The server did not end the call, and did not say why. The phone goes all the same, and the others stop writing to it. */
    @Test fun aLeaveTheServerFailedAtTakesThePhoneOut(): Unit = runBlocking {
        call()
        val seat = join()
        agree(seat, 2)
        script.incoming = { frame, asked -> listOf(if (asked?.startsWith("DELETE /v1/calls/") == true) script.refusal(frame, 500) else frame) }
        assertEquals(DillaError(Origin.INSTANCE, "E_TEST"), failure { client.leaveCall(seat) })
        assertTrue(script.asked.any { it.endsWith("/proposal") })
        assertEquals(0, calls().size)
        eventually { desktop("epoch")["people"].asInt == 1 }
    }

    @Test fun aCallGoesOnOverANewConnection(): Unit = runBlocking {
        call()
        val seat = join()
        agree(seat, 2)
        val moved = CopyOnWriteArrayList<ULong>()
        client.onCallCommit { moved.add(seat.core.groups().single { row -> row.groupId.contentEquals(it) }.epoch) }
        val before = epoch(seat)
        script.unreachable = 3
        script.cut()
        desktop("third_join")
        agree(seat, 3)
        eventually { before + 1u in moved }
        desktop("third_leave")
    }

    @Test fun aCallThePhoneWasKilledInIsJoinedAnew(): Unit = runBlocking {
        call()
        agree(join(), 2)
        phone.restart()
        client.connect()
        val seat = join()
        agree(seat, 2)
    }
}
