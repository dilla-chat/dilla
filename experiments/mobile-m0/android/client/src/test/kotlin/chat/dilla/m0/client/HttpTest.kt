package chat.dilla.m0.client

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.Dispatcher
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.Timeout
import java.util.concurrent.Executors
import kotlin.time.Duration.Companion.seconds
import kotlin.time.measureTime

class HttpTest {
    @get:Rule val deadline: Timeout = Timeout.seconds(120)

    private fun refused(status: Int, code: String, text: String = "", wait: Cbor = Cbor.Null) =
        Http.refusal(Answer(status, Cbor.of(Cbor.Text(code), Cbor.Text(text), wait).encoded))

    @Test fun aRefusalIsItsCodeAndNoText() {
        val error = refused(429, "E_RATE_LIMITED", "a text for people", Cbor.Uint(1500u))
        assertEquals(DillaError(Origin.INSTANCE, "E_RATE_LIMITED"), error)
        assertEquals(429, error.status)
        assertEquals(1500uL, error.retryAfterMs)
        assertFalse("${error.stackTraceToString()} ${error.message}".contains("people"))
    }

    /** The code of a server that is not honest, or no server of ours at all, may be any text. */
    @Test fun whatIsNoCodeIsTheStatus() {
        val bodies = listOf("E_X says alice", "alice", "E_", "E_${"A".repeat(200)}", "E_X\n").map {
            Cbor.of(Cbor.Text(it), Cbor.Text(""), Cbor.Null).encoded
        } + listOf(Cbor.of(Cbor.Uint(1u), Cbor.Null, Cbor.Null).encoded, "<html>alice</html>".toByteArray(), ByteArray(0))
        for (body in bodies) assertEquals(DillaError(Origin.INSTANCE, "E_HTTP_502"), Http.refusal(Answer(502, body)))
    }

    /** 48 characters, as the Swift client has it. */
    @Test fun aCodeHasAnEnd() {
        for ((length, isOne) in listOf(46 to true, 47 to false)) {
            val code = "E_" + "A".repeat(length)
            assertEquals(DillaError(Origin.INSTANCE, if (isOne) code else "E_HTTP_409"), refused(409, code))
        }
    }

    /** The client acts on its own codes and on the core's. The same word from an instance is another error. */
    @Test fun aCodeOfTheInstanceIsNeverTakenForALocalOne() {
        for (code in listOf("E_LIST_RACE", "E_STORE_LOCKED", "E_PANICKED", "E_DEVICE_UNLISTED", "E_UMK_CHANGED")) {
            val answered = refused(409, code)
            assertEquals(code, answered.code)
            assertEquals(DillaError(Origin.INSTANCE, code), answered)
            assertNotEquals(DillaError(code), answered)
            assertNotEquals(DillaError(Origin.CORE, code), answered)
            assertNotEquals(DillaError(Origin.CORE, code), DillaError(code))
        }
    }

