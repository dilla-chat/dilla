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

    private class Call(val id: UUID, val micAllowed: Boolean) {
        var joining = false
        var joined = false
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

    /** Join. Answers null, or E_CALL_BUSY while a call lives (nothing of it is started). */
    suspend fun join(channelId: String, micAllowed: Boolean): String? {
        if (call != null) return BUSY
        val current = Call(UUID.randomUUID(), micAllowed)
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
        if (call === current && !current.ending) joinNow(current, channelId)
        return null
    }

    /** The app's or the notification's mute. */
    fun setMuted(on: Boolean) { mute(on) }

    /** The app's or the notification's Leave. */
    fun leave() { end(report = true) }

    /** The task was swiped away (the service's onTaskRemoved). */
    fun taskRemoved() { end(report = true) }

    /** What the engine said of [call] (read once it was joined): its end, or no room any more (the client stopped), ends the system's call. */
    fun roomChanged(call: UUID, view: CallView?) {
        val current = this.call ?: return
        if (current.id != call || !current.joined || current.ending) return
        // The engine ended the call itself: the system is told, and nothing is asked of the engine.
        if (view == null || view.ended) finish(current, failed = false, report = true) else system.shown(call, view.mic)
    }

    /**
     * The room's Resume (task A6 draws it beside "On hold during your phone call"): a hold Telecom left in place after a phone call is lifted,
     * where Telecom lets the call be active and no other call holds the line. Nothing else lifts Telecom's hold but Telecom's own onSetActive:
     * the app coming into sight does not (it would put a carrier call still under way on hold), as on the iPhone.
     */
    suspend fun resume() {
        val current = call ?: return
        if (Pause.Hold !in current.pauses || current.ending) return
        if (system.resume(current.id) && call === current) pause(Pause.Hold, false)
    }

    /** An audio route changed (task A5): the media reopens on it, once joined and not held. */
    fun routeChanged() {
        val current = call ?: return
        if (!current.joined || current.ending || current.pauses.isNotEmpty()) return
        line.send({ it.voiceRouteChanged() })
    }

    // Telecom's callbacks, for the call they name.

    /** Telecom ended the call (a car, a watch, the system): the engine leaves, and Telecom is not told again. */
    fun telecomDisconnected(call: UUID) { if (this.call?.id == call) end(report = false) }

    /** Telecom's onSetInactive (true) and onSetActive (false): the engine's hold. */
    fun telecomInactive(call: UUID, on: Boolean) { if (this.call?.id == call) pause(Pause.Hold, on) }

    /** Telecom's mute (a car, a headset). */
    fun telecomMuted(call: UUID, on: Boolean) { if (this.call?.id == call) mute(on) }

    // Within.

    private fun joinNow(current: Call, channelId: String) {
        current.joining = true
        // The hold as it stands is told before every join, un-held included (a false with no call opens nothing): a hold Telecom gave
        // while the call was being added holds the call the engine starts, and one that landed just after the last call's end (its
        // engine end before roomChanged ran, or a failed join still answering) is not taken for this call's.
        current.engineHeld = current.pauses.isNotEmpty()
        line.send({
            synchronized(current.tellLock) { it.voiceInterrupted(current.holdNow.get()) }
            it.voiceJoin(channelId, current.micAllowed)
        }) { done ->
            // A leave asked for while the join was under way ends the call: nothing the join answers counts.
            if (call !== current || current.ending) return@send
            current.joining = false
            if (!done) {
                note(VoiceNote.JoinFailed)
                finish(current, failed = true, report = true)
                return@send
            }
            current.joined = true
            // Told only where nothing holds it: a call held during its join (a carrier call answered meanwhile) waits for Telecom's
            // onSetActive or the room's Resume.
            if (current.pauses.isEmpty()) system.connected(current.id)
            tellHold(current, current.pauses.isNotEmpty())
            shown(current)
        }
    }

    /** A mute, then the notification shows what the engine took: where it refused, the microphone as it still is. */
    private fun mute(on: Boolean) {
        val current = call ?: return
        if (current.ending) return
        line.send({ it.voiceMute(on) }) { done -> if (!done && call === current && !current.ending) note(VoiceNote.MuteFailed) }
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
        if (current.joined) {
            tellHold(current, now)
            if (!now) line.send({ it.voiceRouteChanged() })
        } else if (current.joining) {
            // Beside the join under way: the engine holds the call it is starting, so its microphone never opens meanwhile. It says the
            // hold as it is when it runs, as the telling before the join does, so whichever the engine hears last is the latest.
            current.engineHeld = now
            line.sendNow({ synchronized(current.tellLock) { it.voiceInterrupted(current.holdNow.get()) } })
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
        line.sendNow({ it.voiceLeave() }) { done ->
            if (call !== current) return@sendNow
            if (!done) note(VoiceNote.LeaveFailed)
            finish(current, failed = false, report = report)
        }
    }

    private fun finish(ended: Call, failed: Boolean, report: Boolean) {
        if (call !== ended) return
        call = null
        system.ended(ended.id, failed, report)
        life.callEnded()
    }

    private companion object {
        const val BUSY = "E_CALL_BUSY"
    }
}
