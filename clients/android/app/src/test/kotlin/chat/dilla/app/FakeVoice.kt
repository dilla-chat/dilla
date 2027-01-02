package chat.dilla.app

import java.util.Collections
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * The engine's voice calls as the engine makes them, invented: a join blocks until [joinGate] opens (or a leave cancels it, E_CANCELLED), a
 * leave closes the microphone at once, beside a join under way. It keeps what it was asked, in order.
 */
class FakeVoice : VoiceCalls {
    val asked: MutableList<String> = Collections.synchronizedList(mutableListOf())
    @Volatile var joinGate = CountDownLatch(0)
    @Volatile var joinFails: String? = null
    @Volatile var muteFails: String? = null
    /** A join ends in the engine's panic, as the bindings throw it. */
    @Volatile var joinPanics = false
    /** Whether the microphone is open at the media: a join that went through with the microphone allowed, not muted, not held. */
    @Volatile var microphoneOpen = false
        private set
    @Volatile var inCall = false
        private set
    @Volatile private var cancelled = false
    @Volatile var view: CallView? = null
    /** The client stops as the join answers: the join went through, the room is gone by the time it is read. */
    @Volatile var roomGoneAfterJoin = false
    /** The engine's platform hold: it ends with its call, by the leave or the engine's own end (clients/phone-engine/SURFACE.md, voiceInterrupted). */
    @Volatile var engineHeld = false
        private set
    /** Whether the engine was told of a hold while the join was still under way. */
    @Volatile var heldDuringJoin = false
        private set
    /** Runs on the engine's thread once the join's outcome is decided, before it answers (a failed join's call is already over then). */
    @Volatile var beforeJoinAnswers: (() -> Unit)? = null
    /** A join is under way at the engine. */
    @Volatile var joining = false
        private set
    /** Where set, each join waits for a permit of its own. */
    @Volatile var gate: java.util.concurrent.Semaphore? = null
    /** How many joins have answered, or are answering. */
    @Volatile var answers = 0
        private set
    val leaves get() = asked.count { it == "leave" }
    val joins get() = asked.count { it.startsWith("join") }
    /** Opens once a leave has been asked (with the join still under way, in the leave-beside-a-join case). */
    val left = CountDownLatch(1)

    /** The channels joins were made for, in order. */
    val channels: MutableList<String> = Collections.synchronizedList(mutableListOf())
    /** Runs as a join reaches the engine, before it has taken it up: what lands here lands ahead of the join. */
    @Volatile var beforeJoin: (() -> Unit)? = null

    override fun voiceJoin(channelId: String, micAllowed: Boolean) {
        asked += "join $micAllowed"
        channels += channelId
        beforeJoin?.invoke()
        cancelled = false
        inCall = true
        selfMuted = false
        selfDeafened = false
        joining = true
        try { joinGate.await(10, TimeUnit.SECONDS); gate?.tryAcquire(10, TimeUnit.SECONDS) } finally { joining = false; answers += 1 }
        if (cancelled) throw EngineException("E_CANCELLED")
        if (joinPanics) throw IllegalStateException("panic")
        // A failed join's call is over in the engine, its hold with it.
        joinFails?.let { inCall = false; engineHeld = false; beforeJoinAnswers?.invoke(); throw EngineException(it) }
        beforeJoinAnswers?.invoke()
        // A call starts held while the engine keeps a hold: its microphone stays closed.
        microphoneOpen = micAllowed && !engineHeld
        view = if (roomGoneAfterJoin) null else CallView(CallPhase.Live, connected = true, mic = if (micAllowed) MicView.On else MicView.Off, ended = false, paused = engineHeld)
    }

    override fun voiceLeave() {
        asked += "leave"
        cancelled = true
        microphoneOpen = false
        inCall = false
        engineHeld = false
        view = null
        left.countDown()
        afterLeave?.invoke()
    }
    /** Runs on the engine's thread once a leave is done, before it answers. */
    @Volatile var afterLeave: (() -> Unit)? = null