    /** A row for each rule of the desktop's (dilla-client/src/instances.rs, canonical_instance), asked of what was typed. */
    @Test fun anAddressIsRefusedByTheDesktopsRules(): Unit = runBlocking {
        val rows = mapOf(
            "empty" to listOf(""),
            "too long, in bytes" to listOf("https://chat.example/${"a".repeat(2048)}", "https://chat.example/${"\u00e9".repeat(1020)}"),
            // Two rules turn such a host into ASCII, and by OkHttp's old one it may be another server than the desktop's.
            "a host that is not plain ASCII" to listOf(
                "https://stra\u00dfe.example", "https://\u03bb\u03cc\u03b3\u03bf\u03c2.example", "https://chat\u200d.example", "https://chat\u00ad.example",
                "https://stra%C3%9Fe.example", "https://%63hat.example", "http://\uff11\uff12\uff17.0.0.1", "https://\u0441hat.example",
            ),
            "white space" to listOf(
                " https://chat.example", "https://chat.example ", "https://chat.example/a b", "https://chat.\u00a0example",
                "https://chat.example/\ufeff",
            ),
            "a control character" to listOf(
                "https://chat.example\n", "https://chat.exa\tmple", "https://chat.example/\u0000", "https://chat.example/\u007f",
                "https://chat.example/\u0085",
            ),
            "a backslash" to listOf("https:\\\\chat.example", "https://chat.example\\@other.example", "https://chat.example/a\\b"),
            "an escape that hides something" to listOf("%2e", "%2E%2e", "%2f", "%2F", "%5c", "%5C", "%00").map { "https://chat.example/a/$it" } + "https://chat%2eexample",
            "a name or a password" to listOf(
                "https://a:b@chat.example", "https://a@chat.example", "https://@chat.example", "https://:@chat.example",
                "http://127.0.0.1@chat.example", "https://127.0.0.1:80@chat.example",
            ),
            "a query" to listOf("https://chat.example/?a", "https://chat.example/?", "https://chat.example?"),
            "a fragment" to listOf("https://chat.example/#a", "https://chat.example#"),
            "no host" to listOf(
                "https://", "https:///", "https:///chat.example", "https://:443", "https:chat.example", "https:/chat.example",
                "chat.example", "/v1",
            ),
            "a dot after the host" to listOf(
                "https://chat.example.", "https://chat.example./team", "https://chat.example.:8443", "https://chat.example\u3002",
            ),
            "a segment of dots" to listOf(
                "https://chat.example/.", "https://chat.example/..", "https://chat.example/a/../b", "https://chat.example/./team/",
                "https://chat.example/team/..",
            ),
            "a port that is none" to listOf(
                "https://chat.example:", "https://chat.example:0", "https://chat.example:65536", "https://chat.example:a",
            ),
            "the desktop's own path" to listOf(
                "https://chat.example/assets", "https://chat.example/assets/", "https://chat.example/assets/x",
            ),
            "another scheme" to listOf("ws://127.0.0.1", "wss://chat.example", "ftp://chat.example", "file:///etc", "javascript:alert(1)"),
        )
        for ((rule, addresses) in rows) for (typed in addresses) for (allowLoopback in listOf(false, true)) {
            assertEquals("$rule: $typed", listOf("E_ADDRESS", "E_ADDRESS", "0"), asked(typed, allowLoopback))
        }
        val insecure = listOf(
            "http://chat.example", "http://127.0.0.1.example", "http://localhost.example", "http://127.0.0.2", "http://192.168.1.2", "http://0.0.0.0",
            "http://127.1", "http://2130706433", "http://[::2]", "http://[::ffff:127.0.0.1]",
        )
        for (typed in insecure) for (allowLoopback in listOf(false, true)) {
            assertEquals(typed, listOf("E_INSECURE", "E_INSECURE", "0"), asked(typed, allowLoopback))
        }
        for (typed in listOf("http://127.0.0.1:1", "http://[::1]:1", "http://localhost:1", "HTTP://LOCALHOST:1/")) {
            assertEquals(typed, listOf("E_INSECURE", "E_INSECURE", "0"), asked(typed, false))
            val place = typed.lowercase().trimEnd('/').drop(4)
            assertEquals(listOf("http$place/v1/instance", "ws$place/gateway", "1"), asked(typed, true))
        }
    }

    /** The address of a request, that of the socket, and how many requests were sent; for each address its code when it is refused. */
    private suspend fun asked(typed: String, allowLoopback: Boolean = false): List<String> {
        val sent = mutableListOf<String>()
        val http = Http(typed, allowLoopback) { request, _ -> Answer(200, ByteArray(0)).also { sent += "${request.url}" } }
        val refused = failure { http.call("GET", "/v1/instance") }?.let { (it as? DillaError)?.code ?: "a crash" }
        val gateway = try { http.gateway } catch (e: Exception) { (e as? DillaError)?.code ?: "a crash" }
        return listOf(refused ?: sent.last(), gateway, "${sent.size}")
    }

    /** Without its path a password, or the token the socket carries, would reach whoever is at the root. A page of the app is
     * no exception: only the screen it is pasted on can know that it is one. */
    @Test fun theInstancesOwnPathIsKept(): Unit = runBlocking {
        val id = "0123456789abcdef".repeat(2)
        val kept = mapOf(
            "" to "", "/" to "", "/team" to "/team", "/team/" to "/team", "/a/b%20c//" to "/a/b%20c", "/a@b" to "/a@b", "/.team/a..b" to "/.team/a..b",
            "/\u00e9" to "/%C3%A9", "/assetsx" to "/assetsx", "/welcome" to "/welcome", "/c/$id" to "/c/$id", "/i/code" to "/i/code",
        )
        for ((typed, path) in kept) for ((given, origin) in listOf("https://chat.example" to "chat.example", "HTTPS://Chat.Example:8443" to "chat.example:8443")) {
            assertEquals(listOf("https://$origin$path/v1/instance", "wss://$origin$path/gateway", "1"), asked(given + typed))
        }
    }

