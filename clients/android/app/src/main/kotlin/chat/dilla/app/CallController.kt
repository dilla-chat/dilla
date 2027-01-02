package chat.dilla.app

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import java.util.UUID
import java.util.concurrent.atomic.AtomicBoolean

/** The system's side of a call: the foreground service with its notification, and Telecom's call (VoiceCallService.kt). By the call's own id, nothing else. */
interface CallSystem {
    /** The service starts in the foreground, its notification posted, and the call is added to Telecom. Answers once the call is added; throws if it is refused. */
    suspend fun start(call: UUID, micAllowed: Boolean)
    /** The call's media is in, and nothing holds it. */
    fun connected(call: UUID)
    /** The call is over: Telecom is told ([report]: not when Telecom ended it itself), the service stops and its notification goes. */
    fun ended(call: UUID, failed: Boolean, report: Boolean)
    /** What the notification's mute offers, from the engine's microphone. */
    fun shown(call: UUID, mic: MicView)
    /** Asks Telecom to make the held call active again: whether it did (no other call holds the line). */
    suspend fun resume(call: UUID): Boolean
}

/** The rest of the app, told when a call starts and ends: the session keeps the client running in the background while a call lives. */
interface CallLife {
    fun callStarted()
    fun callEnded()
}

/**
 * The system's call on Android, by the iPhone's CallKitController's rules: Join starts the service and adds Telecom's call, then the engine
 * joins; Telecom's disconnect, the notification's Leave and the task swiped away leave, at once and beside a join under way; Telecom's inactive
 * and active are the engine's hold. One call at a time. Used from the main thread alone.
 *
 * Android's mute needs no put-back: the notification shows the engine's microphone as the engine reports it after each mute, so it never says
 * muted while the microphone is open (Core-Telecom gives an app no way to set Telecom's own mute, only to hear it).
 */
class CallController(private val system: CallSystem, private val line: VoiceLine, private val life: CallLife) {
    var note: (VoiceNote) -> Unit = {}

    /** Why the media is closed while the call goes on: each its own, so the end of one leaves the others. Telecom's hold for now; A5 may add the audio focus. */
    private enum class Pause { Hold }

    private class Call(val id: UUID, var micAllowed: Boolean, channelId: String) {
        /** The channel pressed last, read on the engine's threads by the joins queued there. */
        @Volatile var channelId = channelId
        /** The call is over or ending: no join of it reaches the engine from then on ([joinEngine]). */
        val over = AtomicBoolean(false)
        /** A change of route told to the engine and not yet made: more of them meanwhile are the same one (Bluetooth can flap). */
        val routeQueued = AtomicBoolean(false)
        var joining = false
        var joined = false
        /** The channel the engine's call is in, as its last join left it: read and written on the engine's threads. */
        @Volatile var engineRoom: String? = null
        /** A leave was asked for: nothing the join answers after it counts. */
        var ending = false
        val pauses = mutableSetOf<Pause>()
        /** The hold as the engine was told it for this call. A hold ends with its call in the engine, but one told between calls is kept for the next. */
        var engineHeld = false
        /** Whether a pause holds the call, for the engine's threads: a telling of the hold beside the join says this, read under [tellLock]. */
        val holdNow = AtomicBoolean(false)
        /** One telling of the hold at a time, each saying [holdNow] as it is then: the last one the engine hears is the latest. */
        val tellLock = Any()
    }
    private var call: Call? = null

    /** Whether a call lives: starting, joined, or held. */
    val isLive: Boolean get() = call != null

    /** The call once its join went through, and until it ends. */
    val joined: UUID? get() = call?.takeIf { it.joined && !it.ending }?.id

    /**
     * Join. The room pressed last wins: another channel while a call lives moves the call there, also while it is being added or joined (the system's
     * call stays the same one). Answers null, or E_CALL_BUSY for the channel the call is in, and while it ends.
     */
    suspend fun join(channelId: String, micAllowed: Boolean): String? {
        call?.let { return move(it, channelId, micAllowed) }
        val current = Call(UUID.randomUUID(), micAllowed, channelId)
        call = current
        life.callStarted()
        try {
            system.start(current.id, micAllowed)
        } catch (late: TimeoutCancellationException) {
            if (call === current) {
                note(VoiceNote.StartRefused)
                finish(current, failed = true, report = false)
            }
            return null
        } catch (cancelled: CancellationException) {
            // Whoever asked went away during the start: the call ends (no refusal of the system's), and the cancellation goes on.
            if (call === current) finish(current, failed = false, report = true)
            throw cancelled
        } catch (refused: Exception) {
            // A leave while the service was starting has ended the call already.
            if (call === current) {
                note(VoiceNote.StartRefused)
                finish(current, failed = true, report = false)
            }
            return null
        }
        if (call === current && !current.ending) joinNow(current)
        return null
    }

