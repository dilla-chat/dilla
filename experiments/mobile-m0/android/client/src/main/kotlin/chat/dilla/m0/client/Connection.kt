// area: the gateway and HTTP
package chat.dilla.m0.client

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

/** One frame of protocol/02 § Gateway frames: `[op, n, group | null, payload]`. */
internal class Frame(val op: Int, val group: Id?, val payload: List<Cbor>, val n: ULong = 0u) {
    val encoded get() = Cbor.of(Cbor.Uint(op.toULong()), Cbor.Uint(n), group?.let { Cbor.Bytes(it.bytes) } ?: Cbor.Null, Cbor.Items(payload)).encoded

    companion object {
        const val HELLO = 0
        const val IDENTIFY = 1
        const val READY = 3
        const val INVALID_SESSION = 5
        const val HEARTBEAT = 6
        const val RECONNECT = 8
        const val ERROR = 9
        const val COMMIT_ACK = 12
        const val HANDSHAKE = 16
        const val COMMIT_NEEDED = 17
        const val MESSAGE = 19
        const val DELETED = 21
        const val COMMUNITY_CHANGED = 54
        const val REQUEST = 59
        const val RESPONSE = 60

        fun decode(bytes: ByteArray): Frame {
            val parts = Cbor.decode(bytes).items(4)
            val op = parts[0].uint().coerceAtMost(255u).toInt() // One this client does not know is passed over.
            return Frame(op, (parts[2] as? Cbor.Bytes)?.let { Id(it.bytes(16)) }, parts[3].items(), parts[1].uint())
        }
    }
}

/** The server deleted a message. */
internal class Deleted(val group: Id, val seq: ULong)

/**
 * A connection the gateway accepted. It ends once, for one reason, and every request without an answer ends with it. It is never
 * resumed: whoever connects again catches up, which finds the same and needs nothing kept from before. Only what was `deleted`
 * is found by nobody.
 */
