package chat.dilla.app

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith

/** The keystore with the phone's own Keystore key, which no JVM test has. */
@RunWith(AndroidJUnit4::class)
class KeysOnThePhone {
    @Test fun aSecretIsKeptReadAgainAndDeleted() {
        val dir = InstrumentationRegistry.getInstrumentation().targetContext.noBackupFilesDir.resolve("keys-test")
        try {
            val keys = SealedKeys(dir, KeystoreSealer("chat.dilla.keys.test"))
            keys.set("an account", byteArrayOf(1, 2, 3))
            assertArrayEquals(byteArrayOf(1, 2, 3), SealedKeys(dir, KeystoreSealer("chat.dilla.keys.test")).get("an account"))
            keys.set("an account", byteArrayOf(4))
            assertArrayEquals(byteArrayOf(4), keys.get("an account"))
            keys.delete("an account")
            assertNull(keys.get("an account"))
        } finally {
            dir.listFiles()?.forEach { it.delete() }
            dir.delete()
        }
    }
}
