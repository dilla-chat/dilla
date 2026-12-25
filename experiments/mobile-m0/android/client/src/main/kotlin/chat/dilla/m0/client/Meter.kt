// area: the gateway and HTTP
package chat.dilla.m0.client

import okhttp3.ConnectionPool
import okhttp3.Dispatcher
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.OkHttpClient
import okhttp3.Protocol
import java.io.FilterInputStream
import java.io.IOException
import java.io.InputStream
import java.net.InetAddress
import java.net.ProtocolException
import java.net.Socket
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import javax.net.SocketFactory
import javax.net.ssl.HandshakeCompletedListener
import javax.net.ssl.SSLParameters
import javax.net.ssl.SSLSocket
import javax.net.ssl.SSLSocketFactory

/**
 * What the connections to one instance start from. OkHttp runs a few requests at a time and lets the others wait in line, so
 * each instance has a line of its own, and each socket too: one that hangs holds up no other.
 *
 * Some of OkHttp's checks on what a server says throw on its own threads, where nobody can catch them: on Android that would
 * end the app. The request ends all the same, and the exception's text may name the address.
 */
internal fun instanceClient(): OkHttpClient = everyClient.newBuilder().dispatcher(Dispatcher(Executors.newCachedThreadPool { work ->
    Thread(work, "instance").apply { isDaemon = true; setUncaughtExceptionHandler { _, _ -> } }
})).build()

/** No cookie and no cache: OkHttp has none unless it is given one. */
private val everyClient = OkHttpClient.Builder()
    // One would carry a password or a token to where it points.
    .followRedirects(false)
    .followSslRedirects(false)
    // HTTP/2 takes 16 MiB for each answer before anybody reads.
    .protocols(listOf(Protocol.HTTP_1_1))
    .connectTimeout(15, TimeUnit.SECONDS)
    .readTimeout(30, TimeUnit.SECONDS)
    .writeTimeout(30, TimeUnit.SECONDS)
    .build()

/** More came than the client takes. After a ProtocolException OkHttp does not try the next address of the server. */
internal class TooLarge : ProtocolException()

/** The instance answered something else than an upgrade. */
internal class Refused(status: Int) : ProtocolException() {
    val why = if (status in 300..399) DillaError("E_REDIRECT") else DillaError(Origin.INSTANCE, "E_HTTP_$status", status)
}

/**
 * Counts what arrives on one connection, and ends it when more came than `most`. OkHttp keeps a whole WebSocket message, the
 * line with a chunk's size, and an answer to every ping before it tells anybody, and has no limit for them. So the count is
 * taken where the bytes leave the socket, after TLS and before OkHttp has them.
 */
internal class Meter(private val most: Int) {
    /** Keeps no connection that is not in use. OkHttp looks at those in use whenever this time is over, so it is not short. */
    val pool = ConnectionPool(0, 5, TimeUnit.MINUTES)
    private var kept = 0L
    private var frames: Frames? = null

    /** The upgrade was answered, and nothing after it was read yet: from here on it is frames that arrive. */
    fun framesFollow() {
        kept = 0
        frames = Frames()
    }

    /** A message of `size` bytes was handed on. What else came stays counted. */
    fun handedOn(size: Int) {
        kept -= size
    }

    /**
     * `client` with one connection of its own, which this counts, to `address`. Its requests are made to `NOWHERE`: OkHttp
     * names its threads after the address of a request, and those names stand in the reports of a crash.
     */
    fun over(client: OkHttpClient, address: HttpUrl, socket: Boolean = false): OkHttpClient = client.newBuilder()
        .connectionPool(pool)
        .addInterceptor { it.proceed(it.request().newBuilder().url(address).build()) }
        .apply {
            val counted = { input: InputStream -> Counted(input, socket) }
            if (!address.isHttps) {
                socketFactory(Counting(counted))
            } else {
                sslSocketFactory(CountingTls(client.sslSocketFactory, counted), checkNotNull(client.x509TrustManager))
            }
        }
        .build()

