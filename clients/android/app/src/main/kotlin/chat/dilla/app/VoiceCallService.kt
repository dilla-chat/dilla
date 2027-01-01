package chat.dilla.app

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.net.Uri
import android.os.Build
import android.os.IBinder
import android.telecom.DisconnectCause
import androidx.core.app.NotificationCompat
import androidx.core.app.Person
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import androidx.core.telecom.CallAttributesCompat
import androidx.core.telecom.CallControlResult
import androidx.core.telecom.CallControlScope
import androidx.core.telecom.CallsManager
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.withTimeoutOrNull
import java.util.UUID
import chat.dilla.screens.R as ScreensR

/**
 * The one file of the Android app that speaks to Telecom and posts a notification (check-phone-sources.mjs holds every other to neither, and
 * this one to its reviewed text). A voice call's system side: a foreground service of type phoneCall|microphone, started by Join from the app in
 * sight and stopped when the call ends, with Core-Telecom's self-managed call and one CallStyle ongoing notification. Telecom, a car, a watch and
 * the notification are told one name, the design's "Dilla voice", and an address that is the same for every call: never a channel, a server or a
 * person, and no picture. The notification is private on the lock screen, its public version "Voice connected". Core-Telecom registers its
 * PhoneAccount without EXTRA_LOG_SELF_MANAGED_CALLS, so the system writes no call log entry for these calls.
 */
