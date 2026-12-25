// area: the gateway and HTTP
package chat.dilla.m0.client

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
     * No other try can help, and only `DillaClient.startOver` leads on. Nothing was erased: that is for the person to say, and
     * for the screen to ask.
     */
    val onlyStartOverHelps: Boolean = false,
) : Exception(code) {
    /** One of the client's own. */
    constructor(code: String, status: Int? = null, onlyStartOverHelps: Boolean = false) :
        this(Origin.CLIENT, code, status, onlyStartOverHelps = onlyStartOverHelps)

    /** Origin and code are the failure; the rest only says what to do about it. */
    override fun equals(other: Any?) = other is DillaError && origin == other.origin && code == other.code
    override fun hashCode() = 31 * origin.hashCode() + code.hashCode()
    override fun toString() = "$origin $code"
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
    fun load(name: String): ByteArray?
    fun save(name: String, value: ByteArray)
    fun remove(name: String)
}
