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
import android.media.AudioManager
import android.net.Uri
import android.os.Build
import android.os.IBinder
import android.telecom.DisconnectCause
import androidx.core.app.NotificationCompat
import androidx.core.app.Person
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import androidx.core.telecom.CallAttributesCompat
import androidx.core.telecom.CallEndpointCompat
import androidx.core.telecom.CallControlResult
import androidx.core.telecom.CallControlScope
import androidx.core.telecom.CallsManager
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.distinctUntilChanged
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
    private val routes get() = (application as DillaApp).voice.routes
    private var call: UUID? = null
    /** One call's Telecom session: its addCall, and its control once Telecom has added it. [ending]: the call is over; once added it is ended there. */
    private class Session {
        var job: Job? = null
        var control: CallControlScope? = null
        var ending = false
        var report = true
        /** The routes Telecom offers now, as it gave them: a pick is asked of Telecom with its own. */
        var endpoints: List<CallEndpointCompat> = emptyList()
    }
    /** The session of the call that lives. */
    private var current: Session? = null
    /** Every session whose addCall has not returned yet, an ended one among them: each keeps the service until Telecom is done with it. */
    private val sessions = mutableListOf<Session>()
    private val control get() = current?.control
    private var mic: MicView? = null
    /** The id of the last command the service was started with: a stop names it, so a START still queued behind it keeps the service. */
    private var lastStartId = 0

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        system.service = this
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        lastStartId = startId
        when (intent?.action) {
            START -> begin()
            LEAVE -> controller.leave()
            MUTE -> controller.setMuted(intent.getBooleanExtra(ON, true))
        }
        // No call of this service's own (a Leave after the end, a start the system repeats): nothing runs.
        if (call == null && system.pending == null && sessions.isEmpty()) stopSelf(startId)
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
        val pending = system.pending
        if (pending == null) {
            // A start whose call ended before it arrived (a leave while the service was starting): the system still wants the
            // service in the foreground once, then it goes (onStartCommand stops it).
            if (call == null) {
                runCatching { ServiceCompat.startForeground(this, NOTIFICATION, notification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_PHONE_CALL) }
                ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
            }
            return
        }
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
        val session = Session()
        current = session
        sessions += session
        session.job = scope.launch {
            try {
                system.beforeAddCall()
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
                    session.control = this
                    // Ended while Telecom was adding it: it is ended there now, whoever ended it (a start given up after its ten seconds
                    // too), never left connecting in Telecom's list.
                    if (session.ending) {
                        scope.launch { close(session, always = true) }
                        return@addCall
                    }
                    pending.added.complete(Unit)
                    // Active at once: from then on Telecom holds ours for a carrier call answered later (onSetInactive), never the carrier
                    // call for ours at the join's answer. (A carrier call already under way is held by Telecom itself as ours is added: its
                    // rule for every outgoing call.) Where Telecom refuses, ours stays connecting and no onSetInactive would come: it is
                    // held as if Telecom had held it, the microphone closed, until Telecom's onSetActive or the room's Resume.
                    launch { if (setActive() is CallControlResult.Error) controller.telecomInactive(id, true) }
                    // The routes, for this call alone: each to the app (AudioRoutes), never to a log; the current one's changes reopen the media.
                    launch {
                        availableEndpoints.collect { offered ->
                            if (call != id) return@collect
                            session.endpoints = offered
                            routes.available(offered.map(::endpointOf))
                        }
                    }
                    launch { currentCallEndpoint.collect { route -> if (call == id) routes.current(endpointOf(route)) } }
                    // Telecom's mute (a car, a watch, a headset). The state it starts with counts where it is muted: a call never
                    // starts open while Telecom says muted; an unmuted start changes nothing the person chose.
                    launch {
                        var first = true
                        isMuted.distinctUntilChanged().collect { muted ->
                            if (!first || muted) controller.telecomMuted(id, muted)
                            first = false
                        }
                    }
                }
            } catch (ended: CancellationException) {
                // The call ended before Telecom added it: its start answers as refused, never as a cancellation of the one who waits.
                pending.added.completeExceptionally(IllegalStateException("ended"))
                throw ended
            } catch (failed: Exception) {
                pending.added.completeExceptionally(failed)
            } finally {
                sessions -= session
                if (current === session) current = null
                // The session ended (Telecom tore it down): the call ends with it, once.
                if (pending.added.isCompleted && call == id) scope.launch { controller.telecomDisconnected(id) }
                stopIfIdle()
            }
        }
    }

    /** The person's pick, asked of Telecom with its own endpoint: whether it moved the sound. */
    suspend fun requestRoute(route: Endpoint): Boolean {
        val session = current ?: return false
        val control = session.control ?: return false
        val endpoint = session.endpoints.firstOrNull { it.identifier.toString() == route.id } ?: return false
        return withTimeoutOrNull(TELECOM_MS) { control.requestEndpointChange(endpoint) } is CallControlResult.Success
    }

    /** Ends a session's call in Telecom (where it is to be told, or [always]: one Telecom added after the call ended), then its addCall. */
    private suspend fun close(session: Session, always: Boolean = false) {
        val control = session.control
        if ((always || session.report) && control != null) withTimeoutOrNull(TELECOM_MS) { control.disconnect(DisconnectCause(DisconnectCause.LOCAL)) }
        session.job?.cancel()
    }


    suspend fun resume(id: UUID): Boolean {
        val control = control?.takeIf { call == id } ?: return false
        // Another call holds the line (a carrier call under way or ringing): the voice call stays held, the other is not put on hold.
        if (!lineIsFree(getSystemService(AudioManager::class.java).mode)) return false
        return withTimeoutOrNull(TELECOM_MS) { control.setActive() } is CallControlResult.Success
    }

    /**
     * Stops the service where nothing owns it: no call begun, no start waiting. By the last command's id: a START the system still holds for
     * the service (a Join after it) keeps it, and arrives to start in the foreground once and go (begin).
     */
    private fun stopIfIdle() {
        if (call != null || system.pending != null || sessions.isNotEmpty()) return
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        stopSelf(lastStartId)
    }

    fun ended(id: UUID, report: Boolean) {
        // Not this service's call (one whose start never reached it): no service or notification outlives every call.
        if (call != id) return stopIfIdle()
        call = null
        mic = null
        val session = current ?: return stopIfIdle()
        current = null
        session.ending = true
        session.report = report
        // Added already: ended there now. Still being added: the session ends it once Telecom has (or addCall gives up within its 5 s).
        // The service goes once no session is left (the session's end stops it), unless a Join made meanwhile owns it.
        if (session.control != null) scope.launch { close(session) }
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

        /** What the action of that [title] on the call's notification sends, as it is posted now: the tests on the phone press it. */
        fun actionOf(context: Context, title: String): PendingIntent? = context.getSystemService(NotificationManager::class.java).activeNotifications
            .firstOrNull { it.id == NOTIFICATION }?.notification?.actions?.firstOrNull { it.title.toString() == title }?.actionIntent

        /** The notification's Leave, as the system sends it: the tests on the phone press it. */
        fun leaveIntent(context: Context): PendingIntent = PendingIntent.getService(context, 1, Intent(context, VoiceCallService::class.java).setAction(LEAVE), PendingIntent.FLAG_IMMUTABLE)

        internal fun startIntent(context: Context): Intent = Intent(context, VoiceCallService::class.java).setAction(START)

        /** Telecom's endpoint as the app's route: Telecom's id for it, its kind, and the system's name (shown in the app alone). */
        private fun endpointOf(endpoint: CallEndpointCompat) = Endpoint(
            endpoint.identifier.toString(),
            when (endpoint.type) {
                CallEndpointCompat.TYPE_EARPIECE -> EndpointKind.Earpiece
                CallEndpointCompat.TYPE_SPEAKER -> EndpointKind.Speaker
                CallEndpointCompat.TYPE_WIRED_HEADSET -> EndpointKind.Wired
                CallEndpointCompat.TYPE_BLUETOOTH -> EndpointKind.Bluetooth
                else -> EndpointKind.Other
            },
            endpoint.name.toString(),
        )
    }
}