    /** The person's own mute and deafen, as the engine keeps them: an unmute undeafens. */
    @Volatile var selfMuted = false
        private set
    @Volatile var selfDeafened = false
        private set
    /** Where set, the next mute or deafen takes this long to get there. */
    @Volatile var slow: java.util.concurrent.Semaphore? = null
    private fun roundTrip() { slow?.let { slow = null; it.tryAcquire(10, TimeUnit.SECONDS) } }

    override fun voiceMute(on: Boolean) {
        roundTrip()
        asked += "mute $on"
        muteFails?.let { throw EngineException(it) }
        selfMuted = on
        if (!on) selfDeafened = false
        if (inCall) view = view?.copy(mic = if (on) MicView.Muted else MicView.On)
        microphoneOpen = inCall && !on
    }

    override fun voiceDeafen(on: Boolean) {
        roundTrip()
        asked += "deafen $on"
        selfDeafened = on
        microphoneOpen = inCall && !on && !selfMuted
    }
    /** Runs as the engine is told of a hold or its end, before the telling answers. */
    @Volatile var beforeInterrupted: (() -> Unit)? = null
    override fun voiceInterrupted(on: Boolean) {
        beforeInterrupted?.let { beforeInterrupted = null; it() }
        asked += "interrupted $on"
        engineHeld = on
        if (on && joining) heldDuringJoin = true
        if (on) microphoneOpen = false
    }

    override fun voiceRouteChanged() { asked += "route" }
    override fun callView(): CallView? = view

    @Volatile var room: RoomView? = null
    var preview = VoicePreviewView("0123456789abcdef0123456789abcdef", "Lounge", "Midgard Crew", emptyList(), VoiceDoor.Open())
    override fun voiceRoom(): RoomView? = room
    override fun voicePreview(channelId: String): VoicePreviewView { asked += "preview"; return preview.copy(channelId = channelId) }
    override fun voicePersonVolume(personId: String, percent: Int) { asked += "volume $personId $percent" }
    override fun voiceMuteForMe(personId: String, on: Boolean) { asked += "forme $personId $on" }

    /** The engine ended the call itself (a remove, a lost room): the microphone is closed and the room says it ended. */
    fun endsByItself() {
        microphoneOpen = false
        inCall = false
        engineHeld = false
        view = view?.copy(phase = CallPhase.Ended, ended = true)
    }
}

/** The system's side: the service runs from start to ended, its notification with it. */
class FakeSystem : CallSystem {
    val told: MutableList<String> = Collections.synchronizedList(mutableListOf())
    var startFails = false
    @Volatile var serviceRunning = false
        private set
    @Volatile var notificationShown = false
        private set
    @Volatile var call: UUID? = null
        private set
    val starts get() = told.count { it.startsWith("start") }
    /** Runs as the system is told that a call ended. */
    var beforeEnded: (() -> Unit)? = null
    val ends get() = told.count { it.startsWith("ended") }

    override suspend fun start(call: UUID, micAllowed: Boolean) {
        told += "start $micAllowed"
        this.call = call
        onStart(call)
        serviceRunning = true
        notificationShown = true
        startGate?.await()
        if (startFails) throw IllegalStateException("refused")
    }

    /** What Telecom does while it adds the call (on the main thread, as the controller's calls). */
    var onStart: (UUID) -> Unit = {}

    /** A start that waits until it is let through. */
    @Volatile var startGate: kotlinx.coroutines.CompletableDeferred<Unit>? = null

    override fun connected(call: UUID) { told += "connected" }

    override fun ended(call: UUID, failed: Boolean, report: Boolean) {
        told += "ended failed=$failed report=$report"
        beforeEnded?.invoke()
        serviceRunning = false
        notificationShown = false
    }

    override fun shown(call: UUID, mic: MicView) { told += "shown $mic" }

    var resumes = true
    override suspend fun resume(call: UUID): Boolean { told += "resume"; return resumes }
}

class FakeLife : CallLife {
    var started = 0
    var ended = 0
    override fun callStarted() { started += 1 }
    override fun callEnded() { ended += 1 }
}