    /**
     * Before the frames of a socket it gives one byte at a time, so that OkHttp takes none of them with the upgrade's answer. A
     * status that is no upgrade ends the connection here: OkHttp would read on, and forget to let go of the connection when what
     * follows is nonsense. A forgotten one it tells the log one day, with the address.
     */
    private inner class Counted(input: InputStream, private val socket: Boolean) : FilterInputStream(input) {
        override fun read(): Int = ByteArray(1).let { if (read(it, 0, 1) < 0) -1 else it[0].toInt() and 0xff }

        override fun read(b: ByteArray, off: Int, len: Int): Int {
            val frames = this@Meter.frames
            val head = socket && frames == null
            val count = super.read(b, off, if (head) minOf(len, 1) else len)
            if (head && count == 1) line(b[off])
            if (frames == null) kept += maxOf(count, 0) else frames.arrived(b, off, count)
            if (kept + (frames?.pieces ?: 0) > if (head) HEAD_BYTES else most) throw TooLarge()
            return count
        }

        private val line = StringBuilder()
        private var isStatus = true

        /** The first line is the status. No other than 101 is good for anything, and OkHttp takes some that are not HTTP's. */
        private fun line(byte: Byte) {
            if (byte != '\n'.code.toByte()) {
                line.append(byte.toInt().toChar())
                return
            }
            if (isStatus) {
                val status = STATUS.find(line)?.run { groupValues[1].toInt() } ?: throw ProtocolException()
                if (status != 101) throw Refused(status)
            }
            isStatus = false
            line.clear()
        }
    }

    /**
     * Follows the heads of the frames (RFC 6455) as they pass, because a frame may be two bytes on the wire and an object in
     * OkHttp's memory. What is no right head OkHttp refuses itself.
     */
    private inner class Frames {
        private val head = ByteArray(10)
        private var have = 0
        private var left = 0L
        private var controls = 0

        /** For the pieces of a message that is not whole yet. */
        var pieces = 0L

        fun arrived(bytes: ByteArray, from: Int, count: Int) {
            var at = from
            while (at < from + count) {
                if (left > 0) {
                    val some = minOf(left, (from + count - at).toLong()).toInt()
                    kept += some
                    left -= some
                    at += some
                } else {
                    head[have++] = bytes[at++]
                    if (have >= 2 && have == 2 + width()) begin()
                }
            }
        }

        /** Of the length that follows the two first bytes, when they are not enough for it. */
        private fun width() = when (head[1].toInt() and 0x7f) { 126 -> 2; 127 -> 8; else -> 0 }

        private fun begin() {
            val length = if (have == 2) listOf(head[1].toLong() and 0x7f) else head.slice(2 until have).map { it.toLong() and 0xff }
            left = length.fold(0L) { all, byte -> all shl 8 or byte }
            if (left < 0) left = Long.MAX_VALUE
            have = 0
            if (head[0].toInt() and 0x08 != 0) {
                kept += FRAME_COST // OkHttp keeps an answer until the server takes it, and nobody hears when.
                if (++controls > MOST_CONTROLS) throw TooLarge()
            } else if (head[0] < 0) { // The last of a message.
                pieces = 0
                controls = 0
            } else {
                pieces += FRAME_COST
            }
        }
    }

    companion object {
        private val STATUS = Regex("^HTTP/1\\.[01] (\\d{3})")
        val NOWHERE = "http://instance/".toHttpUrl()

        /** What a frame takes in OkHttp's memory at least, however short it is. */
        private const val FRAME_COST = 64

        /** Pings and their like between two messages. No server has a reason for as many. */
        private const val MOST_CONTROLS = 1000

        /** For the answer to an upgrade: a status and a few headers. */
        private const val HEAD_BYTES = 64 shl 10
    }
}

/** OkHttp asks for a socket and connects it by itself; the rest of a factory it does not use. */
private class Counting(private val counted: (InputStream) -> InputStream) : SocketFactory() {
    override fun createSocket(): Socket = object : Socket() {
        override fun getInputStream(): InputStream = counted(super.getInputStream())
    }

