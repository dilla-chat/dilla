package chat.dilla.m0.client

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class TotpTest {
    private val key = "12345678901234567890".toByteArray()

    /** RFC 6238 appendix B, the SHA-1 rows: eight digits, and the secret as twenty ASCII characters. */
    @Test fun theValuesOfRfc6238() {
        val rows = mapOf(
            59L to "94287082", 1_111_111_109L to "07081804", 1_111_111_111L to "14050471", 1_234_567_890L to "89005924",
            2_000_000_000L to "69279037", 20_000_000_000L to "65353130",
        )
        for ((seconds, code) in rows) assertEquals(code, Totp.code(key, seconds / 30, 8))
    }

    @Test fun aSecretIsBase32() {
        assertArrayEquals(key, Totp.key("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"))
        assertArrayEquals("foo".toByteArray(), Totp.key("mzxw6==="))
        assertThrows(DillaError::class.java) { Totp.key("not base32!") }
    }
}
