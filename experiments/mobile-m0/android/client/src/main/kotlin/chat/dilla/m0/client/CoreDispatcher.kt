// area: the running client: the store and its key, the state the screens read
package chat.dilla.m0.client

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import uniffi.m0_core_ffi.HeaderMode
import uniffi.m0_core_ffi.LockMode
import uniffi.m0_core_ffi.M0Core
import uniffi.m0_core_ffi.M0Exception
import java.io.File
import java.util.concurrent.atomic.AtomicInteger

/**
 * The one place the shared core and its store are reached from: one call at a time, and never on the caller's thread. A call
 * that began is finished though its caller was cancelled.
 */
internal class CoreDispatcher(folder: File, keys: KeyStore) {
    private val lane = Dispatchers.IO.limitedParallelism(1)
    private val closings = AtomicInteger()

    /** Touched on the lane only. */
    private val files = StoreFiles(folder, keys)

    /** On the lane too. Null: the store is closed. */
    private var core: M0Core? = null

    /** How often somebody closed the store. Who works on it for a while remembers the number, and stops when there is another. */
    val closed: Int get() = closings.get()

    /**
     * Opens the store, or makes an empty one. The lock is taken before the store opens and freed after it closes, so a second
     * program gets E_STORE_LOCKED. With `closed` it answers E_CORE_SHUT when the store was closed since.
     */
    suspend fun open(closed: Int? = null) = onLane("E_STORE_OPEN") {
        if (closed != null && closed != closings.get()) throw SHUT
        openNow()
    }

    /** Runs `body` on the core. A closed store answers E_CORE_SHUT and is not opened: somebody closed it on purpose. */
    suspend fun <T> run(body: (M0Core) -> T): T = onLane("E_CORE") { body(core ?: throw SHUT) }

    /**
     * The core itself, for a call: its keys go from it to the sound inside Rust. Once the store is closed it answers
     * E_CORE_SHUT, or no more at all, so whoever holds it ends first.
     */
    suspend fun handle(): M0Core = run { it }

    /** Whether there is a store to open. An erase that was cut short is finished first. */
    suspend fun exists(): Boolean = onLane("E_STORE_ERASE") {
        if (core == null && files.isErasing) files.eraseAll()
        core != null || files.store.exists()
    }

    /** Closes the store and frees its lock. */
    suspend fun shut() {
        closings.incrementAndGet()
        onLane("E_STORE_OPEN") { shutNow() }
    }

    /** Closes the store, makes it unreadable, by its key first, and deletes it. E_STORE_LOCKED, and nothing goes, while another has it. */
    suspend fun erase() = onLane("E_STORE_ERASE") {
        shutNow()
        files.eraseAll()
    }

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
        files.open { secret ->
            val parts = listOf(secret, secret.copyOf(32), secret.copyOfRange(32, secret.size))
            try {
                // The header is readable on iOS's account (store.rs), and both phones do the same.
                core = M0Core.open(files.store.path, parts[1], parts[2], HeaderMode.READABLE, LockMode.HELD)
            } finally {
                for (part in parts) part.fill(0)
            }
        }
    }

    private fun shutNow() {
        val open = core ?: return
        core = null
        // The store is closed whatever this answers.
        open.use { try { it.shut() } catch (_: M0Exception) { } }
    }

    companion object {
        val SHUT get() = DillaError(Origin.CORE, "E_CORE_SHUT")
    }
}
