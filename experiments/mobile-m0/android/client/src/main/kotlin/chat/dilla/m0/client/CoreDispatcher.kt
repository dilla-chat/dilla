// area: the running client: the store and its key, the state the screens read
package chat.dilla.m0.client

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import uniffi.m0_core_ffi.HeaderMode
import uniffi.m0_core_ffi.LockMode
import uniffi.m0_core_ffi.M0Core
import uniffi.m0_core_ffi.M0Exception
import uniffi.m0_core_ffi.shortHash
import java.io.File
import java.nio.channels.FileChannel
import java.nio.file.Files
import java.nio.file.StandardOpenOption.CREATE
import java.nio.file.StandardOpenOption.READ
import java.nio.file.StandardOpenOption.WRITE
import java.nio.file.attribute.PosixFilePermissions
import java.security.SecureRandom

/**
 * The one place the shared core and its store are reached from: one call at a time, and never on the caller's thread. A call
 * that began is finished though its caller was cancelled.
 */
internal class CoreDispatcher(private val folder: File, private val keys: KeyStore, private val address: () -> String) {
    private val lane = Dispatchers.IO.limitedParallelism(1)
    private val store = File(folder, "store.db")

    /** There while an erase is not finished. */
    private val erasing = File(folder, "store.db.erasing")

    /** Touched on the lane only, as the files are. Null: the store is closed. */
    private var core: M0Core? = null

    /**
     * Opens the store, or makes an empty one. The lock is taken before the store opens and freed after it closes, so a second
     * program gets E_STORE_LOCKED.
     */
    suspend fun open() = onLane("E_STORE_OPEN") { openNow() }

    /** Runs `body` on the core. A closed store answers E_CORE_SHUT and is not opened: somebody closed it on purpose. */
    suspend fun <T> run(body: (M0Core) -> T): T = onLane("E_CORE") { body(core ?: throw SHUT) }

    /** Whether there is a store to open. An erase that was cut short is finished first. */
    suspend fun exists(): Boolean = onLane("E_STORE_ERASE") {
        if (erasing.exists()) eraseNow()
        core != null || store.exists()
    }

    /** Closes the store and frees its lock. */
    suspend fun shut() = onLane("E_STORE_OPEN") { shutNow() }

    /** Makes the store unreadable, by its key first, and deletes it. */
    suspend fun erase() = onLane("E_STORE_ERASE") { eraseNow() }

    private suspend fun <T> onLane(other: String, body: () -> T): T = withContext(lane) {
        try {
            body()
        } catch (e: DillaError) {
            throw e
        } catch (e: CancellationException) {
            throw e
        } catch (e: M0Exception.Core) {
            throw DillaError(Origin.CORE, e.code)
        } catch (_: Exception) {
            throw DillaError(other) // Its text might name something.
        }
    }

    private fun openNow() {
        if (core != null) return
        if (erasing.exists()) eraseNow()
        makeFolder()
        val name = keyName()
        var secret = keys.load(name)
        if (secret == null && !store.exists()) {
            secret = ByteArray(48).also(SecureRandom()::nextBytes)
            keys.save(name, secret) // Before the store is made.
        }
        // A store whose key is gone cannot be read again, and a new key would only hide that.
        if (secret?.size != 48) throw DillaError("E_STORE_KEY_LOST")
        // 32 bytes of key and 16 of salt. The header is readable on iOS's account (store.rs), and both phones do the same.
        core = M0Core.open(store.path, secret.copyOf(32), secret.copyOfRange(32, 48), HeaderMode.READABLE, LockMode.HELD)
    }

    private fun shutNow() {
        val open = core ?: return
        core = null
        // The store is closed whatever this answers.
        open.use { try { it.shut() } catch (_: M0Exception) { } }
    }

    /** The mark is on the disk before anything goes, so whatever cuts this short, the next open finishes it. */
    private fun eraseNow() {
        shutNow()
        val name = keyName()
        makeFolder()
        FileChannel.open(erasing.toPath(), CREATE, WRITE).use { it.force(true) }
        FileChannel.open(folder.toPath(), READ).use { it.force(true) }
        keys.remove(name)
        // The lock's file stays (store.rs says why).
        for (suffix in listOf("", "-wal", "-shm", "-journal")) Files.deleteIfExists(File(store.path + suffix).toPath())
        Files.delete(erasing.toPath())
    }

    private fun makeFolder() {
        Files.createDirectories(folder.toPath(), PosixFilePermissions.asFileAttribute(PosixFilePermissions.fromString("rwx------")))
    }

    /** By the address in its one spelling, and hashed: the name would be readable in the key store. */
    private fun keyName() = "store-" + shortHash(address().toByteArray()).hex()

    companion object {
        val SHUT get() = DillaError(Origin.CORE, "E_CORE_SHUT")
    }
}