class VoiceCallService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val system get() = (application as DillaApp).voice.system
    private val controller get() = (application as DillaApp).voice.controller
    private var call: UUID? = null
    private var control: CallControlScope? = null
    private var session: Job? = null
    private var mic: MicView? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        system.service = this
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            START -> begin()
            LEAVE -> controller.leave()
            MUTE -> controller.setMuted(intent.getBooleanExtra(ON, true))
        }
        // No call of this service's own (a Leave after the end, a start the system repeats): nothing runs.
        if (call == null && system.pending == null) stopSelf(startId)
        return START_NOT_STICKY
    }

    /** The task was swiped away: the call is left. */
    override fun onTaskRemoved(rootIntent: Intent?) {
        controller.taskRemoved()
        super.onTaskRemoved(rootIntent)
    }

    override fun onDestroy() {
        // The service never outlives its call, nor the call its service: a service the system stops ends the call.
        call?.let { controller.telecomDisconnected(it) }
        if (system.service === this) system.service = null
        scope.cancel()
        super.onDestroy()
    }

    private fun begin() {
        val pending = system.pending ?: return
        system.pending = null
        val id = pending.call
        call = id
        mic = null
        val micAllowed = pending.micAllowed && ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
        val types = if (micAllowed) ServiceInfo.FOREGROUND_SERVICE_TYPE_PHONE_CALL or ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE else ServiceInfo.FOREGROUND_SERVICE_TYPE_PHONE_CALL
        try {
            ServiceCompat.startForeground(this, NOTIFICATION, notification(), types)
        } catch (refused: RuntimeException) {
            pending.added.completeExceptionally(refused)
            return
        }
        session = scope.launch {
            try {
                val calls = CallsManager(this@VoiceCallService)
                calls.registerAppWithTelecom(CallsManager.CAPABILITY_BASELINE)
                val attributes = CallAttributesCompat(getString(ScreensR.string.callsystem_dilla_voice), ADDRESS, CallAttributesCompat.DIRECTION_OUTGOING)
                calls.addCall(
                    attributes,
                    onAnswer = {},
                    onDisconnect = { controller.telecomDisconnected(id) },
                    onSetActive = { controller.telecomInactive(id, false) },
                    onSetInactive = { controller.telecomInactive(id, true) },
                ) {
                    control = this
                    pending.added.complete(Unit)
                    // Telecom's mute (a car, a watch, a headset): what changes after the start, not the state it starts with.
                    launch { isMuted.distinctUntilChanged().drop(1).collect { controller.telecomMuted(id, it) } }
                }
            } catch (failed: Exception) {
                pending.added.completeExceptionally(failed)
            } finally {
                control = null
                // The session ended (Telecom tore it down): the call ends with it, once.
                if (pending.added.isCompleted && call == id) scope.launch { controller.telecomDisconnected(id) }
            }
        }
    }

    fun connected(id: UUID) {
        if (call != id) return
        scope.launch { control?.setActive() }
    }

    suspend fun resume(id: UUID): Boolean {
        val control = control?.takeIf { call == id } ?: return false
        return withTimeoutOrNull(TELECOM_MS) { control.setActive() } is CallControlResult.Success
    }

    fun ended(id: UUID, report: Boolean) {
        if (call != id) return
        call = null
        mic = null
        val control = control
        val session = session
        scope.launch {
            if (report && control != null) withTimeoutOrNull(TELECOM_MS) { control.disconnect(DisconnectCause(DisconnectCause.LOCAL)) }
            session?.cancel()
            ServiceCompat.stopForeground(this@VoiceCallService, ServiceCompat.STOP_FOREGROUND_REMOVE)
            stopSelf()
        }
    }

    fun shown(id: UUID, mic: MicView) {
        if (call != id || this.mic == mic) return
        this.mic = mic
        getSystemService(NotificationManager::class.java).notify(NOTIFICATION, notification())
    }

    /** The one notification: the design's name for every call, no picture, private on the lock screen; Leave, and Mute where the person's own mute applies. */
    private fun notification(): android.app.Notification {
        val manager = getSystemService(NotificationManager::class.java)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            manager.createNotificationChannel(NotificationChannel(CHANNEL, getString(ScreensR.string.callsystem_dilla_voice), NotificationManager.IMPORTANCE_DEFAULT).apply { setSound(null, null); enableVibration(false); setShowBadge(false) })
        }
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP), PendingIntent.FLAG_IMMUTABLE)
        val leave = PendingIntent.getService(this, 1, Intent(this, VoiceCallService::class.java).setAction(LEAVE), PendingIntent.FLAG_IMMUTABLE)
        val name = Person.Builder().setName(getString(ScreensR.string.callsystem_dilla_voice)).build()
        val public = NotificationCompat.Builder(this, CHANNEL).setSmallIcon(ScreensR.drawable.ic_voice).setContentTitle(getString(ScreensR.string.voice_dock_connected)).build()
        val builder = NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(ScreensR.drawable.ic_voice)
            .setStyle(NotificationCompat.CallStyle.forOngoingCall(name, leave))
            .setCategory(NotificationCompat.CATEGORY_CALL)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setContentIntent(open)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setPublicVersion(public)
        when (mic) {
            MicView.On -> builder.addAction(0, getString(ScreensR.string.android_mute), muting(true))
            MicView.Muted -> builder.addAction(0, getString(ScreensR.string.c_unmute), muting(false))
            // Listen-only, or a moderator's mute: the person's own mute changes nothing there.
            MicView.Off, MicView.MutedByModerator, null -> Unit
        }
        return builder.build()
    }

    private fun muting(on: Boolean) = PendingIntent.getService(this, if (on) 2 else 3, Intent(this, VoiceCallService::class.java).setAction(MUTE).putExtra(ON, on), PendingIntent.FLAG_IMMUTABLE)

    companion object {
        private const val START = "chat.dilla.voice.START"
        private const val LEAVE = "chat.dilla.voice.LEAVE"
        private const val MUTE = "chat.dilla.voice.MUTE"
        private const val ON = "on"
        private const val CHANNEL = "voice"
        private const val NOTIFICATION = 1
        private const val TELECOM_MS = 3_000L
        /** The same for every call: Telecom is told nothing of which. */
        private val ADDRESS: Uri = Uri.fromParts("dilla", "voice", null)

        /** Whether the call's notification is up: the tests on the phone ask. */
        fun isShowing(context: Context): Boolean = context.getSystemService(NotificationManager::class.java).activeNotifications.any { it.id == NOTIFICATION }

        /** The notification's Leave, as the system sends it: the tests on the phone press it. */
        fun leaveIntent(context: Context): PendingIntent = PendingIntent.getService(context, 1, Intent(context, VoiceCallService::class.java).setAction(LEAVE), PendingIntent.FLAG_IMMUTABLE)

        internal fun startIntent(context: Context): Intent = Intent(context, VoiceCallService::class.java).setAction(START)
    }
}

/** A call the service is to begin, handed over from Join. */
internal class PendingCall(val call: UUID, val micAllowed: Boolean, val added: CompletableDeferred<Unit> = CompletableDeferred())

/** The system's call as the controller asks for it: the service above, started from the app in sight. Used from the main thread alone. */
class AndroidCallSystem(private val context: Context) : CallSystem {
    internal var service: VoiceCallService? = null
    internal var pending: PendingCall? = null

    override suspend fun start(call: UUID, micAllowed: Boolean) {
        val pending = PendingCall(call, micAllowed)
        this.pending = pending
        try {
            ContextCompat.startForegroundService(context, VoiceCallService.startIntent(context))
            withTimeout(START_MS) { pending.added.await() }
        } catch (refused: Exception) {
            if (this.pending === pending) this.pending = null
            throw refused
        }
    }

    override fun connected(call: UUID) { service?.connected(call) }

    override fun ended(call: UUID, failed: Boolean, report: Boolean) {
        if (pending?.call == call) pending = null
        service?.ended(call, report)
    }

    override fun shown(call: UUID, mic: MicView) { service?.shown(call, mic) }

    override suspend fun resume(call: UUID): Boolean = service?.resume(call) == true

    private companion object {
        /** Telecom's own limit for adding a call is 5 s; the service's start comes before it. */
        const val START_MS = 10_000L
    }
}
