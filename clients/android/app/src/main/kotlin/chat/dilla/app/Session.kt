package chat.dilla.app

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import java.util.concurrent.Callable
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/** Which instance the app opens: an id, no secret. */
interface Remembered {
    var instance: String?
}

/**
 * The client of one account, while the app is seen and only then: [start] when it comes to the front, [stop] when it goes, so that no file of the
 * store stays open in the background. Every start and stop is on one thread of its own, in order. [changes] counts the client's changes (not its own
 * numbers), and the pages read anew at each.
 */
class Session(
    private val engine: Engine,
    private val library: EngineLibrary,
    private val roots: () -> List<ByteArray>,
    private val remembered: Remembered,
    private val waitMs: Long = 1000,
) {
    private val calls = Executors.newSingleThreadExecutor { Thread(it, "engine").apply { isDaemon = true } }
    private val watcher = Executors.newSingleThreadExecutor { Thread(it, "engine-changes").apply { isDaemon = true } }
    private val version = MutableStateFlow(0L)
    private val front = MutableStateFlow(false)
    val changes: StateFlow<Long> = version
    val seen: StateFlow<Boolean> = front
    @Volatile private var running: PhoneClient? = null
    /** The host of the instance that runs, read from the list once when it starts: the pages name it in every id, and read no list for it. */
    @Volatile var host: String? = null
        private set

    /** The client that runs; E_STOPPED while none does. */
    fun client(): PhoneClient = running ?: throw EngineException("E_STOPPED")
    val instance: String? get() = remembered.instance

    fun start() {
        front.value = true
        calls.execute {
            // After a turn of the phone it runs still (stop(changingConfigurations)): nothing starts twice.
            if (running == null) {
                // Read anew at every start: an update of the phone can change them.
                runCatching { library.setRoots(roots()) }
                remembered.instance?.let { id -> runCatching { run(engine.start(id), id) } }
            }
            version.update { it + 1 }
        }
    }

    /**
     * The app is not seen any more. With [changingConfigurations] it is the same activity made anew (the phone turned, the text grew): the
     * client goes on, and the store and the connection stay open.
     */
    fun stop(changingConfigurations: Boolean = false) {
        if (changingConfigurations) return
        front.value = false
        calls.execute { end() }
    }

    /** After a sign-in: this instance is the one the app opens, now and at the next start. */
    fun use(instanceId: String) {
        remembered.instance = instanceId
        calls.execute {
            end()
            if (front.value) runCatching { run(engine.start(instanceId), instanceId) }
            version.update { it + 1 }
        }
    }

    /** The account is not on this phone any more: Start comes, and nothing is opened at the next start. */
    fun forget() {
        remembered.instance = null
        calls.execute { end(); version.update { it + 1 } }
    }

    /**
     * Whether this phone is a device of the account at [instanceId] already, as after an answer that was lost: its client is started, and asked until
     * it knows ([Phase.Loading] no more) or [timeoutMs] is over. If it is, it is the one that runs from now on. Blocks; never on the main thread.
     */
    fun isAdded(instanceId: String, timeoutMs: Long = 15_000): Boolean = calls.submit(Callable {
        end()
        val client = runCatching { engine.start(instanceId) }.getOrNull() ?: return@Callable false
        val until = System.currentTimeMillis() + timeoutMs
        var phase = runCatching { client.status().phase }.getOrNull()
        while (phase == Phase.Loading && System.currentTimeMillis() < until) {
            runCatching { client.nextChange(minOf(waitMs, until - System.currentTimeMillis()).coerceAtLeast(1)) }
            phase = runCatching { client.status().phase }.getOrNull()
        }
        if (phase == Phase.Ready) {
            remembered.instance = instanceId
            if (front.value) run(client, instanceId) else runCatching { client.stop() }
            version.update { it + 1 }
            true
        } else {
            runCatching { client.stop() }
            false
        }
    }).get(timeoutMs + 10_000, TimeUnit.MILLISECONDS)

    private fun run(client: PhoneClient, instanceId: String) {
        host = runCatching { engine.instances() }.getOrNull()?.firstOrNull { it.id == instanceId }?.host
        running = client
        watcher.execute {
            while (running === client) {
                val changed = try { client.nextChange(waitMs) } catch (e: EngineException) { break }
                if (changed != null) version.update { it + 1 }
            }
        }
    }

    private fun end() {
        val client = running ?: return
        running = null
        host = null
        runCatching { client.stop() }
    }
}
