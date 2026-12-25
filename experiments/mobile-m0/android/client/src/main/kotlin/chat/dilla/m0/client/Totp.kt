// area: none
package chat.dilla.m0.client

import java.nio.ByteBuffer
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/** The authenticator app of the test account (RFC 6238: HMAC-SHA1, steps of 30 seconds). A person's own app does this. */
internal object Totp {
    fun code(key: ByteArray, counter: Long, digits: Int = 6): String {
        val mac = Mac.getInstance("HmacSHA1").apply { init(SecretKeySpec(key, "HmacSHA1")) }
            .doFinal(ByteBuffer.allocate(8).putLong(counter).array())
        val word = ByteBuffer.wrap(mac).getInt(mac.last().toInt() and 0x0f) and 0x7fff_ffff
        return "$word".padStart(digits, '0').takeLast(digits)
    }

    fun key(base32: String): ByteArray {
        val bits = base32.uppercase().trimEnd('=').map { "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".indexOf(it) }
        if (-1 in bits) throw DillaError("E_BAD_SECRETS")
        val binary = bits.joinToString("") { it.toString(2).padStart(5, '0') }
        return ByteArray(binary.length / 8) { binary.substring(8 * it, 8 * it + 8).toInt(2).toByte() }
    }
}