    @Test fun aServerThatIsNotThereIsNoAddressInAText(): Unit = runBlocking {
        val error = failure { Http("http://127.0.0.1:1", true).call("GET", "/v1/instance") }
        assertEquals(DillaError("E_NETWORK"), error)
        assertFalse(error!!.stackTraceToString().contains("127.0.0.1"))
    }

    private fun over(peer: Peer, seconds: Long? = null) = Http(peer.address, true, seconds?.let { Limits(seconds = it) })
    private val password = Cbor.Text("a password").encoded

    /** 307 sends the same body again: a server that points elsewhere would hand the password on. No route redirects, so
     * where it points and what it says do not matter. */
    @Test fun aRedirectIsNeitherFollowedNorRead(): Unit = runBlocking {
        Peer { hear(); say("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n") }.use { there ->
            for (status in listOf(300, 301, 302, 303, 307, 308)) for (to in listOf("", "Location: ${there.address}/v1/x\r\n")) {
                Peer { hear(); say("HTTP/1.1 $status Elsewhere\r\n$to\r\n"); flood() }.use { here ->
                    val error = failure { over(here).call("POST", "/v1/x", password, "a token") }
                    assertEquals("$status", DillaError("E_REDIRECT"), error)
                    assertTrue("$status", here.sentWhenEnded() < 16 shl 20)
                    assertEquals(1, here.heard.size)
                }
            }
            assertEquals(0, there.heard.size)
        }
    }

    /** The server goes on sending as long as somebody reads. Its length may be missing, or true. */
    @Test fun anAnswerOverTheCeilingIsCutOff(): Unit = runBlocking {
        for (status in listOf("200 OK", "404 Not Found", "502 Bad Gateway")) for (length in listOf("", "Content-Length: 1073741824\r\n")) {
            Peer { hear(); say("HTTP/1.1 $status\r\n$length\r\n"); flood() }.use { peer ->
                val error = failure { over(peer).call("GET", "/v1/x", ok = setOf(200, 404)) }
                assertEquals(status, DillaError("E_TOO_LARGE"), error)
                val sent = peer.sentWhenEnded()
                println("cut off after ${sent shr 10} KiB: $status $length".trim())
                assertTrue(status, sent < 16 shl 20)
            }
        }
    }

    /** Nothing over the ceiling need arrive for the declared length to be refused. */
    @Test fun aDeclaredLengthIsEnough(): Unit = runBlocking {
        Peer { hear(); say("HTTP/1.1 200 OK\r\nContent-Length: 1099511627776\r\n\r\n"); hold() }.use { peer ->
            assertEquals(DillaError("E_TOO_LARGE"), failure { over(peer, 5).call("GET", "/v1/x") })
        }
    }

    @Test fun anAnswerAtTheCeilingArrives(): Unit = runBlocking {
        for ((path, status, size) in listOf(
            Triple("/v1/instance", "200 OK", 64 shl 10), Triple("/v1/users/a/device-list", "200 OK", 1 shl 20),
            Triple("/v1/backups/0/0", "200 OK", 5 shl 20), Triple("/v1/backups/0/0", "404 Not Found", 16 shl 10),
        )) for (more in 0..1) {
            Peer { hear(); say("HTTP/1.1 $status\r\nContent-Length: ${size + more}\r\n\r\n"); say(ByteArray(size + more)) }.use { peer ->
                val answer = runCatching { over(peer).call("GET", path, ok = setOf(200, 404)) }.getOrNull()
                assertEquals(path, if (more == 0) size else null, answer?.body?.size)
            }
        }
    }

