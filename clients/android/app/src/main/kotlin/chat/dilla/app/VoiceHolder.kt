package chat.dilla.app

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.PowerManager
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.concurrent.Executors

/**
 * A voice call's owner, as long as the process (DillaApp has it): the controller, the system's side, and the client the call was joined on,
 * held until the call ends, so that a call is never asked of another client. The session keeps that client running while the call lives, out
 * of sight too (Session's CallLife). After each change of the client it reads the call: the engine's end of it ends the service.
 */
class VoiceHolder(context: Context, private val session: Session, internal val refusals: Refusals) : CallControls {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val calls = Executors.newSingleThreadExecutor { Thread(it, "voice").apply { isDaemon = true } }.asCoroutineDispatcher()
    private val urgent = Executors.newSingleThreadExecutor { Thread(it, "voice-now").apply { isDaemon = true } }.asCoroutineDispatcher()
    /** The client the call lives in, from its join to its end. */
    @Volatile private var held: VoiceCalls? = null

    /** Where a new call's client comes from: the session's running one. A test on the phone gives its own. */
    var client: () -> VoiceCalls? = { runCatching { session.client() }.getOrNull() as? VoiceCalls }

    private val count = MutableStateFlow(0L)
    /** Counts the calls that started and ended: the pages read anew. */
    override val changes: StateFlow<Long> = count
    override val isLive: Boolean get() = controller.isLive
    /** A call was seen to be over: the pages keep what ended where no page read it, by reading the room with what is handed here. */
    var ended: suspend (read: () -> RoomView?) -> Unit = {}

    val system = AndroidCallSystem(context)
    val controller: CallController = CallController(system, VoiceLine(scope, calls, urgent) { held }, object : CallLife {
        override fun callStarted() {
            session.callStarted()
            routes.callStarted()
            count.value++
        }
        override fun callEnded() {
            held = null
            // Every way a call ends comes here: its routes go, and the screen is never left off at the ear.
            routes.callEnded()
            session.callEnded()
            count.value++
        }
    })

    /** The screen off at the ear while the route is the earpiece and a call lives (PROXIMITY_SCREEN_OFF_WAKE_LOCK, where the phone has it). */
    private val atTheEar = context.getSystemService(PowerManager::class.java)
        ?.takeIf { it.isWakeLockLevelSupported(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK) }
        ?.newWakeLock(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK, "dilla:proximity")
        ?.apply { setReferenceCounted(false) }

    /** Asks the person for BLUETOOTH_CONNECT: the activity in sight sets it (BluetoothAsk), null while none is. */
    var bluetoothAsker: (suspend () -> Boolean?)? = null
    /** A Join that waits for the permissions' answer. */
    val waitingJoin = WaitingJoin()

    private val bluetooth = object : BluetoothAccess {
        private var refused = false
        override val permission: BluetoothPermission get() = when {
            Build.VERSION.SDK_INT < 31 || ContextCompat.checkSelfPermission(context, Manifest.permission.BLUETOOTH_CONNECT) == PackageManager.PERMISSION_GRANTED -> BluetoothPermission.Allowed
            refused -> BluetoothPermission.Refused
            else -> BluetoothPermission.NotAsked
        }
        override suspend fun ask(): Boolean? {
            // With nothing in sight to ask from, or no answer (the activity went meanwhile), nothing is taken as refused: only a real no is.
            val asker = bluetoothAsker ?: return null
            val allowed = asker()
            if (allowed == false) refused = true
            return allowed
        }
    }

    /** The call's routes: the Outputs sheet's and the dock's state for the room (A6), and the person's pick. */
    val routes: AudioRoutes = AudioRoutes(system, { on -> atTheEar?.let { lock -> if (on) lock.acquire(AT_THE_EAR_MS) else if (lock.isHeld) lock.release() } }, bluetooth) { controller.routeChanged() }

    /** The room's pick in the Outputs sheet, by its Output.id. */
    override fun pickOutput(outputId: String) { scope.launch { routes.pick(outputId) } }
    override val routeState: StateFlow<Routes> get() = routes.state
    // Once answered the pages read anew: the engine tells of a change it took, not of one it did not.
    override fun setMuted(on: Boolean, answered: () -> Unit) = controller.setMuted(on) { answered(); count.value++ }
    override fun setDeafened(on: Boolean, answered: () -> Unit) = controller.setDeafened(on) { answered(); count.value++ }
    override fun leave() = controller.leave()

    init {
        controller.note = { note ->
            when (note) {
                VoiceNote.StartRefused -> Diag.note(DiagCode.VoiceStartRefused)
                VoiceNote.JoinFailed -> Diag.note(DiagCode.VoiceJoinFailed)
                VoiceNote.LeaveFailed -> Diag.note(DiagCode.VoiceLeaveFailed)
                VoiceNote.MuteFailed -> Diag.note(DiagCode.VoiceMuteFailed)
            }
        }
        scope.launch { session.changes.collect { check() } }
    }

