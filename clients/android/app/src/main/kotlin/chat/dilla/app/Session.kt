package chat.dilla.app

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import chat.dilla.model.Progress
import java.util.concurrent.Callable
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/** Which instance the app opens: an id, no secret. [gapsTold]: the instance whose history's gaps the person has closed. */
interface Remembered {
    var instance: String?
    var gapsTold: String?
    /** The instance whose "No history backup was found." the person has closed. */
    var noArchiveTold: String?
}

/** The restored history as Home says it (WayIn's card): [progress] while it comes and for a while after, [hasGaps] until closed. [endsIn]: when the finished progress goes. */
data class History(val progress: Progress?, val hasGaps: Boolean, val endsIn: Long?, val noArchive: Boolean = false)

/**
 * The client of one account, while the app is seen and only then: [start] when it comes to the front, [stop] when it goes, so that no file of the
 * store stays open in the background; while a voice call lives it runs on out of sight, and stops once the call ends there. Every start and stop is
 * on one thread of its own, in order. [changes] counts the client's changes (not its own numbers), and the pages read anew at each.
 */
class Session(
    private val engine: Engine,
    private val library: EngineLibrary,
    private val roots: () -> List<ByteArray>,
    private val remembered: Remembered,
    private val waitMs: Long = 1000,
) : CallLife {
    /** A voice call lives: the client runs on out of sight until it ends (VoiceHolder). */
    @Volatile private var holdsCall = false

    override fun callStarted() { holdsCall = true }

    /** The call ended: out of sight, the client stops now, as it would have when the app went. */
    override fun callEnded() {
        holdsCall = false
        calls.execute { if (!front.value && !holdsCall) end() }
    }

    private val calls = Executors.newSingleThreadExecutor { Thread(it, "engine").apply { isDaemon = true } }
    private val watcher = Executors.newSingleThreadExecutor { Thread(it, "engine-changes").apply { isDaemon = true } }
    private val version = MutableStateFlow(0L)
    private val front = MutableStateFlow(false)
    val changes: StateFlow<Long> = version
    val seen: StateFlow<Boolean> = front
    @Volatile private var running: PhoneClient? = null
    /** The time, for how long a finished restore stays said; a test sets its own. */
    var clock: () -> Long = System::currentTimeMillis
    /** The host of the instance that runs, read from the list once when it starts: the pages name it in every id, and read no list for it. */
    @Volatile var host: String? = null
        private set

    private var sawRestoring = false
    private var doneAt: Long? = null
    /** How many parts the restore that was seen had: a finished one no longer says. */
    private var parts = 0

    /**
     * What the pages say of [restore]: how much is back while it comes, and all of it for five seconds once it is done (only where it was seen
     * coming: a finished restore of an earlier day is no news). Gaps are said until the person closes them, once for each instance.
     */
    @Synchronized fun history(restore: RestoreView): History {
        val now = clock()
        return when (restore.phase) {
            RestorePhase.None -> History(null, hasGaps = false, endsIn = null)
            RestorePhase.NoArchive -> History(null, hasGaps = false, endsIn = null, noArchive = remembered.noArchiveTold != instance)
            RestorePhase.Restoring -> { sawRestoring = true; parts = restore.total; History(Progress(restore.done, restore.total), hasGaps = false, endsIn = null) }
            // The join pass after the chunks: the card stays, and its five seconds start when that is done too.
            RestorePhase.Joining -> { doneAt = null; History(Progress(parts, parts, restore.joining), hasGaps = false, endsIn = null) }
            RestorePhase.Done -> {
                if (sawRestoring && doneAt == null) doneAt = now
                val left = doneAt?.let { RESTORED_SHOWN_MS - (now - it) }?.takeIf { it > 0 }
                History(left?.let { Progress(parts, parts) }, hasGaps = restore.gaps > 0 && remembered.gapsTold != instance, endsIn = left)
            }
        }
    }

    /** That some of the history could not be restored, or that there is no backup of it, has been read: it is not said again for this instance. */
    fun closeHistory(restore: RestoreView) { if (restore.phase == RestorePhase.NoArchive) remembered.noArchiveTold = instance else remembered.gapsTold = instance }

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
                remembered.instance?.let { id ->
                    runCatching { run(engine.start(id), id) }.onFailure { failure ->
                        // A device the instance removed, or an instance that is not there (any more): Start, with the engine's code.
                        if (failure.code in GONE) { leftWith = failure.code; remembered.instance = null }
                    }
                }
            }
            version.update { it + 1 }
        }
    }

    /**
     * The app is not seen any more. With [changingConfigurations] it is the same activity made anew (the phone turned, the text grew): the
     * client goes on, and the store and the connection stay open.
     */
    /** Stops the client now, and answers once its store is closed: before a sign-in again on its instance. Blocks; never on the main thread. */
    fun stopNow() { calls.submit(Callable { end() }).get(20, TimeUnit.SECONDS) }

    fun stop(changingConfigurations: Boolean = false) {
        if (changingConfigurations) return
        front.value = false
        // While a call lives the client runs on, out of sight too: the call's end stops it (callEnded).
        calls.execute { if (!holdsCall) end() }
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

    /** Why the account went, where the engine says (the code of an erase not finished yet): Start says it once. */
    @Volatile private var leftWith: String? = null
    fun takeLeftWith(): String? = leftWith.also { leftWith = null }

    /** The account is not on this phone any more ([why]: the engine's code, if any): Start comes, and nothing is opened at the next start. */
    fun forget(why: String? = null) {
        leftWith = why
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
                val changed = try {
                    client.nextChange(waitMs)
                } catch (e: EngineException) {
                    // Stopped by itself, with whatever ended in the same change: one more change, so that a call is read again and goes.
                    version.update { it + 1 }
                    break
                }
                if (changed != null) version.update { it + 1 }
            }
        }
    }

    /** Stops the client. Its end is a change too: a call it held sees its room go (VoiceHolder). */
    private fun end() {
        val client = running ?: return
        running = null
        host = null
        runCatching { client.stop() }
        version.update { it + 1 }
    }
}

/** How long a finished restore stays said ("the view-model takes it away after five seconds", HomeState). */
private const val RESTORED_SHOWN_MS = 5_000L

/** What a start answers for an instance whose account is not on this phone any more. */
private val GONE = setOf("E_REVOKED", "E_NO_INSTANCE")