    /** OkHttp looks for the end of a line before anybody sees a byte of it: the status, a header, the size of a chunk. */
    @Test fun aLineThatNeverEndsIsCutOff(): Unit = runBlocking {
        val line = ByteArray(64 shl 10) { 'a'.code.toByte() }
        for (head in listOf("", "HTTP/1.1 200 OK\r\nX: ", "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")) {
            Peer { hear(); say(head); flood(line) }.use { peer ->
                val error = failure { over(peer, 20).call("GET", "/v1/x") }
                assertTrue("$error", error == DillaError("E_TOO_LARGE") || error == DillaError("E_NETWORK"))
                assertTrue(head, peer.sentWhenEnded() < 16 shl 20)
            }
        }
    }

    /** A kilobyte of gzip may stand for a megabyte. None is asked for, and none is unpacked. */
    @Test fun nothingIsUnpacked(): Unit = runBlocking {
        val packed = java.io.ByteArrayOutputStream().also { java.util.zip.GZIPOutputStream(it).use { gzip -> gzip.write(ByteArray(1 shl 20)) } }.toByteArray()
        Peer { hear(); say("HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: ${packed.size}\r\n\r\n"); say(packed) }.use { peer ->
            assertEquals(packed.size, over(peer).call("GET", "/v1/x").body.size)
            assertFalse(peer.heard.single().contains("gzip"))
        }
    }

    /** One byte now and then: the connection is never idle, and the answer never ends. */
    @Test fun aRequestEndsThoughBytesKeepComing(): Unit = runBlocking {
        Peer { hear(); say("HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n"); repeat(60) { say("a"); Thread.sleep(200) } }.use { peer ->
            val took = measureTime { assertEquals(DillaError("E_TIMEOUT"), failure { over(peer, 2).call("GET", "/v1/x") }) }
            assertTrue("$took", took < 6.seconds)
        }
    }

    /** OkHttp asks again by itself after some answers. A login or an assertion is good for one try. */
    @Test fun aBodyIsSentOnce(): Unit = runBlocking {
        for (status in listOf("408 Late", "503 Busy\r\nRetry-After: 0", "421 Misdirected", "401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"a\"")) {
            Peer { hear(); say("HTTP/1.1 $status\r\nContent-Length: 0\r\n\r\n") }.use { peer ->
                val error = failure { over(peer).call("POST", "/v1/x", password) }
                assertEquals(DillaError(Origin.INSTANCE, "E_HTTP_${status.take(3)}"), error)
                assertEquals(status, 1, peer.heard.size)
            }
        }
        Peer { hear() }.use { peer ->
            assertEquals(DillaError("E_NETWORK"), failure { over(peer).call("POST", "/v1/x", password) })
            assertEquals(1, peer.heard.size)
        }
    }

    /** OkHttp has checks that throw on a thread of its own, where nobody can catch them. */
    @Test fun nonsenseEndsTheRequestAndNotTheProgram(): Unit = runBlocking {
        for (head in listOf(
            "HTTP/1.1 200 OK\r\nContent-Length: -5", "HTTP/1.1 404 No\r\nContent-Length: -5", "HTTP/1.1 503 Busy\r\nRetry-After: 0\r\nContent-Length: -5",
            "HTTP/1.1 abc", "nonsense", "HTTP/1.1 204 None\r\nContent-Length: 5", "HTTP/1.1 101 Switching",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n-5",
        )) Peer { hear(); say("$head\r\n\r\n") }.use { peer ->
            endsNoThread {
                val error = failure { over(peer, 5).call("GET", "/v1/x") }
                assertTrue("$head: $error", error is DillaError)
                peer.sentWhenEnded()
            }
        }
    }

    /** OkHttp refuses to send it, with an exception of Java's. */
    @Test fun aTokenThatIsNoHeaderIsACode(): Unit = runBlocking {
        for (token in listOf("a\nb", "a\u0000", "caf\u00e9")) {
            var asked = 0
            val http = Http("https://chat.example") { _, _ -> Answer(200, ByteArray(0)).also { asked++ } }
            val error = failure { http.call("GET", "/v1/x", token = token) }
            assertTrue("${error?.javaClass}", error is DillaError && asked == 0)
        }
    }

    @Test fun aRequestThatWaitsCostsNothing(): Unit = runBlocking {
        Peer { hear(); hold() }.use { peer ->
            val request = async(Dispatchers.IO) { failure { over(peer).call("GET", "/v1/x") } }
            eventually { peer.heard.isNotEmpty() }
            assertEquals(emptyList<String>(), threadsNaming(peer))
            val took = processorTime()
            assertTrue("$took ms of 2000", took < 500)
            request.cancel()
        }
    }

