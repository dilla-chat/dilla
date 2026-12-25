package chat.dilla.m0.client

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import okhttp3.Dns
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.Timeout
import java.net.InetAddress
import java.util.concurrent.CopyOnWriteArrayList
import java.util.logging.Handler
import java.util.logging.LogRecord
import java.util.logging.Logger
import kotlin.time.Duration.Companion.seconds
import kotlin.time.measureTime

class GatewayTest {
    @get:Rule val deadline: Timeout = Timeout.seconds(120)

    private val limit = 1 shl 20
    private val trusting = instanceClient().newBuilder().sslSocketFactory(Tls.context.socketFactory, Tls.trust).build()
    private suspend fun open(peer: Peer) = openSocket(peer.gateway, limit, trusting)

    /** Both ways, in order, one of them in three pieces, and one at the ceiling. */
    @Test fun framesGoBothWays(): Unit = runBlocking {
        for (tls in listOf(false, true)) Peer(tls) {
            upgrade()
            say(Peer.head(2) + byteArrayOf(1, 2))
            say(Peer.head(1, last = false) + 3 + Peer.head(0, opcode = 0, last = false) + Peer.head(1, opcode = 0) + 4)
            say(Peer.head(limit.toLong()) + ByteArray(limit) { 5 })
            say(frame().let { Peer.head(it.size.toLong()) + it })
            hold()
        }.use { peer ->
            val socket = open(peer)
            assertArrayEquals(byteArrayOf(1, 2), socket.receive())
            assertArrayEquals(byteArrayOf(3, 4), socket.receive())
            assertArrayEquals(ByteArray(limit) { 5 }, socket.receive())
            socket.send(byteArrayOf(6, 7, 8))
            assertArrayEquals(byteArrayOf(6, 7, 8), socket.receive())
            socket.shut()
            assertTrue(failure { socket.receive() } is DillaError)
            // It offers the protocol and no compression (protocol/02 § Connecting).
            assertEquals("dilla.v1", Peer.field(peer.heard.single(), "Sec-WebSocket-Protocol"))
            assertEquals(null, Peer.field(peer.heard.single(), "Sec-WebSocket-Extensions"))
        }
    }

    /** What arrives of a message over the ceiling is not kept, in one frame or in many, and neither is what is no message. */
    @Test fun aMessageOverTheCeilingIsCutOff(): Unit = runBlocking {
        val piece = ByteArray(32 shl 10)
        val floods = mapOf<String, Peer.Talk.() -> Unit>(
            "one frame" to { say(Peer.head(1 shl 30)); flood() },
            "a length of 63 bits" to { say(Peer.head(Long.MAX_VALUE)); flood() },
            "pieces" to { say(Peer.head(0, last = false)); flood(Peer.head(piece.size.toLong(), opcode = 0, last = false) + piece) },
            "pings in a message" to { say(Peer.head(0, last = false)); flood(Peer.head(125, opcode = 9) + ByteArray(125)) },
        )
        for ((name, talk) in floods) for (tls in listOf(false, true)) Peer(tls) { upgrade(); talk() }.use { peer ->
            val socket = open(peer)
            assertEquals(name, DillaError("E_TOO_LARGE"), withTimeout(60_000) { failure { socket.receive() } })
            val sent = peer.sentWhenEnded()
            println("cut off after ${sent shr 10} KiB: $name, tls $tls")
            assertTrue("$name: $sent", sent < 12 shl 20)
        }
    }

    /** The count of the frames has to begin at the first one, wherever the packets are cut. */
    @Test fun aFrameMayComeWithTheUpgradesAnswer(): Unit = runBlocking {
        for (tls in listOf(false, true)) Peer(tls) { upgrade(atOnce = Peer.head(limit.toLong())); say(ByteArray(limit)); hold() }.use { peer ->
            val socket = open(peer)
            assertEquals(limit, socket.receive().size)
            socket.shut()
        }
    }

    /** OkHttp tries the next address of a server after most errors. What the first one answered would be lost, and asked for twice. */
    @Test fun aRefusalIsNotTakenToTheNextAddress(): Unit = runBlocking {
        val names = object : Dns {
            override fun lookup(hostname: String) = listOf("127.0.0.1", "127.0.0.2").map(InetAddress::getByName)
        }
        val two = instanceClient().newBuilder().dns(names).build()
        Peer { hear(); say("HTTP/1.1 401 No\r\n\r\n") }.use { peer ->
            assertEquals(DillaError(Origin.INSTANCE, "E_HTTP_401"), failure { openSocket(peer.gateway, limit, two) })
        }
        Peer { hear(); flood(ByteArray(64 shl 10) { 'a'.code.toByte() }) }.use { peer ->
            assertEquals(DillaError("E_TOO_LARGE"), failure { openSocket(peer.gateway, limit, two) })
        }
    }

