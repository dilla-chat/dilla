package chat.dilla.m0.client

import kotlinx.coroutines.delay
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import java.io.File
import java.io.InputStream
import java.lang.management.ManagementFactory
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.nio.file.Files
import java.security.KeyStore
import java.security.MessageDigest
import java.util.Base64
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import javax.net.ssl.KeyManagerFactory
import javax.net.ssl.SSLContext
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager

/** A server that is not to be trusted: it says what a test tells it to on each connection to a port of loopback. */
class Peer(tls: Boolean = false, private val talk: Talk.() -> Unit) : AutoCloseable {
    private val loopback = InetAddress.getLoopbackAddress()
    private val server: ServerSocket =
        if (tls) Tls.context.serverSocketFactory.createServerSocket(0, 50, loopback) else ServerSocket(0, 50, loopback)
    val address = "http${if (tls) "s" else ""}://localhost:${server.localPort}"
    val gateway = "ws${if (tls) "s" else ""}://localhost:${server.localPort}/gateway"

    /** The head of every request that came. */
    val heard = CopyOnWriteArrayList<String>()
    private val sent = AtomicLong()
    private val began = AtomicInteger()
    private val ended = AtomicInteger()

    init {
        thread { while (true) server.accept().let { socket -> began.incrementAndGet(); thread { serve(socket) } } }
    }

    private fun thread(body: () -> Unit) = Thread { runCatching(body) }.apply { isDaemon = true }.start()

    private fun serve(socket: Socket) {
        try {
            Talk(socket).talk()
        } finally {
            socket.close()
            ended.incrementAndGet()
        }
    }

    /** How much the client took on `connections` of them before they ended. */
    suspend fun sentWhenEnded(connections: Int = 1): Long {
        eventually { ended.get() >= connections }
        return sent.get()
    }

    /** How many connections there are. */
    fun open() = began.get() - ended.get()

    /** How much anybody took so far. */
    fun taken() = sent.get()

    override fun close() = server.close()

    inner class Talk(private val socket: Socket) {
        private val input: InputStream = socket.getInputStream()
        private var key = ""

        /** Reads a request, with its body. */
        fun hear(): String {
            val head = StringBuilder()
            while (!head.endsWith("\r\n\r\n")) head.append(input.read().also { if (it < 0) throw java.io.EOFException() }.toChar())
            input.readNBytes(field("$head", "Content-Length")?.toInt() ?: 0)
            key = field("$head", "Sec-WebSocket-Key").orEmpty()
            heard.add("$head")
            return "$head"
        }

        fun say(text: String) = say(text.toByteArray())
        fun say(bytes: ByteArray) {
            socket.getOutputStream().write(bytes)
            sent.addAndGet(bytes.size.toLong())
        }

        /** Goes on for as long as somebody reads, and at most a gigabyte. */
        fun flood(piece: ByteArray = ByteArray(64 shl 10)) = repeat((1 shl 30) / piece.size) { say(piece) }

        /** Keeps the connection until the client ends it. */
        fun hold() {
            while (input.read() >= 0) Unit
        }

        /** `atOnce` comes in the same packet. */
        fun upgrade(more: String = "Sec-WebSocket-Protocol: dilla.v1\r\n", atOnce: ByteArray = ByteArray(0)) {
            hear()
            answerUpgrade(more, atOnce)
        }

        fun answerUpgrade(more: String = "Sec-WebSocket-Protocol: dilla.v1\r\n", atOnce: ByteArray = ByteArray(0)) {
            val accept = MessageDigest.getInstance("SHA-1").digest("${key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11".toByteArray())
            say(
                (
                    "HTTP/1.1 101 Switching\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n$more" +
                        "Sec-WebSocket-Accept: ${Base64.getEncoder().encodeToString(accept)}\r\n\r\n"
                    ).toByteArray() + atOnce,
            )
        }

        /** One frame of a client's, unmasked. */
        fun frame(): ByteArray {
            input.read()
            val size = (input.read() and 0x7f).let { if (it == 126) input.read() shl 8 or input.read() else it }
            val mask = input.readNBytes(4)
            return input.readNBytes(size).also { for (i in it.indices) it[i] = (it[i].toInt() xor mask[i % 4].toInt()).toByte() }
        }
    }