    /**
     * Join, from the app in sight (the service may start only then): another channel while a call lives moves the call there. Null, or the code:
     * E_CALL_BUSY for the channel the call is in or while it ends, E_STOPPED without a client.
     */
    suspend fun join(channelId: String, micAllowed: Boolean): String? {
        if (!controller.isLive) held = client() ?: return "E_STOPPED"
        return controller.join(channelId, micAllowed)
    }

    /** The room's Resume: a hold Telecom left after a phone call is lifted where it can be (never by the app coming into sight). */
    override fun resume(refused: () -> Unit) { scope.launch { if (!controller.resume()) refused() } }

    /** Join on the holder's own scope: nothing of an activity's lifecycle cancels the call's start. */
    fun launchJoin(channelId: String, micAllowed: Boolean, answer: (String?) -> Unit) { scope.launch { answer(join(channelId, micAllowed)) } }

    /** Reads the call as the engine has it now, and tells the controller: its end ends the system's call. */
    fun check() {
        val joined = controller.joined ?: return
        val voice = held ?: return
        scope.launch {
            val view = withContext(Dispatchers.IO) { try { voice.callView() } catch (stopped: EngineException) { null } }
            if (view?.ended == true) ended { try { voice.voiceRoom() } catch (stopped: EngineException) { null } }
            controller.roomChanged(joined, view)
        }
    }
}

/** The longest a call holds the screen off at the ear without a change of route: its end releases it long before. */
private const val AT_THE_EAR_MS = 12 * 60 * 60 * 1000L

/**
 * BLUETOOTH_CONNECT asked from the activity in sight, at the first pick of a headset (Android 12 and later). Made with the activity, before it
 * starts; while it is gone nothing is asked.
 */
class BluetoothAsk(activity: ComponentActivity, private val holder: VoiceHolder) {
    private var answer: kotlinx.coroutines.CompletableDeferred<Boolean?>? = null
    private val ask = activity.registerForActivityResult(ActivityResultContracts.RequestPermission()) { allowed -> answer?.complete(allowed); answer = null }
    private val asker: suspend () -> Boolean? = {
        val waiting = kotlinx.coroutines.CompletableDeferred<Boolean?>().also { answer?.complete(null); answer = it }
        ask.launch(Manifest.permission.BLUETOOTH_CONNECT)
        waiting.await()
    }

    init {
        // Only an activity in sight asks. A destroyed one gives no answer (a turn of the phone during the question is not a no).
        activity.lifecycle.addObserver(androidx.lifecycle.LifecycleEventObserver { _, event ->
            when (event) {
                androidx.lifecycle.Lifecycle.Event.ON_START -> holder.bluetoothAsker = asker
                androidx.lifecycle.Lifecycle.Event.ON_STOP -> if (holder.bluetoothAsker === asker) holder.bluetoothAsker = null
                androidx.lifecycle.Lifecycle.Event.ON_DESTROY -> {
                    answer?.complete(null)
                    answer = null
                }
                else -> Unit
            }
        })
    }
}

/**
 * Join from the app in sight: the microphone and the notification are asked at the first Join, each once ([JoinAsk]). A refused microphone joins
 * listen-only; a refused notification changes nothing (the service runs all the same). Made with the activity, before it starts. A turn of the
 * phone during the question keeps the waiting Join ([WaitingJoin]): the activity made anew gets the answer and joins.
 */
class VoiceJoin(private val activity: ComponentActivity, private val holder: VoiceHolder) {
    private val asking = JoinAsk(holder.waitingJoin, WANTED, ::has, holder.refusals, { ask.launch(it.toTypedArray()) }, ::go)
    private val ask: ActivityResultLauncher<Array<String>> =
        activity.registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { result -> asking.answered(result) }

    /** [answer]: null, or the code of a refusal (E_CALL_BUSY, E_STOPPED). */
    fun join(channelId: String, answer: (String?) -> Unit = {}) = asking.join(channelId, answer)

    /** The join on the holder's scope, as the call outlives the activity (a turn of the phone during it); its answer goes to the pages' models. */
    private fun go(channelId: String, answer: (String?) -> Unit) {
        holder.launchJoin(channelId, has(Manifest.permission.RECORD_AUDIO), answer)
    }

    private fun has(permission: String) = ContextCompat.checkSelfPermission(activity, permission) == PackageManager.PERMISSION_GRANTED

    private companion object {
        val WANTED = listOfNotNull(Manifest.permission.RECORD_AUDIO, if (Build.VERSION.SDK_INT >= 33) Manifest.permission.POST_NOTIFICATIONS else null)
    }
}