    /** The largest answer of the protocol is 16 MiB (op 60), in a frame. */
    @Test fun theLargestAnswerArrives(): Unit = runBlocking {
        val most = (16 shl 20) + (16 shl 10)
        for (more in 0..1) Peer { upgrade(); say(Peer.head(most + more.toLong())); repeat(most / 4096) { say(ByteArray(4096)) }; say(ByteArray(more)); hold() }.use { peer ->
            val socket = openSocket(peer.gateway)
            val size = runCatching { socket.receive().size }.exceptionOrNull() ?: most
            assertEquals(if (more == 0) most else DillaError("E_TOO_LARGE"), size)
            socket.shut()
        }
    }

    /** Each takes two bytes on the wire and an object of OkHttp's in memory. The tests have a phone's memory. */
    @Test fun emptyPingsAreNotCheap(): Unit = runBlocking {
        val ping = Peer.head(0, opcode = 9)
        fun pings(count: Int) = ByteArray(2 * count) { ping[it % 2] }
        val message = Peer.head(1) + 1
        for ((name, piece) in listOf("nothing else" to pings(32 shl 10), "a message now and then" to pings(999) + message)) {
            Peer { upgrade(); flood(piece) }.use { peer ->
                val socket = openSocket(peer.gateway)
                var last: Throwable? = null
                withTimeout(60_000) { while (last == null) last = failure { socket.receive() } }
                assertEquals(name, DillaError("E_TOO_LARGE"), last)
                println("cut off after ${peer.sentWhenEnded() shr 10} KiB: empty pings and $name")
            }
        }
        // A thousand between two messages are the most, however small.
        for (more in 0..1) Peer { upgrade(); say(pings(1000)); say(message); say(pings(1000 + more)); say(message); hold() }.use { peer ->
            val socket = openSocket(peer.gateway)
            assertEquals(if (more == 0) null else DillaError("E_TOO_LARGE"), failure { repeat(2) { socket.receive() } })
            socket.shut()
        }
    }

    /** Hours of it are a phone's battery. */
    @Test fun aSilentSocketCostsNothing(): Unit = runBlocking {
        Peer { upgrade(); hold() }.use { peer ->
            val socket = open(peer)
            val took = processorTime()
            socket.shut()
            assertTrue("$took ms of 2000", took < 500)
        }
    }

    /** While it reads, and while it cannot write because nobody takes it. */
    @Test fun noThreadIsNamedAfterTheServer(): Unit = runBlocking {
        Peer { upgrade(); Thread.sleep(Long.MAX_VALUE) }.use { peer ->
            val socket = open(peer)
            repeat(3) { socket.send(ByteArray(4 shl 20)) }
            eventually { Thread.getAllStackTraces().values.any { stack -> stack.any { it.methodName.startsWith("writeOneFrame") } } }
            val named = threadsNaming(peer)
            socket.shut()
            assertEquals(0, named.size)
        }
    }

    /** OkHttp keeps an answer to each ping until the server reads it. Messages in between do not make up for them. */
    @Test fun pingsBetweenMessagesAreCountedToo(): Unit = runBlocking {
        val pings = Peer.head(1) + 1 + ByteArray(0).let { (1..500).fold(it) { all, _ -> all + Peer.head(125, opcode = 9) + ByteArray(125) } }
        Peer { upgrade(); flood(pings) }.use { peer ->
            val socket = open(peer)
            var last: Throwable? = null
            withTimeout(60_000) { while (last == null) last = failure { socket.receive() } }
            assertEquals(DillaError("E_TOO_LARGE"), last)
            assertTrue(peer.sentWhenEnded() < 12 shl 20)
        }
    }

    /** What is not a ping is no debt: many small messages may come over the life of a connection. */
    @Test fun aLongLifeIsNoFlood(): Unit = runBlocking {
        val some = (1..1000).fold(ByteArray(0)) { all, _ -> all + Peer.head(6) + ByteArray(6) }
        Peer { upgrade(); repeat(50) { say(some) }; hold() }.use { peer ->
            val socket = openSocket(peer.gateway, 1024)
            repeat(50_000) { assertEquals(6, socket.receive().size) }
            socket.shut()
        }
    }

