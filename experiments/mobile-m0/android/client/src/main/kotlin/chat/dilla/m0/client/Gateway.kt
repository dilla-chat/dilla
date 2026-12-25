// area: the gateway and HTTP
package chat.dilla.m0.client

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.trySendBlocking
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.Interceptor
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import okio.ByteString.Companion.toByteString
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

private const val PROTOCOL = "dilla.v1"

/** Opens a socket to the gateway at `url`, as `Http.gateway` gives it. A message over `limit` ends it with E_TOO_LARGE. */
internal suspend fun openSocket(url: String, limit: Int = 5 shl 20, base: OkHttpClient = instanceClient): GatewaySocket {
    val address = (if (url.startsWith("ws")) "http" + url.drop(2) else "").toHttpUrlOrNull() ?: throw DillaError("E_ADDRESS")
    if (!address.isHttps && address.host !in setOf("127.0.0.1", "::1", "localhost")) throw DillaError("E_INSECURE")
    val meter = Meter(limit + (64 shl 10))
    val client = meter.over(base, address.isHttps).newBuilder()
        .callTimeout(30, TimeUnit.SECONDS) // Until the socket is open.
        .addInterceptor(Upgrade)
        .build()
    val request = Request.Builder().url(address).header("Sec-WebSocket-Protocol", PROTOCOL).build()
    return suspendCancellableCoroutine { opened ->
        // Holds none: the thread that reads the connection waits until the frame before was taken, and then so does the server.
        val frames = Channel<ByteArray>(Channel.RENDEZVOUS)
        val over = CompletableDeferred<DillaError>()
        val socket = client.newWebSocket(request, object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                if (response.header("Sec-WebSocket-Protocol") != PROTOCOL) return end(webSocket, DillaError("E_DECODE"))
                opened.resume(OkHttpSocket(webSocket, frames, over))
            }

            override fun onMessage(webSocket: WebSocket, bytes: ByteString) {
                if (bytes.size > limit) return end(webSocket, DillaError("E_TOO_LARGE"))
                meter.handedOn(bytes.size)
                if (frames.trySendBlocking(bytes.toByteArray()).isFailure) webSocket.cancel()
            }

            // The protocol has none.
            override fun onMessage(webSocket: WebSocket, text: String) = end(webSocket, DillaError("E_DECODE"))

            /** The reason is the server's text. */
            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) =
                end(webSocket, DillaError(Origin.INSTANCE, "E_CLOSED_$code"))

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) =
                end(webSocket, (t as? Refused)?.why ?: coded(t))

            /** The first reason counts. */
            private fun end(webSocket: WebSocket, why: DillaError) {
                over.complete(why)
                frames.close(why)
                webSocket.cancel()
                if (opened.isActive) opened.resumeWithException(why)
            }
        })
        opened.invokeOnCancellation { socket.cancel() } // Also when it is open and nobody has it yet.
    }
}

/** OkHttp offers to compress and would unpack a message to any size, and it reads and closes what is no upgrade by itself. */
private object Upgrade : Interceptor {
    override fun intercept(chain: Interceptor.Chain): Response {
        val response = chain.proceed(chain.request().newBuilder().removeHeader("Sec-WebSocket-Extensions").build())
        if (response.code == 101) return response.newBuilder().removeHeader("Sec-WebSocket-Extensions").build()
        chain.call().cancel()
        throw Refused(response.code)
    }
}

private class Refused(status: Int) : IOException() {
    val why = if (status in 300..399) DillaError("E_REDIRECT") else DillaError(Origin.INSTANCE, "E_HTTP_$status", status)
}

/** `over` is why the connection ended, once it did. */
private class OkHttpSocket(
    private val socket: WebSocket,
    private val frames: Channel<ByteArray>,
    private val over: CompletableDeferred<DillaError>,
) : GatewaySocket {
    override suspend fun send(frame: ByteArray) {
        if (over.isCompleted) throw over.await()
        if (!socket.send(frame.toByteString())) throw DillaError("E_NETWORK")
    }

    override suspend fun receive(): ByteArray = frames.receive()

    override suspend fun shut() {
        frames.close(DillaError("E_CLOSED"))
        frames.cancel() // Or the thread that reads would wait for its frame to be taken.
        try {
            // OkHttp would give the server a minute to say goodbye too.
            if (socket.close(1000, null)) withTimeoutOrNull(2000) { over.join() }
        } finally {
            socket.cancel()
        }
    }
}