    /** A person has several servers. One that hangs, or means to, is that one's trouble. */
    @Test fun aServerThatHangsHoldsUpNoOther(): Unit = runBlocking {
        val socketsThere = 70 // OkHttp runs 64 at a time.
        Peer { if (hear().startsWith("GET /gateway")) answerUpgrade(); hold() }.use { hangs ->
            Peer { hear(); say("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n") }.use { answers ->
                val there = Http(hangs.address.replace("localhost", "127.0.0.1"), true)
                val requests = List(5) { async(Dispatchers.IO) { failure { there.call("GET", "/v1/x") } } }
                val sockets = List(socketsThere) { async(Dispatchers.IO) { openSocket(hangs.gateway) } }
                eventually { hangs.heard.size >= 5 + 59 }
                val took = measureTime { withTimeoutOrNull(10_000) { assertNull(failure { over(answers, 2).call("GET", "/v1/x") }) } }
                println("the other server answered after $took")
                assertTrue("$took", took < 2.seconds)
                requests.forEach { it.cancel() }
                sockets.map { async(Dispatchers.IO) { it.await().shut() } }.awaitAll()
            }
        }
    }

    /** OkHttp starts to count when a request leaves the line. */
    @Test fun waitingInLineCounts(): Unit = runBlocking {
        Peer { hear(); hold() }.use { peer ->
            val http = Http(peer.address, true) // The five that OkHttp runs at a time for one server.
            val before = List(5) { async(Dispatchers.IO) { failure { http.call("GET", "/v1/x") } } }
            eventually { peer.heard.size == 5 }
            val took = measureTime { assertEquals(DillaError("E_TIMEOUT"), failure { http.with(Limits(seconds = 1)).call("GET", "/v1/x") }) }
            assertTrue("$took", took < 5.seconds)
            assertEquals(5, peer.heard.size)
            before.forEach { it.cancel() }
        }
    }

    @Test fun aCancelledRequestEndsAtOnce(): Unit = runBlocking {
        Peer { hear(); say("HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\na"); hold() }.use { peer ->
            val request = async(Dispatchers.IO) { over(peer).call("GET", "/v1/x") }
            eventually { peer.heard.isNotEmpty() }
            val took = measureTime {
                request.cancel()
                assertTrue(failure { request.await() } is CancellationException)
                peer.sentWhenEnded()
            }
            assertTrue("$took", took < 2.seconds)
        }
    }

    /** It may come at any moment, also while the request is being made or answered. */
    @Test fun aCancellationNeverEndsTheProgram(): Unit = runBlocking {
        Peer { while (true) { hear(); say("HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\na") } }.use { peer ->
            endsNoThread {
                // The client's own threads would keep quiet about it.
                val telling = instanceClient().newBuilder().dispatcher(Dispatcher(Executors.newCachedThreadPool())).build()
                val http = Http(peer.address, true, exchange = exchangeOver(telling))
                withContext(Dispatchers.IO) {
                    repeat(600) { round ->
                        val request = async { http.call("GET", "/v1/x") }
                        val until = System.nanoTime() + round * 5_000
                        while (System.nanoTime() < until) Thread.onSpinWait()
                        request.cancel()
                        val error = failure { request.await() }
                        assertTrue("$error", error == null || error is CancellationException)
                    }
                }
            }
        }
    }

    /** With TLS, but not this server's word for who it is. */
    @Test fun aCertificateNobodySignedIsRefused(): Unit = runBlocking {
        Peer(tls = true) { hear(); say("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n") }.use { peer ->
            assertEquals(DillaError("E_NETWORK"), failure { Http(peer.address).call("POST", "/v1/x", password) })
            assertTrue(peer.heard.isEmpty())
            val trusting = instanceClient().newBuilder().sslSocketFactory(Tls.context.socketFactory, Tls.trust).build()
            assertNull(failure { Http(peer.address, exchange = exchangeOver(trusting)).call("POST", "/v1/x", password) })
            // For its own name only.
            val other = peer.address.replace("localhost", "127.0.0.1")
            assertEquals(DillaError("E_NETWORK"), failure { Http(other, exchange = exchangeOver(trusting)).call("POST", "/v1/x", password) })
            assertEquals(1, peer.heard.size)
        }
    }
}
