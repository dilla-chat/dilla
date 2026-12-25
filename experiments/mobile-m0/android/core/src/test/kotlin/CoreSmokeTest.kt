import java.io.File
import org.junit.Assert
import org.junit.Assert.assertEquals
import org.junit.Test
import uniffi.m0_core_ffi.HeaderMode
import uniffi.m0_core_ffi.LockMode
import uniffi.m0_core_ffi.M0Core
import uniffi.m0_core_ffi.M0Exception

/** The small store `m0-seed offline --small` makes; build.gradle.kts names its folder. */
private object store {
    private val dir = File(System.getProperty("m0.store"))
    private val info = File(dir, "store.json").readText()
    private fun bytes(name: String): ByteArray =
        checkNotNull(Regex("\"$name\"\\s*:\\s*\"([0-9a-f]+)\"").find(info)) { "store.json has no $name" }
            .groupValues[1].chunked(2).map { it.toInt(16).toByte() }.toByteArray()

    val path: String = File(dir, "store.db").path
    val key get() = bytes("key")
    val salt get() = bytes("salt")
    val bigGroup get() = bytes("big_group")
}

/** The generated Kotlin against the library built for this computer. */
class CoreSmokeTest {
    @Test fun theGeneratedGlueOpensAndPages() {
        val core = M0Core.open(store.path, store.key, store.salt, HeaderMode.READABLE, LockMode.HELD)
        val rows = core.timeline(store.bigGroup, 0u, 50u)
        assertEquals(50, rows.size)
        core.shut()
    }

    @Test fun aSecondOpenIsAnErrorAndNotACrash() {
        val first = M0Core.open(store.path, store.key, store.salt, HeaderMode.READABLE, LockMode.HELD)
        val e = Assert.assertThrows(M0Exception.Core::class.java) {
            M0Core.open(store.path, store.key, store.salt, HeaderMode.READABLE, LockMode.HELD)
        }
        assertEquals("E_STORE_LOCKED", e.code)
        first.shut()
    }
}