    /** The app's or the notification's mute. */
    fun setMuted(on: Boolean, answered: () -> Unit = {}) { mute(on, answered) }

    /** The app's deafen: a deafened person is muted too, and the notification shows it. */
    fun setDeafened(on: Boolean, answered: () -> Unit = {}) {
        val current = call?.takeUnless { it.ending } ?: return answered()
        line.send({ it.voiceDeafen(on) }) { done -> answered(); if (!done && call === current && !current.ending) note(VoiceNote.MuteFailed) }
        if (current.joined) shown(current)
    }

    /** The app's or the notification's Leave. */
    fun leave() { end(report = true) }

    /** The task was swiped away (the service's onTaskRemoved). */
    fun taskRemoved() { end(report = true) }

    /** What the engine said of [call] (read once it was joined): its end, or no room any more (the client stopped), ends the system's call. */
    fun roomChanged(call: UUID, view: CallView?) {
        val current = this.call ?: return
        // While a move is under way the engine's room is between two calls, and says nothing of ours.
        if (current.id != call || !current.joined || current.joining || current.ending) return
        // The engine ended the call itself: the system is told, and nothing is asked of the engine.
        if (view == null || view.ended) finish(current, failed = false, report = true) else system.shown(call, view.mic)
    }

    /**
     * The room's Resume (task A6 draws it beside "On hold during your phone call"): a hold Telecom left in place after a phone call is lifted,
     * where Telecom lets the call be active and no other call holds the line. Nothing else lifts Telecom's hold but Telecom's own onSetActive:
     * the app coming into sight does not (it would put a carrier call still under way on hold), as on the iPhone.
     */
    suspend fun resume(): Boolean {
        val current = call ?: return true
        if (Pause.Hold !in current.pauses || current.ending) return true
        val resumed = system.resume(current.id)
        if (resumed && call === current) pause(Pause.Hold, false)
        return resumed
    }

    /** An audio route changed (task A5): the media reopens on it, once joined and not held. */
    fun routeChanged() {
        val current = call ?: return
        if (!current.joined || current.ending || current.pauses.isNotEmpty() || !current.routeQueued.compareAndSet(false, true)) return
        line.send({ current.routeQueued.set(false); it.voiceRouteChanged() }) { current.routeQueued.set(false) }
    }

    // Telecom's callbacks, for the call they name.

    /** Telecom ended the call (a car, a watch, the system): the engine leaves, and Telecom is not told again. */
    fun telecomDisconnected(call: UUID) { if (this.call?.id == call) end(report = false) }

    /** Telecom's onSetInactive (true) and onSetActive (false): the engine's hold. */
    fun telecomInactive(call: UUID, on: Boolean) { if (this.call?.id == call) pause(Pause.Hold, on) }

    /** Telecom's mute (a car, a headset). */
    fun telecomMuted(call: UUID, on: Boolean) { if (this.call?.id == call) mute(on) }

    // Within.

    private fun move(current: Call, channelId: String, micAllowed: Boolean): String? {
        if (current.ending || current.channelId == channelId) return BUSY
        current.channelId = channelId
        current.micAllowed = micAllowed
        // While the call is still being added to Telecom, its join goes to the channel pressed last by itself.
        if (!current.joining && !current.joined) return null
        current.joining = true
        current.engineHeld = current.pauses.isNotEmpty()
        line.send({
            // A hold ends with the engine's call it was told in: a held call leaves first, so that the hold told now is the next one's.
            if (current.wants(channelId) && current.engineRoom != channelId && current.holdNow.get()) {
                // E_LEAVE_UNACKNOWLEDGED: the media ended all the same, and the move goes on.
                runCatching { it.voiceLeave() }
                current.engineRoom = null
                synchronized(current.tellLock) { it.voiceInterrupted(current.holdNow.get()) }
            }
            joinEngine(it, current, channelId, micAllowed)
        }) { done -> afterJoin(current, done, channelId) }
        return null
    }

    /** Whether a join of [channelId] queued earlier is still asked for: the call lives, and no other channel was pressed since. */
    private fun Call.wants(channelId: String) = !over.get() && this.channelId == channelId

    /**
     * On the engine's thread: a join reaches the engine only while it is still asked for, checked right before it. Each join gets a fresh ticket
     * from the instance, so one made after a leave would open the microphone with no call of the system's. Should a leave pass it on its way in, the
     * call it made is left again.
     */
    private fun joinEngine(voice: VoiceCalls, current: Call, channelId: String, micAllowed: Boolean) {
        // Pressed away and back while a join was under way: the engine is in this room already, and a second join of it would be refused.
        if (!current.wants(channelId) || current.engineRoom == channelId) return
        current.engineRoom = null
        try {
            voice.voiceJoin(channelId, micAllowed)
            current.engineRoom = channelId
        } catch (refused: Exception) {
            // Any way it fails, the engine's panic too (a RuntimeException). A refusal can leave an earlier room's call running, its microphone allowed, and the system's call is about to end:
            // it is left here, before anything else is asked. A call already left needs no second leave.
            if (!current.over.get()) runCatching { voice.voiceLeave() }
            throw refused
        }
        if (current.over.get()) voice.voiceLeave()
    }