/** A call the service is to begin, handed over from Join. */
internal class PendingCall(val call: UUID, val micAllowed: Boolean, val added: CompletableDeferred<Unit> = CompletableDeferred())

/** The system's call as the controller asks for it: the service above, started from the app in sight. Used from the main thread alone. */
class AndroidCallSystem(private val context: Context) : CallSystem, RoutePlatform {
    internal var service: VoiceCallService? = null
    internal var pending: PendingCall? = null
    /** What runs in the foreground service just before Telecom is asked to add the call: nothing; a test on the phone leaves or waits there. */
    internal var beforeAddCall: suspend () -> Unit = {}
    /** How the service is started: the system's call; a test on the phone gives one whose start never arrives. */
    internal var startService: (Context, Intent) -> Unit = { to, intent -> ContextCompat.startForegroundService(to, intent) }

    override suspend fun start(call: UUID, micAllowed: Boolean) {
        val pending = PendingCall(call, micAllowed)
        this.pending = pending
        try {
            startService(context, VoiceCallService.startIntent(context))
            withTimeout(START_MS) { pending.added.await() }
        } catch (refused: Exception) {
            if (this.pending === pending) this.pending = null
            throw refused
        }
    }

    /** Telecom's call was made active as soon as Telecom added it: the media coming in asks nothing more of Telecom. */
    override fun connected(call: UUID) = Unit

    override fun ended(call: UUID, failed: Boolean, report: Boolean) {
        // A start still waiting for the service answers at once: nothing waits its ten seconds for a call that is over.
        pending?.takeIf { it.call == call }?.let { waiting ->
            pending = null
            waiting.added.completeExceptionally(IllegalStateException("ended"))
        }
        service?.ended(call, report)
    }

    override fun shown(call: UUID, mic: MicView) { service?.shown(call, mic) }

    override suspend fun resume(call: UUID): Boolean = service?.resume(call) == true

    override suspend fun request(endpoint: Endpoint): Boolean = service?.requestRoute(endpoint) == true

    private companion object {
        /** Telecom's own limit for adding a call is 5 s; the service's start comes before it. */
        const val START_MS = 10_000L
    }
}
