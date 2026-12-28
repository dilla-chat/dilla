// area: the gateway and HTTP
package chat.dilla.m0.client

import kotlin.random.Random

/** Who says that something failed. The same word from two of them is two errors. */
enum class Origin { CLIENT, CORE, INSTANCE }

/**
 * Why something failed: a code, and never a text of the server's, a name, an id or an address. It has no cause either,
 * because those of the network name the address.
 */
class DillaError(
    val origin: Origin,
    val code: String,
    /** The HTTP status, when the instance refused. */
    val status: Int? = null,
    /** How long the instance asks to wait: any number it likes. */
    val retryAfterMs: ULong? = null,
    /**
     * No other try can help, and only `DillaClient.startOver` leads on. It is said only of a phone that was never listed and so
     * has no messages. Nothing was erased: that is for the person to say, and for the screen to ask.
     */
    val onlyStartOverHelps: Boolean = false,
) : Exception(code) {
    /** One of the client's own. */
    constructor(code: String, status: Int? = null, onlyStartOverHelps: Boolean = false) :
        this(Origin.CLIENT, code, status, onlyStartOverHelps = onlyStartOverHelps)

    /** The instance said no, and it will again. It did not say that its session is over, or to come back later. */
    val isRefusal get() = status in 400..499 && status !in setOf(401, 425, 429)

    /** Nobody answered, or the instance has trouble that passes. */
    val passes get() = if (status == null) this in NO_ANSWER else !isRefusal

    /** Origin and code are the failure; the rest only says what to do about it. */
    override fun equals(other: Any?) = other is DillaError && origin == other.origin && code == other.code
    override fun hashCode() = 31 * origin.hashCode() + code.hashCode()
    override fun toString() = "$origin $code"

    internal companion object {
        /** The network's trouble. It is the same for the next request. */
        val NO_ANSWER = listOf("E_NETWORK", "E_TIMEOUT").map(::DillaError).toSet()
    }
}

/** One WebSocket to the instance's gateway: a binary message holds one frame. */
interface GatewaySocket {
    suspend fun send(frame: ByteArray)

    /** The next frame. A cancelled call may take one with it, so only a caller that is done cancels. */
    suspend fun receive(): ByteArray
    suspend fun shut()
}

/** Nanoseconds from any moment on. */
fun interface Clock {
    fun nanos(): Long
}

/**
 * Where the store's key lives: Android's Keystore on a phone. The client clears each array once the store is open, so `load`
 * gives one of its own away, and `save` keeps none.
 */
interface KeyStore {
    /** Null: there is none. When it cannot tell, because the phone is locked for one, it throws. */
    fun load(name: String): ByteArray?
    fun save(name: String, value: ByteArray)

    /** One that is not there is removed already: an erase that was cut short asks again. */
    fun remove(name: String)
}

/** The 16 bytes of an id, to compare and to look up. Printing one does not show it. */
internal class Id(val bytes: ByteArray) {
    val hex = bytes.hex()
    override fun equals(other: Any?) = other is Id && hex == other.hex
    override fun hashCode() = hex.hashCode()
    override fun toString() = "Id"
}

/** What the client waits for, in milliseconds. A test waits less. */
internal class Patience(
    /** For an answer on the socket. The server gives itself 60 s. */
    val answer: Long = 70_000,
    /** For the echo of a message whose answer was lost: the server may still be at it. */
    val echo: Long = 5_000,
    /** For a member's commit while a group is frozen. */
    val frozen: Long = 2_000,
    /** Until the server is told how far a group was read. */
    val cursor: Long = 30_000,
    /** How often a group is tried again for the list of somebody who removed something in it: 10 s or so in all. */
    val lists: Int = 3,
    private val first: Long = 500,
) {
    /** Longer after each failure up to half a minute, and not the same for two phones. */
    fun again(failures: Int): Long = minOf(first shl minOf(failures, 10), 30_000) + Random.nextLong(first)

    companion object {
        /** What a server asks for, up to ten minutes: any number may come. */
        fun asked(ms: ULong?): Long = (ms ?: 0uL).coerceAtMost(600_000uL).toLong()
    }
}