internal class Connection private constructor(
    private val socket: GatewaySocket,
    private val patience: Patience,
    private val hello: List<Cbor>,
    private val unread: Unread,
) {
    private val scope = CoroutineScope(Dispatchers.Default)
    private val over = CompletableDeferred<DillaError>()
    private val waiting = ConcurrentHashMap<ULong, CompletableDeferred<Answer>>()
    private val asked = AtomicLong()
    private val heard = AtomicBoolean(true)
    @Volatile private var last = 0uL

    /** What the server says unasked. Closed with the reason when the connection ends. */
    val frames = Channel<Frame>(256)

    /** What the server deleted and the store does not know yet. The server says it once, and no catch-up says it again. */
    val deleted = LinkedBlockingQueue<Deleted>(MOST_DELETED)

    /** More came than anybody took, and some is gone. Catching up finds it. */
    val missed = AtomicBoolean()
    val isOver get() = over.isCompleted

    /** How long a device waits that was not asked to commit: this, and any part of the second. */
    val volunteersAfter get() = Patience.asked(hello[7].uint()) to Patience.asked(hello[8].uint())

    private fun start() {
        scope.launch { endingWith { while (true) take(socket.receive()) } }
        scope.launch {
            endingWith {
                while (true) {
                    delay(hello[3].uint().coerceIn(1_000u, 60_000u).toLong())
                    if (!heard.getAndSet(false)) throw DillaError("E_TIMEOUT")
                    say(Frame.HEARTBEAT, null, Cbor.Uint(last), Cbor.Uint(0u))
                }
            }
        }
    }

    private suspend fun endingWith(body: suspend () -> Unit) = try {
        body()
    } catch (e: CancellationException) {
        throw e
    } catch (e: Exception) {
        end(coded(e))
    }

    private fun end(why: DillaError) {
        over.complete(why)
        frames.close(why)
        waiting.values.forEach { it.completeExceptionally(why) }
    }

    private fun take(bytes: ByteArray) {
        heard.set(true)
        val frame = Frame.decode(bytes)
        if (frame.n > last) last = frame.n
        when (frame.op) {
            Frame.RESPONSE -> {
                val (id, status, body) = frame.payload.takeIf { it.size >= 3 } ?: throw DillaError("E_DECODE")
                waiting.remove(id.uint())?.complete(Answer(status.uint().coerceAtMost(999u).toInt(), body.bytes()))
            }
            Frame.HANDSHAKE, Frame.COMMIT_NEEDED, Frame.MESSAGE, Frame.DELETED, Frame.COMMUNITY_CHANGED -> {
                if (bytes.size > LARGEST_EVENT) throw DillaError("E_TOO_LARGE")
                if (frame.op == Frame.DELETED) noted(frame)
                if (frames.trySend(frame).isFailure) {
                    unread.all()
                    missed.set(true)
                }
            }
            else -> refusal(frame)?.let { throw it }
        }
    }

    /** The group is not shown from here on: it may be long before the frame has its turn. */
    private fun noted(frame: Frame) {
        val group = frame.group ?: throw DillaError("E_DECODE")
        if (!deleted.offer(Deleted(group, frame.payload.firstOrNull()?.uint() ?: throw DillaError("E_DECODE")))) throw DillaError("E_TOO_LARGE")
        unread.again(group)
    }

    suspend fun say(op: Int, group: Id?, vararg payload: Cbor) = socket.send(Frame(op, group, payload.asList()).encoded)

    /**
     * A route of protocol/09 § Socket requests. A refusal is thrown as the instance's code with its status. Without a status, or
     * with one from 500 on, nobody knows whether the server did it.
     */
    suspend fun ask(method: String, route: String, body: ByteArray = ByteArray(0)): ByteArray {
        val id = asked.incrementAndGet().toULong()
        val answer = CompletableDeferred<Answer>()
        waiting[id] = answer
        try {
            if (isOver) throw over.await()
            say(Frame.REQUEST, null, Cbor.Uint(id), Cbor.Text(method), Cbor.Text(route), Cbor.Bytes(body), Cbor.Null)
            val got = withTimeoutOrNull(patience.answer) { answer.await() } ?: throw DillaError("E_TIMEOUT")
            if (got.status !in 200..299) throw Http.refusal(got)
            return got.body
        } finally {
            waiting.remove(id)
        }
    }

    suspend fun shut() {
        end(DillaError("E_CLOSED"))
        scope.cancel()
        socket.shut()
        scope.coroutineContext.job.join() // Nothing is `deleted` after this.
    }

    companion object {
        /** A message is far smaller. Up to 256 of them wait here. */
        private const val LARGEST_EVENT = 256 shl 10
        private const val MOST_DELETED = 4096

        /** Wire, encryption and media: the pages allow one of each. */
        private val VERSIONS = listOf(10uL, 1uL, 1uL)

        /** The token goes to the server this phone signed in to, and to no other that took its address. */
        suspend fun open(socket: GatewaySocket, instance: ByteArray, token: String, patience: Patience, unread: Unread = Unread()): Connection {
            suspend fun next(op: Int): List<Cbor> {
                while (true) {
                    val frame = Frame.decode(socket.receive())
                    if (frame.op == op) return frame.payload
                    refusal(frame)?.let { throw it }
                }
            }
            try {
                return withTimeoutOrNull(30_000) {
                    val hello = next(Frame.HELLO)
                    if (hello.size < 9) throw DillaError("E_DECODE")
                    if (!hello[5].bytes(16).contentEquals(instance)) throw DillaError("E_OTHER_INSTANCE")
                    if (VERSIONS.indices.any { Cbor.Uint(VERSIONS[it]) !in hello[it].items() }) throw DillaError("E_VERSION")
                    val identify = listOf(Cbor.Text(token)) + VERSIONS.map(Cbor::Uint) + Cbor.Uint(0u)
                    socket.send(Frame(Frame.IDENTIFY, null, identify).encoded)
                    val ready = next(Frame.READY)
                    if (ready.size < 9 || ready.subList(4, 7) != VERSIONS.map(Cbor::Uint)) throw DillaError("E_VERSION")
                    Connection(socket, patience, hello, unread).also { it.start() }
                } ?: throw DillaError("E_TIMEOUT")
            } catch (e: Exception) {
                withContext(NonCancellable) { socket.shut() }
                throw if (e is CancellationException) e else coded(e)
            }
        }

        /** The frames by which the server ends a connection. It closes the socket next. */
        private fun refusal(frame: Frame): DillaError? = when (frame.op) {
            Frame.INVALID_SESSION -> DillaError(Origin.INSTANCE, "E_UNAUTHENTICATED")
            Frame.RECONNECT -> DillaError(Origin.INSTANCE, "E_RECONNECT", retryAfterMs = (frame.payload.getOrNull(1) as? Cbor.Uint)?.value)
            Frame.ERROR -> DillaError(Origin.INSTANCE, Http.code(frame.payload.getOrNull(1)) ?: "E_GATEWAY")
            else -> null
        }
    }
}