    private fun joinNow(current: Call) {
        current.joining = true
        val channelId = current.channelId
        // The hold as it stands is told before every join, un-held included (a false with no call opens nothing): a hold Telecom gave
        // while the call was being added holds the call the engine starts, and one that landed just after the last call's end (its
        // engine end before roomChanged ran, or a failed join still answering) is not taken for this call's.
        current.engineHeld = current.pauses.isNotEmpty()
        val micAllowed = current.micAllowed
        line.send({
            if (!current.wants(channelId)) return@send
            synchronized(current.tellLock) { it.voiceInterrupted(current.holdNow.get()) }
            joinEngine(it, current, channelId, micAllowed)
        }) { done -> afterJoin(current, done, channelId) }
    }

    private fun afterJoin(current: Call, done: Boolean, channelId: String) {
        // A leave asked for while the join was under way ends the call: nothing the join answers counts.
        if (call !== current || current.ending) return
        // A join that fails ends the call, and with it whatever was pressed meanwhile: finish() is what keeps that from the engine.
        if (!done) {
            note(VoiceNote.JoinFailed)
            finish(current, failed = true, report = true)
            return
        }
        // A channel pressed after this one decides.
        if (channelId != current.channelId) return
        current.joining = false
        val first = !current.joined
        current.joined = true
        // Told only where nothing holds it: a call held during its join (a carrier call answered meanwhile) waits for Telecom's
        // onSetActive or the room's Resume.
        if (first && current.pauses.isEmpty()) system.connected(current.id)
        tellHold(current, current.pauses.isNotEmpty())
        shown(current)
    }

    /** A mute, then the notification shows what the engine took: where it refused, the microphone as it still is. */
    private fun mute(on: Boolean, answered: () -> Unit = {}) {
        val current = call?.takeUnless { it.ending } ?: return answered()
        line.send({ it.voiceMute(on) }) { done -> answered(); if (!done && call === current && !current.ending) note(VoiceNote.MuteFailed) }
        if (current.joined) shown(current)
    }

    /** Reads the engine's microphone after what was asked before, and shows it. */
    private fun shown(current: Call) {
        var view: CallView? = null
        line.send({ view = it.callView() }) {
            if (call !== current || !current.joined || current.ending) return@send
            // No room any more (the client stopped as the join answered): the call is over, as roomChanged has it.
            val read = view ?: return@send finish(current, failed = false, report = true)
            system.shown(current.id, read.mic)
        }
    }

    /** One reason of a pause on or off; the engine hears when the media closes (the first) or opens (the last), once joined. */
    private fun pause(reason: Pause, on: Boolean) = pause(setOf(reason), on)

    private fun pause(reasons: Set<Pause>, on: Boolean) {
        val current = call ?: return
        val was = current.pauses.isNotEmpty()
        if (on) current.pauses += reasons else current.pauses -= reasons
        val now = current.pauses.isNotEmpty()
        current.holdNow.set(now)
        if (current.ending || now == was) return
        // A join under way comes first, a move's too (the call is joined already then): what is queued waits for it, and the room it
        // opens must not be open while a carrier call has the line.
        if (current.joining) {
            // Beside the join under way: the engine holds the call it is starting, so its microphone never opens meanwhile. It says the
            // hold as it is when it runs, as the telling before the join does, so whichever the engine hears last is the latest.
            current.engineHeld = now
            line.sendNow({ synchronized(current.tellLock) { it.voiceInterrupted(current.holdNow.get()) } })
        } else if (current.joined) {
            tellHold(current, now)
            if (!now) line.send({ it.voiceRouteChanged() })
        }
    }

    private fun tellHold(current: Call, on: Boolean) {
        if (on == current.engineHeld) return
        current.engineHeld = on
        line.send({ it.voiceInterrupted(on) })
    }

    /** The engine leaves at once, beside a join still under way (the engine ends that join), and the call is over. */
    private fun end(report: Boolean) {
        val current = call ?: return
        if (current.ending) return
        current.ending = true
        current.over.set(true)
        line.sendNow({ it.voiceLeave() }) { done ->
            if (call !== current) return@sendNow
            if (!done) note(VoiceNote.LeaveFailed)
            finish(current, failed = false, report = report)
        }
    }

    private fun finish(ended: Call, failed: Boolean, report: Boolean) {
        if (call !== ended) return
        call = null
        ended.over.set(true)
        system.ended(ended.id, failed, report)
        life.callEnded()
    }

    private companion object {
        const val BUSY = "E_CALL_BUSY"
    }
}