    /** Nobody asks for the next frame: the server has to wait, and the phone does not keep them all. */
    @Test fun framesNobodyReadsHoldTheServerUp(): Unit = runBlocking {
        Peer { upgrade(); flood(Peer.head(limit.toLong()) + ByteArray(limit)) }.use { peer ->
            val socket = open(peer)
            repeat(3) { assertEquals(limit, socket.receive().size) }
            // Until it stands still: two looks in a row, a second apart, that see the same.
            var before = -1L
            withTimeout(30_000) { while (peer.taken() != before) { before = peer.taken(); delay(1000) } }
            println("held up after ${before shr 10} KiB")
            assertTrue("$before", before < 24 shl 20)
            socket.shut()
            peer.sentWhenEnded()
        }
    }

    /** Compression was not agreed on, whatever the server says: a small message could unpack to anything. */
    @Test fun aCompressedMessageIsRefused(): Unit = runBlocking {
        val packed = java.util.zip.Deflater(9, true).run { setInput(ByteArray(1000)); finish(); ByteArray(100).let { it.copyOf(deflate(it)) } }
        for (says in listOf("", "Sec-WebSocket-Extensions: permessage-deflate\r\n")) {
            Peer { upgrade("Sec-WebSocket-Protocol: dilla.v1\r\n$says"); say(Peer.head(packed.size.toLong(), bits = 0x40) + packed); hold() }.use { peer ->
                val socket = open(peer)
                assertEquals(DillaError("E_NETWORK"), failure { socket.receive() })
            }
        }
    }

    @Test fun aTextIsNoFrame(): Unit = runBlocking {
        Peer { upgrade(); say(Peer.head(1, opcode = 1) + 'a'.code.toByte()); hold() }.use { peer ->
            val socket = open(peer)
            assertEquals(DillaError("E_DECODE"), withTimeout(10_000) { failure { socket.receive() } })
            peer.sentWhenEnded()
        }
    }

    /** The upgrade follows no redirect and reads no refusal, and nonsense in it ends the attempt and not the program. */
    @Test fun aRefusedUpgradeIsItsStatus(): Unit = runBlocking {
        Peer { hear(); say("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n") }.use { there ->
            val refusals = mapOf(
                "307 Elsewhere\r\nLocation: ${there.address}/gateway" to DillaError("E_REDIRECT"),
                "401 Unauthorized" to DillaError(Origin.INSTANCE, "E_HTTP_401"),
                "200 OK" to DillaError(Origin.INSTANCE, "E_HTTP_200"),
                "403 No\r\nContent-Length: -5" to DillaError(Origin.INSTANCE, "E_HTTP_403"),
                "503 Busy\r\nRetry-After: 0\r\nContent-Length: -5" to null,
            )
            for ((head, expected) in refusals) Peer { hear(); say("HTTP/1.1 $head\r\n\r\n"); flood() }.use { peer ->
                endsNoThread {
                    val error = failure { open(peer) }
                    if (expected != null) assertEquals(head, expected, error) else assertTrue("$head: $error", error is DillaError)
                    assertTrue(head, peer.sentWhenEnded() < 12 shl 20)
                }
            }
            assertEquals(0, there.heard.size)
        }
    }

    /** A connection OkHttp still counts as used is told to the log one day, with its address. */
    @Test fun aRefusedUpgradeLeavesNothingBehind(): Unit = runBlocking {
        val told = CopyOnWriteArrayList<String>()
        val listener = object : Handler() {
            override fun publish(record: LogRecord) { told += record.level.name }
            override fun flush() = Unit
            override fun close() = Unit
        }
        val log = Logger.getLogger("okhttp3.OkHttpClient").apply { addHandler(listener) }
        try {
            val nonsense = "Content-Length: -5"
            for (head in listOf(
                "HTTP/1.1 401 No\r\nContent-Length: 40", "HTTP/1.1 502 Bad\r\nContent-Length: 40", "HTTP/1.1 307 Elsewhere", "HTTP/1.1 200 OK\r\n$nonsense",
                "HTTP/1.1 100 Go on\r\n\r\nHTTP/1.1 503 Busy\r\nRetry-After: 0\r\n$nonsense", "HTTP/1.1 100 Go on\r\n\r\nHTTP/1.1 100 Go on\r\n$nonsense",
                "ICY 401 No\r\n$nonsense", "ICY 101 Switching\r\n$nonsense",
            )) {
                val meter = Meter(limit)
                Peer { hear(); say("$head\r\n\r\n"); say(ByteArray(40)); hold() }.use { peer ->
                    assertTrue(failure { openSocket(peer.gateway, limit, meter = meter) } is DillaError)
                    eventually(5) { meter.pool.connectionCount() == 0 }
                    assertEquals(1, peer.heard.size)
                }
                // The same for a request over HTTP.
                val another = Meter(limit)
                Peer { hear(); say("$head\r\n\r\n"); say(ByteArray(40)); hold() }.use { peer ->
                    failure { Http(peer.address, true, Limits(seconds = 5), exchangeOver(instanceClient()) { another }).call("POST", "/v1/x", ByteArray(1)) }
                    eventually(5) { another.pool.connectionCount() == 0 }
                }
            }
            repeat(3) { System.gc(); delay(100) }
            assertEquals(0, told.size)
        } finally {
            log.removeHandler(listener)
        }
    }