    override fun createSocket(host: String, port: Int) = throw IOException()
    override fun createSocket(host: String, port: Int, from: InetAddress, fromPort: Int) = throw IOException()
    override fun createSocket(host: InetAddress, port: Int) = throw IOException()
    override fun createSocket(host: InetAddress, port: Int, from: InetAddress, fromPort: Int) = throw IOException()
}

/** And puts TLS over it. Counting below TLS would miss Android's own TLS, which reads the connection past the socket. */
private class CountingTls(private val real: SSLSocketFactory, private val counted: (InputStream) -> InputStream) : SSLSocketFactory() {
    override fun createSocket(socket: Socket, host: String, port: Int, close: Boolean): Socket =
        CountedTls(real.createSocket(socket, host, port, close) as SSLSocket, counted)

    override fun getDefaultCipherSuites(): Array<String> = real.defaultCipherSuites
    override fun getSupportedCipherSuites(): Array<String> = real.supportedCipherSuites
    override fun createSocket(host: String, port: Int) = throw IOException()
    override fun createSocket(host: String, port: Int, from: InetAddress, fromPort: Int) = throw IOException()
    override fun createSocket(host: InetAddress, port: Int) = throw IOException()
    override fun createSocket(host: InetAddress, port: Int, from: InetAddress, fromPort: Int) = throw IOException()
}

/** `tls`, with another way to read from it. */
private class CountedTls(private val tls: SSLSocket, counted: (InputStream) -> InputStream) : SSLSocket() {
    private val input by lazy { counted(tls.inputStream) }

    override fun getInputStream() = input
    override fun getOutputStream() = tls.outputStream
    override fun startHandshake() = tls.startHandshake()
    override fun getSession() = tls.session
    override fun getHandshakeSession() = tls.handshakeSession
    override fun getApplicationProtocol(): String? = tls.applicationProtocol
    override fun getSSLParameters(): SSLParameters = tls.sslParameters
    override fun setSSLParameters(it: SSLParameters) { tls.sslParameters = it }
    override fun getSupportedProtocols(): Array<String> = tls.supportedProtocols
    override fun getEnabledProtocols(): Array<String> = tls.enabledProtocols
    override fun setEnabledProtocols(it: Array<String>) { tls.enabledProtocols = it }
    override fun getSupportedCipherSuites(): Array<String> = tls.supportedCipherSuites
    override fun getEnabledCipherSuites(): Array<String> = tls.enabledCipherSuites
    override fun setEnabledCipherSuites(it: Array<String>) { tls.enabledCipherSuites = it }
    override fun addHandshakeCompletedListener(it: HandshakeCompletedListener) = tls.addHandshakeCompletedListener(it)
    override fun removeHandshakeCompletedListener(it: HandshakeCompletedListener) = tls.removeHandshakeCompletedListener(it)
    override fun getUseClientMode() = tls.useClientMode
    override fun setUseClientMode(it: Boolean) { tls.useClientMode = it }
    override fun getNeedClientAuth() = tls.needClientAuth
    override fun setNeedClientAuth(it: Boolean) { tls.needClientAuth = it }
    override fun getWantClientAuth() = tls.wantClientAuth
    override fun setWantClientAuth(it: Boolean) { tls.wantClientAuth = it }
    override fun getEnableSessionCreation() = tls.enableSessionCreation
    override fun setEnableSessionCreation(it: Boolean) { tls.enableSessionCreation = it }
    override fun getInetAddress(): InetAddress? = tls.inetAddress
    override fun getPort() = tls.port
    override fun setSoTimeout(it: Int) { tls.soTimeout = it }
    override fun getSoTimeout() = tls.soTimeout
    override fun isConnected() = tls.isConnected
    override fun isClosed() = tls.isClosed
    override fun isInputShutdown() = tls.isInputShutdown
    override fun isOutputShutdown() = tls.isOutputShutdown
    override fun close() = tls.close()
}
