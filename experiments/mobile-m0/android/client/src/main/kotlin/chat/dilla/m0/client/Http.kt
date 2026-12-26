// area: the gateway and HTTP
package chat.dilla.m0.client

import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.Call
import okhttp3.Callback
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.Interceptor
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.Response
import okio.BufferedSink
import java.io.IOException
import java.io.InterruptedIOException
import java.net.ProtocolException
import kotlin.coroutines.resumeWithException
import kotlin.time.Duration.Companion.seconds

/** Not a data class: a body may hold a token, and those print what they hold. */
internal class Answer(val status: Int, val body: ByteArray)

/** What an instance may make the client hold and wait for. */
internal class Limits(
    /** A sealed backup is the largest, 4 MiB and a little. `Http.call` allows the other routes less. */
    val answer: Int = 5 shl 20,
    /** Of every status but a 2xx: a code, a text and a few numbers. */
    val refusal: Int = 16 shl 10,
    /** The whole request, with the time it waits in line. A server that sends one byte now and then is never idle. */
    val seconds: Long = 30,
)

internal typealias Exchange = suspend (Request, Limits) -> Answer

/**
 * The routes that stay on HTTP (protocol/09 § Socket requests): what a device needs before it has a gateway connection, and
 * large bodies. The address is checked before anything is sent, and a wrong one throws then.
 */
internal class Http(
    private val server: String,
    private val allowLoopback: Boolean = false,
    /** Null: what the route needs. */
    private val limits: Limits? = null,
    private val exchange: Exchange = exchangeOver(instanceClient()),
) {
    /** Where the instance lives, in its one spelling and with a slash at the end. */
    val address: HttpUrl by lazy { instanceAddress(server, allowLoopback) }

    /**
     * The socket's address, with TLS exactly when the instance is asked with it. Under the instance's own path, as every
     * request is: the session's token goes there, and somebody else may be at the root.
     */
    val gateway: String get() = under("/gateway").toString().replaceFirst("http", "ws")

    /** The same line of requests, with other limits. */
    fun with(limits: Limits) = Http(server, allowLoopback, limits, exchange)

    private fun under(path: String) = address.newBuilder()
        .encodedPath(address.encodedPath.trimEnd('/') + path.substringBefore('?'))
        .encodedQuery(path.substringAfter('?', "").ifEmpty { null })
        .build()

    /** Sends one request. `body` is CBOR. A status outside `ok` is thrown as the instance's code. */
    suspend fun call(
        method: String,
        path: String,
        body: ByteArray? = null,
        token: String? = null,
        ok: Set<Int> = setOf(200, 201, 204),
    ): Answer {
        val url = under(path)
        val request = try {
            Request.Builder().url(url).method(method, body?.let(::Once))
                // OkHttp asks for gzip otherwise, and unpacks whatever comes.
                .header("Accept-Encoding", "identity")
                .apply { if (token != null) header("Authorization", "Bearer $token") }
                .build()
        } catch (_: IllegalArgumentException) {
            throw DillaError("E_DECODE") // OkHttp takes no line break and no letter with an accent for a header.
        }
        val answer = exchange(request, limits ?: limitsOf(path))
        if (answer.status !in ok) throw refusal(answer)
        return answer
    }

    /** OkHttp sends a request again by itself after some answers, unless its body can be written only once. */
    private class Once(private val bytes: ByteArray) : RequestBody() {
        override fun contentType() = CBOR
        override fun contentLength() = bytes.size.toLong()
        override fun isOneShot() = true
        override fun writeTo(sink: BufferedSink) {
            sink.write(bytes)
        }
    }

    companion object {
        private val CBOR = "application/cbor".toMediaType()
        private val CODE = Regex("E_[A-Z0-9_]{1,46}")

        private fun limitsOf(path: String) = path.substringBefore('?').let { when {
            // It may take its time on a slow line.
            it.startsWith("/v1/backups/") -> Limits(seconds = 120)
            it.endsWith("/device-list") -> Limits(answer = 1 shl 20)
            else -> Limits(answer = 64 shl 10)
        } }

        /** A code of the instance's, or null when it has not the form of one. */
        fun code(item: Cbor?): String? = (item as? Cbor.Text)?.value?.takeIf(CODE::matches)

        /** The instance's refusal is [code, detail, retry_after_ms | null, …]. The detail is somebody's text and stays here. */
        fun refusal(answer: Answer): DillaError {
            val parts = try { Cbor.decode(answer.body).items(3) } catch (_: DillaError) { emptyList() }
            return DillaError(Origin.INSTANCE, code(parts.getOrNull(0)) ?: "E_HTTP_${answer.status}", answer.status, (parts.getOrNull(2) as? Cbor.Uint)?.value)
        }
    }
}