    @Test fun anotherProtocolIsNotTaken(): Unit = runBlocking {
        for (says in listOf("", "Sec-WebSocket-Protocol: other\r\n")) Peer { upgrade(says); hold() }.use { peer ->
            assertEquals(DillaError("E_DECODE"), failure { open(peer) })
            peer.sentWhenEnded()
        }
    }

    /** The first frame carries the session's token. */
    @Test fun theSocketOpensUnderTheInstancesPath(): Unit = runBlocking {
        Peer { upgrade(); hold() }.use { peer ->
            openSocket(Http("${peer.address}/team", true).gateway).shut()
            assertTrue(peer.heard.single().startsWith("GET /team/gateway HTTP/1.1"))
        }
    }

    /** `Http.gateway` makes no such address; this is for whoever does not ask it. */
    @Test fun noSocketIsOpenedWithoutTlsButToLoopback(): Unit = runBlocking {
        for (url in listOf("ws://example.invalid/gateway", "http://192.168.1.2/gateway", "nonsense", "ftp://localhost/gateway")) {
            val error = failure { openSocket(url) }
            assertTrue("$url: $error", error == DillaError("E_INSECURE") || error == DillaError("E_ADDRESS"))
        }
    }

    @Test fun aClosedConnectionSaysWithWhichCode(): Unit = runBlocking {
        Peer { upgrade(); say(Peer.head(1) + 1 + Peer.head(7, opcode = 8) + byteArrayOf(0x0f, 0xa4.toByte()) + "alice".toByteArray()); hold() }.use { peer ->
            val socket = open(peer)
            assertEquals(1, socket.receive().size) // What came before it is not lost.
            repeat(2) { assertEquals(DillaError(Origin.INSTANCE, "E_CLOSED_4004"), failure { socket.receive() }) }
            assertTrue(failure { socket.send(byteArrayOf(1)) } is DillaError)
            peer.sentWhenEnded()
        }
        Peer { upgrade() }.use { peer ->
            val socket = open(peer)
            assertEquals(DillaError("E_NETWORK"), failure { socket.receive() })
        }
    }

    /** OkHttp gives a server a minute to answer a goodbye. */
    @Test fun aServerThatDoesNotSayGoodbyeIsLeft(): Unit = runBlocking {
        Peer { upgrade(); hold() }.use { peer ->
            val socket = open(peer)
            val took = measureTime { socket.shut(); peer.sentWhenEnded() }
            assertTrue("$took", took < 5.seconds)
            assertTrue(failure { socket.receive() } is DillaError && failure { socket.send(byteArrayOf(1)) } is DillaError)
        }
    }

    @Test fun aCancelledOpeningEndsAtOnce(): Unit = runBlocking {
        Peer { hear(); hold() }.use { peer ->
            val opening = async(Dispatchers.IO) { open(peer) }
            eventually { peer.heard.isNotEmpty() }
            opening.cancel()
            assertTrue(failure { opening.await() } is CancellationException)
            peer.sentWhenEnded()
            assertFalse(opening.isActive)
        }
        // And at any moment, also when it is open and nobody has it yet: no connection stays behind.
        val rounds = 300
        Peer { upgrade(); frame(); say(Peer.head(2, opcode = 8) + byteArrayOf(3, 0xe8.toByte())); hold() }.use { peer ->
            val held = CopyOnWriteArrayList<GatewaySocket>()
            withContext(Dispatchers.IO) {
                repeat(rounds) { round ->
                    val opening = async { held += open(peer) }
                    val until = System.nanoTime() + round * 10_000
                    while (System.nanoTime() < until) Thread.onSpinWait()
                    opening.cancel()
                    opening.join()
                }
            }
            println("${held.size} of $rounds were cancelled too late")
            for (socket in held) socket.shut() // These are the caller's.
            eventually { peer.open() == 0 }
        }
    }
}
