// area: the gateway and HTTP
package chat.dilla.m0.client

import kotlinx.coroutines.suspendCancellableCoroutine
import okhttp3.Call
import okhttp3.Callback
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.Response
import okio.BufferedSink
import java.io.IOException
import java.io.InterruptedIOException
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resumeWithException

/** Not a data class: a body may hold a token, and those print what they hold. */
internal class Answer(val status: Int, val body: ByteArray)

/** What an instance may make the client hold and wait for. */
internal class Limits(
    /** No route here answers more than a sealed backup, 4 MiB and a little. */
    val answer: Int = 5 shl 20,
    /** Of every status but a 2xx: a code, a text and a few numbers. */
    val refusal: Int = 16 shl 10,
    /** The whole request. A server that sends one byte now and then is never idle. */
    val seconds: Long = 30,
)

internal typealias Exchange = suspend (Request, Limits) -> Answer

/**
 * The routes that stay on HTTP (protocol/09 § Socket requests): what a device needs before it has a gateway connection, and
 * large bodies. The address is checked before anything is sent, and a wrong one throws then.
 */
internal class Http(
    server: String,
    allowLoopback: Boolean = false,
    /** Null: what the route needs. */
    private val limits: Limits? = null,
    private val exchange: Exchange = exchangeOver(instanceClient),
) {
    /** Where the instance lives, in its one spelling and with a slash at the end. */
    val address: HttpUrl by lazy { instanceAddress(server, allowLoopback) }

    /**
     * The socket's address, with TLS exactly when the instance is asked with it. Under the instance's own path, as every
     * request is: the session's token goes there, and somebody else may be at the root.
     */
    val gateway: String get() = under("/gateway").toString().replaceFirst("http", "ws")

    private fun under(path: String) = address.newBuilder().encodedPath(address.encodedPath.trimEnd('/') + path).build()

    /** Sends one request. `body` is CBOR. A status outside `ok` is thrown as the instance's code. */
    suspend fun call(
        method: String,
        path: String,
        body: ByteArray? = null,
        token: String? = null,
        ok: Set<Int> = setOf(200, 201, 204),
    ): Answer {
        val request = Request.Builder()
            .url(under(path))
            .method(method, body?.let(::Once))
            // OkHttp asks for gzip otherwise, and unpacks whatever comes.
            .header("Accept-Encoding", "identity")
        if (token != null) request.header("Authorization", "Bearer $token")
        // A sealed backup may take its time on a slow line.
        val answer = exchange(request.build(), limits ?: Limits(seconds = if (path.startsWith("/v1/backups/")) 120 else 30))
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
        private val CODE = Regex("E_[A-Z0-9_]{1,64}")

        /** The instance's refusal is [code, detail, retry_after_ms | null, …]. The detail is somebody's text and stays here. */
        fun refusal(answer: Answer): DillaError {
            val parts = try { Cbor.decode(answer.body).items(3) } catch (_: DillaError) { emptyList() }
            val code = (parts.getOrNull(0) as? Cbor.Text)?.value?.takeIf(CODE::matches)
            return DillaError(Origin.INSTANCE, code ?: "E_HTTP_${answer.status}", answer.status, (parts.getOrNull(2) as? Cbor.Uint)?.value)
        }
    }
}

/** Sends a request and reads its answer, and holds no more of it than `limits` allow. */
internal fun exchangeOver(client: OkHttpClient): Exchange = { request, limits ->
    // Room for the head and for what chunks put in between.
    val metered = Meter(limits.answer + (512 shl 10)).over(client, request.isHttps)
    val call = metered.newBuilder().callTimeout(limits.seconds, TimeUnit.SECONDS).build().newCall(request)
    suspendCancellableCoroutine { done ->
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
    is InterruptedIOException -> DillaError("E_TIMEOUT")
    else -> DillaError("E_NETWORK")
}

/**
 * Where the instance lives, by the desktop's rules (dilla-client/src/instances.rs, `canonical_instance`). They are asked of the
 * text as it was given: a parser has already taken out what they look for. An app's page or an invite is not made into its
 * server's address here: that is for the screen it is pasted on.
 */
private fun instanceAddress(typed: String, allowLoopback: Boolean): HttpUrl {
    val parts = if (typed.length > 2048 || UNSAFE.containsMatchIn(typed)) null else ADDRESS.matchEntire(typed)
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

/** Scheme, host and path. Nothing before the host: a name or a password there would hide where the address leads. */
private val ADDRESS = Regex("""(https?)://(\[[0-9a-f:.]+]|[^/@:\[\]]+)(?::\d{1,5})?(/.*)?""", RegexOption.IGNORE_CASE)