/** Sends a request and reads its answer, and holds no more of it than `limits` allow. */
internal fun exchangeOver(
    client: OkHttpClient,
    // Room for the head and for what chunks put in between.
    meter: (Limits) -> Meter = { Meter(it.answer + (512 shl 10)) },
): Exchange = { request, limits ->
    val metered = meter(limits).over(client, request.url).newBuilder()
        .addNetworkInterceptor(::sensible)
        .build()
    val call = metered.newCall(request.newBuilder().url(Meter.NOWHERE).build())
    withTimeoutOrNull(limits.seconds.seconds) { answer(call, limits) } ?: throw DillaError("E_TIMEOUT")
}

private suspend fun answer(call: Call, limits: Limits): Answer = suspendCancellableCoroutine { done ->
    done.invokeOnCancellation { call.cancel() }
    call.enqueue(object : Callback {
        override fun onFailure(call: Call, e: IOException) = done.resumeWithException(coded(e))

        // Whatever this throws would go to the log, with the address.
        override fun onResponse(call: Call, response: Response) {
            val answer = runCatching { read(response, limits) }
            if (answer.isFailure) call.cancel() // Closing alone reads on for a while.
            runCatching { response.close() }
            done.resumeWith(answer.recoverCatching { throw coded(it) })
        }
    })
}

/** With a length below zero OkHttp can neither read the answer nor close it, and would keep its connection for used. */
private fun sensible(chain: Interceptor.Chain): Response = chain.proceed(chain.request()).also {
    if ((it.body?.contentLength() ?: 0) < -1) throw ProtocolException()
}

private fun read(response: Response, limits: Limits): Answer {
    if (response.code in 300..399) throw DillaError("E_REDIRECT")
    val limit = if (response.isSuccessful) limits.answer else limits.refusal
    val body = response.body ?: return Answer(response.code, ByteArray(0))
    if (body.contentLength() > limit || body.source().request(limit + 1L)) throw TooLarge()
    return Answer(response.code, body.source().readByteArray())
}

/** The text of a failure names the address, so only its kind goes on. */
internal fun coded(failure: Throwable): DillaError = when (failure) {
    is DillaError -> failure
    is TooLarge -> DillaError("E_TOO_LARGE")
    is Refused -> failure.why
    is InterruptedIOException -> DillaError("E_TIMEOUT")
    else -> DillaError("E_NETWORK")
}

/**
 * Where the instance lives, by the desktop's rules (dilla-client/src/instances.rs, `canonical_instance`). They are asked of the
 * text as it was given: a parser has already taken out what they look for. An app's page or an invite is not made into its
 * server's address here: that is for the screen it is pasted on.
 */
private fun instanceAddress(typed: String, allowLoopback: Boolean): HttpUrl {
    val parts = if (typed.toByteArray().size > 2048 || UNSAFE.containsMatchIn(typed)) null else ADDRESS.matchEntire(typed)
    val (scheme, host, path) = parts?.destructured ?: throw DillaError("E_ADDRESS")
    if (path.split('/').any { it == "." || it == ".." }) throw DillaError("E_ADDRESS")
    if (scheme.lowercase() != "https" && !(allowLoopback && host.lowercase() in setOf("127.0.0.1", "[::1]", "localhost"))) {
        throw DillaError("E_INSECURE")
    }
    val url = typed.toHttpUrlOrNull()
    val base = "${url?.encodedPath?.trimEnd('/')}/"
    // The desktop's program answers /assets/ by itself. An address is good on every client or on none.
    if (url == null || url.host.endsWith(".") || base.startsWith("/assets/")) throw DillaError("E_ADDRESS")
    return url.newBuilder().encodedPath(base).build()
}

/** White space, control characters, a query, a fragment (empty ones too), and what is hidden in an escape. */
private val UNSAFE = Regex("""[\s\p{Z}\p{Cc}\\\uFEFF?#]|%2e|%2f|%5c|%00""", RegexOption.IGNORE_CASE)

/**
 * Scheme, host and path. Nothing before the host: a name or a password there would hide where the address leads. The host is
 * plain ASCII, without an escape: OkHttp makes `ss` of a sharp s, and the desktop asks another server then.
 */
private val ADDRESS = Regex("""(https?)://(\[[0-9a-f:.]+]|[a-z0-9._-]+)(?::\d{1,5})?(/.*)?""", RegexOption.IGNORE_CASE)
