package chat.dilla.m0.client

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** What a gateway that is not to be trusted can do to a client that connected to it. */
class ConnectionTest {
    private val me = ByteArray(16) { 7 }
    private val wire = listOf(10, 1, 1).map { Cbor.of(Cbor.Uint(it.toULong())) }

    /** Says what a test tells it to. */
    private inner class Server(hello: List<Cbor>, ready: List<Cbor>? = null) : GatewaySocket {
        val says = Channel<ByteArray>(Channel.UNLIMITED)
        val heard = ArrayList<Frame>()
        val shut = CompletableDeferred<Unit>()

        init {
            say(Frame.HELLO, hello)
            if (ready != null) say(Frame.READY, ready)
        }

        fun say(op: Int, payload: List<Cbor>, group: Id? = null) = says.trySend(Frame(op, group, payload, 1u).encoded).isSuccess
        override suspend fun send(frame: ByteArray) { heard.add(Frame.decode(frame)) }
        override suspend fun receive() = says.receive()
        override suspend fun shut() { shut.complete(Unit) }
    }

    private fun hello(versions: List<Cbor> = wire, instance: ByteArray = me, beat: ULong = 30_000u) =
        versions + Cbor.Uint(beat) + Cbor.Uint(131_584u) + Cbor.Bytes(instance) + List(3) { Cbor.Uint(1u) }

    private val ready = listOf(Cbor.Bytes(me), Cbor.Bytes(me), Cbor.Uint(1u), Cbor.Bytes(ByteArray(32))) +
        listOf(10, 1, 1, 0).map { Cbor.Uint(it.toULong()) } + Cbor.of()

    private suspend fun open(server: Server, patience: Patience = Patience()) = Connection.open(server, me, "token", patience)

    @Test fun theTokenGoesToThisInstanceOnlyAndInAKnownVersion(): Unit = runBlocking {
        fun without(at: Int) = wire.toMutableList().also { it[at] = Cbor.of(Cbor.Uint(9u), Cbor.Uint(11u)) }
        for ((hello, code) in listOf(
            hello(instance = ByteArray(16)) to "E_OTHER_INSTANCE", hello(without(0)) to "E_VERSION", hello(without(1)) to "E_VERSION",
            hello(without(2)) to "E_VERSION", hello().take(8) to "E_DECODE", listOf(Cbor.Null) to "E_DECODE",
        )) {
            val server = Server(hello, ready)
            assertEquals(DillaError(code), failure { open(server) })
            assertTrue(code, server.heard.isEmpty())
            assertTrue(server.shut.isCompleted)
        }
        val honest = Server(hello(), ready)
        open(honest).shut()
        assertEquals(listOf(Frame.IDENTIFY), honest.heard.map { it.op })
        // It takes another version than it was offered.
        assertEquals(DillaError("E_VERSION"), failure { open(Server(hello(), ready.toMutableList().also { it[4] = Cbor.Uint(9u) })) })
    }

    @Test fun whyTheServerEndsAConnectionIsItsOwnWord(): Unit = runBlocking {
        val session = listOf(Cbor.Uint(0u), Cbor.Text("reason"))
        val revoked = listOf(Cbor.Uint(0u), Cbor.Text("E_REVOKED"), Cbor.Text("detail"))
        val strange = listOf(Cbor.Uint(0u), Cbor.Text("nobody's code"), Cbor.Text("detail"))
        for ((frame, code) in listOf(
            (Frame.INVALID_SESSION to session) to "E_UNAUTHENTICATED", (Frame.ERROR to revoked) to "E_REVOKED", (Frame.ERROR to strange) to "E_GATEWAY",
            (Frame.RECONNECT to listOf(Cbor.Text("reason"), Cbor.Uint(ULong.MAX_VALUE))) to "E_RECONNECT",
        )) {
            val early = Server(hello()).also { it.say(frame.first, frame.second) }
            assertEquals(DillaError(Origin.INSTANCE, code), failure { open(early) })
            val server = Server(hello(), ready)
            val connection = open(server)
            val asked = async { failure { connection.ask("GET", "/v1/communities") } }
            eventually { server.heard.any { it.op == Frame.REQUEST } }
            server.say(frame.first, frame.second)
            // Whoever waits hears of it, and whoever asks later too.
            val why = asked.await() as DillaError
            assertEquals(DillaError(Origin.INSTANCE, code), why)
            assertEquals(why, failure { connection.ask("GET", "/v1/communities") })
            assertEquals(why, failure { for (it in connection.frames) Unit })
            assertTrue(Patience.asked(why.retryAfterMs) <= 600_000)
            connection.shut()
        }
    }

    @Test fun aServerThatFallsSilentIsLeft(): Unit = runBlocking {
        val server = Server(hello(beat = 0u), ready) // Any number: it would beat without end.
        val connection = open(server)
        assertEquals(DillaError("E_TIMEOUT"), withTimeout(10_000) { failure { for (it in connection.frames) Unit } })
        assertEquals(1, server.heard.count { it.op == Frame.HEARTBEAT })
        connection.shut()
    }

    /** Answers still come through, and somebody is told that frames were lost. */
    @Test fun moreThanAnybodyTakesIsNotKept(): Unit = runBlocking {
        val server = Server(hello(), ready)
        val connection = open(server)
        val group = Id(me)
        repeat(100_000) { server.say(Frame.MESSAGE, listOf(Cbor.Uint(1u)), group) }
        server.say(Frame.RESPONSE, listOf(Cbor.Uint(1u), Cbor.Uint(200u), Cbor.Bytes(byteArrayOf(5))))
        // Everything before the answer was read when it comes. The first may come before the question, and belongs to nobody then.
        val answer = async { connection.ask("GET", "/v1/communities") }
        eventually { server.heard.any { it.op == Frame.REQUEST } }
        server.say(Frame.RESPONSE, listOf(Cbor.Uint(1u), Cbor.Uint(200u), Cbor.Bytes(byteArrayOf(5))))
        assertEquals(1, answer.await().size)
        assertTrue(connection.missed.get())
        var kept = 0
        while (connection.frames.tryReceive().isSuccess) kept++
        assertEquals(256, kept)
        connection.shut()
    }

    @Test fun nonsenseEndsAConnectionWithACode(): Unit = runBlocking {
        val frames = listOf(
            byteArrayOf(), byteArrayOf(0), Cbor.of().encoded, Cbor.of(Cbor.Uint(60u), Cbor.Null, Cbor.Null, Cbor.Null).encoded,
            Frame(Frame.RESPONSE, null, listOf()).encoded, Frame(Frame.RESPONSE, null, listOf(Cbor.Null, Cbor.Null, Cbor.Null)).encoded,
            Cbor.of(Cbor.Uint(19u), Cbor.Uint(1u), Cbor.Bytes(ByteArray(3)), Cbor.of()).encoded,
        )
        for (frame in frames) {
            val server = Server(hello(), ready)
            val connection = open(server)
            server.says.trySend(frame)
            assertEquals(DillaError("E_DECODE"), failure { for (it in connection.frames) Unit })
            connection.shut()
        }
        val server = Server(hello(), ready)
        val connection = open(server)
        server.say(Frame.MESSAGE, listOf(Cbor.Bytes(ByteArray(300 shl 10))), Id(me))
        assertEquals(DillaError("E_TOO_LARGE"), failure { for (it in connection.frames) Unit })
        connection.shut()
    }
}
