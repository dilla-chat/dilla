// area: the gateway and HTTP
package chat.dilla.m0.client

import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.charset.CharacterCodingException

/**
 * One item of the CBOR this protocol speaks: arrays of unsigned integers, bytes, texts and null, and nothing else.
 * Encoding is deterministic, and decoding refuses every other spelling of the same value. Printing one shows no content:
 * it may be a token or a message.
 */
sealed class Cbor {
    class Uint(val value: ULong) : Cbor()
    class Bytes(val value: ByteArray) : Cbor()
    class Text(val value: String) : Cbor()
    class Items(val value: List<Cbor>) : Cbor()
    data object Null : Cbor() {
        override fun toString() = "Cbor"
    }

    val encoded: ByteArray get() = ByteArrayOutputStream().also(::write).toByteArray()

    // One value has one spelling.
    override fun equals(other: Any?) = other is Cbor && encoded.contentEquals(other.encoded)
    override fun hashCode() = encoded.contentHashCode()
    override fun toString() = "Cbor"

    private fun write(out: ByteArrayOutputStream) {
        fun head(major: Int, value: ULong) {
            val (info, size) = when {
                value < 24u -> value.toInt() to 0
                value <= 0xffu -> 24 to 1
                value <= 0xffffu -> 25 to 2
                value <= 0xffff_ffffu -> 26 to 4
                else -> 27 to 8
            }
            out.write(major shl 5 or info)
            for (byte in size - 1 downTo 0) out.write((value shr 8 * byte).toInt())
        }
        fun string(major: Int, bytes: ByteArray) {
            head(major, bytes.size.toULong())
            out.write(bytes, 0, bytes.size)
        }
        when (this) {
            is Uint -> head(0, value)
            is Bytes -> string(2, value)
            is Text -> string(3, value.toByteArray())
            is Items -> {
                head(4, value.size.toULong())
                value.forEach { it.write(out) }
            }
            Null -> out.write(NULL)
        }
    }

    companion object {
        const val DEEPEST = 8

        /**
         * An object takes many times the bytes of the item it stands for, so a small answer of tiny items could fill a phone's
         * memory. No answer has nearly as many.
         */
        const val MOST_ITEMS = 1 shl 18
        private const val NULL = 0xf6

        fun of(vararg items: Cbor): Cbor = Items(items.asList())

        fun decode(bytes: ByteArray): Cbor {
            val reader = Reader(bytes)
            val item = reader.item(0)
            if (reader.left > 0) throw malformed()
            return item
        }

        private fun malformed() = DillaError("E_DECODE")
    }

    private class Reader(private val bytes: ByteArray) {
        private var at = 0
        private var items = 0
        val left get() = bytes.size - at

        /** Where the next `count` bytes start. */
        private fun take(count: ULong): Int {
            if (count > left.toULong()) throw malformed()
            return at.also { at += count.toInt() }
        }

        /** The argument of a head, in the shortest form only. */
        private fun argument(info: Int): ULong {
            if (info < 24) return info.toULong()
            if (info > 27) throw malformed()
            val size = 1 shl info - 24
            val from = take(size.toULong())
            val value = (from until from + size).fold(0uL) { all, i -> all shl 8 or (bytes[i].toULong() and 0xffu) }
            val least = if (info == 24) 24uL else 1uL shl 4 * size
            return if (value >= least) value else throw malformed()
        }

        fun item(depth: Int): Cbor {
            if (++items > MOST_ITEMS) throw malformed()
            val first = bytes[take(1u)].toInt() and 0xff
            if (first == NULL) return Null
            val value = argument(first and 0x1f)
            return when (first shr 5) {
                0 -> Uint(value)
                2 -> take(value).let { Bytes(bytes.copyOfRange(it, at)) }
                3 -> take(value).let {
                    try {
                        Text(Charsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(bytes, it, at - it)).toString())
                    } catch (_: CharacterCodingException) {
                        throw malformed()
                    }
                }
                4 -> {
                    // Each item takes a byte or more, so a length nobody sent is refused before anything is made for it. The
                    // list grows with what arrived: eight nested ones may each claim all that is left.
                    if (depth == DEEPEST || value > left.toULong()) throw malformed()
                    Items(ArrayList<Cbor>().apply { repeat(value.toInt()) { add(item(depth + 1)) } })
                }
                else -> throw malformed()
            }
        }
    }

    // Reading a decoded value: each answers the value of the kind asked for, or E_DECODE.

    /** An array of at least `count` items: a later server may append some. */
    fun items(count: Int = 0): List<Cbor> = (this as? Items)?.value?.takeIf { it.size >= count } ?: throw malformed()
    fun uint(): ULong = (this as? Uint)?.value ?: throw malformed()
    fun text(): String = (this as? Text)?.value ?: throw malformed()

    /** Bytes, of exactly `count` when it is given. */
    fun bytes(count: Int? = null): ByteArray =
        (this as? Bytes)?.value?.takeIf { count == null || it.size == count } ?: throw malformed()
}

/** Lowercase, as ids stand in a path. */
internal fun ByteArray.hex() = joinToString("") { "%02x".format(it) }
