// area: the gateway and HTTP
package chat.dilla.m0.client

import okhttp3.ConnectionPool
import okhttp3.Dispatcher
import okhttp3.OkHttpClient
import okhttp3.Protocol
import java.io.FilterInputStream
import java.io.IOException
import java.io.InputStream
import java.net.InetAddress
import java.net.Socket
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import javax.net.SocketFactory
import javax.net.ssl.HandshakeCompletedListener
import javax.net.ssl.SSLParameters
import javax.net.ssl.SSLSocket
import javax.net.ssl.SSLSocketFactory

/** What every connection to an instance starts from. No cookie and no cache: OkHttp has none unless it is given one. */
internal val instanceClient: OkHttpClient = OkHttpClient.Builder()
    // Some of OkHttp's checks on what a server says throw on its own threads, where nobody can catch them: on Android that
    // would end the app. The request ends all the same, and the exception's text may name the address.
    .dispatcher(Dispatcher(Executors.newCachedThreadPool { work ->
        Thread(work, "instance").apply { isDaemon = true; setUncaughtExceptionHandler { _, _ -> } }
    }))
    // One would carry a password or a token to where it points.
    .followRedirects(false)
    .followSslRedirects(false)
    // HTTP/2 takes 16 MiB for each answer before anybody reads.
    .protocols(listOf(Protocol.HTTP_1_1))
    .connectTimeout(15, TimeUnit.SECONDS)
    .readTimeout(30, TimeUnit.SECONDS)
    .writeTimeout(30, TimeUnit.SECONDS)
    .build()

/** More came than the client takes. */
internal class TooLarge : IOException()

/**
 * Counts what arrives on one connection, and ends it when more came than `most`. OkHttp keeps a whole WebSocket message, the
 * line with a chunk's size, and an answer to every ping before it tells anybody, and has no limit for them. So the count is
 * taken where the bytes leave the socket, after TLS and before OkHttp has them.
 */
internal class Meter(private val most: Int) {
    private var kept = 0L

    /** A message was handed on, with what one head for it takes. What else came stays counted. */
    fun handedOn(size: Int) {
        kept = maxOf(0, kept - size - (if (size < 126) 2 else if (size < 65536) 4 else 10))
    }

    /** `client` with one connection of its own, which this counts. */
    fun over(client: OkHttpClient, tls: Boolean): OkHttpClient = client.newBuilder()
        .connectionPool(ConnectionPool(0, 1, TimeUnit.NANOSECONDS))
        .apply {
            if (!tls) socketFactory(Plain()) else sslSocketFactory(Tls(client.sslSocketFactory), checkNotNull(client.x509TrustManager))
        }
        .build()

    private inner class Counted(input: InputStream) : FilterInputStream(input) {
        override fun read(): Int = super.read().also { if (it >= 0) count(1) }
        override fun read(b: ByteArray, off: Int, len: Int): Int = super.read(b, off, len).also { if (it > 0) count(it) }

        private fun count(more: Int) {
            kept += more
            if (kept > most) throw TooLarge()
        }
    }

    /** OkHttp asks for a socket and connects it by itself; the rest of a factory it does not use. */
    private inner class Plain : SocketFactory() {
        override fun createSocket(): Socket = object : Socket() {
            override fun getInputStream(): InputStream = Counted(super.getInputStream())
        }

        override fun createSocket(host: String, port: Int) = throw IOException()
        override fun createSocket(host: String, port: Int, from: InetAddress, fromPort: Int) = throw IOException()
        override fun createSocket(host: InetAddress, port: Int) = throw IOException()
        override fun createSocket(host: InetAddress, port: Int, from: InetAddress, fromPort: Int) = throw IOException()
    }

    /** And puts TLS over it. Counting below TLS would miss Android's own TLS, which reads the connection past the socket. */
    private inner class Tls(private val real: SSLSocketFactory) : SSLSocketFactory() {
        override fun createSocket(socket: Socket, host: String, port: Int, close: Boolean): Socket =
            CountedTls(real.createSocket(socket, host, port, close) as SSLSocket, ::Counted)

        override fun getDefaultCipherSuites(): Array<String> = real.defaultCipherSuites
        override fun getSupportedCipherSuites(): Array<String> = real.supportedCipherSuites
        override fun createSocket(host: String, port: Int) = throw IOException()
        override fun createSocket(host: String, port: Int, from: InetAddress, fromPort: Int) = throw IOException()
        override fun createSocket(host: InetAddress, port: Int) = throw IOException()
        override fun createSocket(host: InetAddress, port: Int, from: InetAddress, fromPort: Int) = throw IOException()
    }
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
