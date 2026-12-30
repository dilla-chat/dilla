package chat.dilla.engine

import android.test.InstrumentationTestCase
import java.io.File

/** The library loads on the phone, takes the system's certificates, and opens an engine over an empty folder. */
class SmokeTest : InstrumentationTestCase() {
    private class Keys : KeyStore {
        private val held = HashMap<String, ByteArray>()
        override fun get(account: String): ByteArray? = held[account]
        override fun set(account: String, secret: ByteArray) { held[account] = secret.copyOf() }
        override fun delete(account: String) { held.remove(account) }
    }

    fun testTheEngineOpensOverAnEmptyFolder() {
        val store = java.security.KeyStore.getInstance("AndroidCAStore").apply { load(null) }
        val roots = store.aliases().toList().mapNotNull { store.getCertificate(it)?.encoded }
        assertTrue("the system has certificates", roots.size > 10)
        setRoots(roots)

        val context = instrumentation.targetContext
        val root = File(context.noBackupFilesDir, "dilla-smoke").apply { deleteRecursively() }
        val engine = Engine.open(root.path, Keys(), false)
        assertEquals(emptyList<InstanceRow>(), engine.instances())
        assertEquals("https://dilla.example/", canonicalAddress("https://dilla.example", false))
        // As on the desktop: a host alone is no address, and plain HTTP is only for tests.
        for (refused in listOf("dilla.example", "http://dilla.example")) {
            try {
                canonicalAddress(refused, false)
                throw AssertionError("$refused was taken")
            } catch (e: EngineException.Refused) {
                assertEquals("E_ADDRESS", e.code)
            }
        }
        try {
            engine.start("0")
            throw AssertionError("an instance that is not there was started")
        } catch (e: EngineException.Refused) {
            assertEquals("E_NO_INSTANCE", e.code)
        }
        root.deleteRecursively()
    }
}