    companion object {
        fun field(head: String, name: String) =
            head.lines().firstOrNull { it.startsWith("$name:", ignoreCase = true) }?.substringAfter(':')?.trim()

        /** A head of RFC 6455 for `size` bytes, from a server. */
        fun head(size: Long, opcode: Int = 2, last: Boolean = true, bits: Int = 0): ByteArray {
            val first = (if (last) 0x80 else 0) or bits or opcode
            val (short, width) = when {
                size < 126 -> size.toInt() to 0
                size < 65536 -> 126 to 2
                else -> 127 to 8
            }
            return byteArrayOf(first.toByte(), short.toByte()) + ByteArray(width) { (size shr 8 * (width - 1 - it)).toByte() }
        }
    }
}

/** A certificate for localhost that nobody has signed, made for this run. */
object Tls {
    private val store: KeyStore by lazy {
        val file = File(Files.createTempDirectory("m0-tls").toFile(), "keys.p12")
        val made = ProcessBuilder(
            "${System.getProperty("java.home")}/bin/keytool", "-genkeypair", "-alias", "peer", "-keyalg", "EC", "-dname", "CN=localhost",
            "-ext", "san=dns:localhost", "-storetype", "PKCS12", "-storepass", "public", "-keystore", file.path,
        ).inheritIO().start().waitFor()
        check(made == 0)
        KeyStore.getInstance("PKCS12").apply { file.inputStream().use { load(it, "public".toCharArray()) } }
    }
    val trust: X509TrustManager by lazy {
        val alone = KeyStore.getInstance("PKCS12").apply { load(null); setCertificateEntry("peer", store.getCertificate("peer")) }
        TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm()).apply { init(alone) }.trustManagers
            .filterIsInstance<X509TrustManager>().single()
    }
    val context: SSLContext by lazy {
        val keys = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm()).apply { init(store, "public".toCharArray()) }
        SSLContext.getInstance("TLS").apply { init(keys.keyManagers, arrayOf(trust), null) }
    }
}

/** Asks again and again until it is so, and not forever. */
suspend fun eventually(seconds: Int = 30, asked: suspend () -> Boolean) {
    val end = System.nanoTime() + seconds * 1_000_000_000L
    while (!asked()) {
        assertTrue("not in $seconds s", System.nanoTime() < end)
        delay(10)
    }
}

/** What `body` throws, for a comparison that prints codes only. */
suspend fun failure(body: suspend () -> Unit): Throwable? = try {
    body()
    null
} catch (e: Throwable) {
    e
}

/** The processor time the whole program takes in the next two seconds, in milliseconds. OkHttp works on threads of its own. */
suspend fun processorTime(): Long {
    val program = ManagementFactory.getOperatingSystemMXBean() as com.sun.management.OperatingSystemMXBean
    val before = program.processCpuTime
    delay(2000)
    return ((program.processCpuTime - before) / 1_000_000).also { println("$it ms of processor time in 2000") }
}

/** Thread names stand in the reports of a crash. */
fun threadsNaming(peer: Peer) = Thread.getAllStackTraces().keys.map { it.name }.filter { it.contains(peer.address.substringAfterLast(':')) }

/** Fails when anything ends a thread meanwhile: on Android that ends the app. */
suspend fun endsNoThread(body: suspend () -> Unit) {
    val ended = CopyOnWriteArrayList<Throwable>()
    val before = Thread.getDefaultUncaughtExceptionHandler()
    Thread.setDefaultUncaughtExceptionHandler { _, e -> ended.add(e) }
    try {
        body()
        // What a thread does after it answered is over when a new one has run.
        Thread { }.apply { start(); join() }
    } finally {
        Thread.setDefaultUncaughtExceptionHandler(before)
    }
    if (ended.isNotEmpty()) fail("ended a thread: ${ended.map { it.javaClass.simpleName }}")
}
