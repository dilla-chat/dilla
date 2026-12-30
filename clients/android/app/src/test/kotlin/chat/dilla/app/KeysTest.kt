package chat.dilla.app

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class KeysTest {
    @get:Rule val folder = TemporaryFolder()

    /** Stands in for the Keystore's AES-GCM, which a JVM test does not have: it turns every byte, so that a plain write is seen. */
    private object Turning : Sealer {
        override fun seal(plain: ByteArray) = byteArrayOf(7) + plain.map { (it.toInt() xor 0x5a).toByte() }
        override fun open(sealed: ByteArray) = sealed.drop(1).map { (it.toInt() xor 0x5a).toByte() }.toByteArray()
    }

    @Test fun aKeyIsKeptSealedUnderANameNobodyCanRead() {
        val keys = SealedKeys(folder.root, Turning)
        keys.set("identity.ada", "secret-bytes".toByteArray())
        assertArrayEquals("secret-bytes".toByteArray(), keys.get("identity.ada"))
        val files = folder.root.listFiles().orEmpty()
        assertEquals(1, files.size)
        assertFalse("the name is not in the file's", files.single().name.contains("identity"))
        assertFalse("nothing is written in the clear", String(files.single().readBytes(), Charsets.ISO_8859_1).contains("secret"))
    }

    @Test fun aKeyIsReplacedWholeAndDeleted() {
        val keys = SealedKeys(folder.root, Turning)
        keys.set("a", byteArrayOf(1, 2, 3))
        keys.set("a", byteArrayOf(4))
        assertArrayEquals(byteArrayOf(4), keys.get("a"))
        assertNull(keys.get("b"))
        keys.delete("a")
        assertNull(keys.get("a"))
        assertEquals(0, folder.root.listFiles().orEmpty().size)
    }
}
