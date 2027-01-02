package chat.dilla.app

import chat.dilla.model.CallBarAction
import chat.dilla.model.DockState
import chat.dilla.model.Mic
import chat.dilla.model.headsetPress
import chat.dilla.model.micPress
import kotlinx.coroutines.flow.StateFlow

/** What the voice pages ask of the call that lives (VoiceHolder), all but the join. */
interface CallControls {
    val isLive: Boolean
    /** Counts the calls that started and ended. */
    val changes: StateFlow<Long>
    /** Where the sound can go and goes. */
    val routeState: StateFlow<Routes>
    /** [answered]: on the main thread, once the engine has answered, taken or not. */
    fun setMuted(on: Boolean, answered: () -> Unit)
    fun setDeafened(on: Boolean, answered: () -> Unit)
    fun leave()
    /**
     * A hold Telecom left after a phone call is lifted where it can be.
     * [refused]: on the main thread, where the hold stays (another call has the line).
     */
    fun resume(refused: () -> Unit)
    fun pickOutput(outputId: String)
}

/** The call as the pages drive it. Join asks for the microphone first, so it is the activity's (VoiceJoin). */
interface PhoneCall : CallControls {
    /** [answer]: null once the join is under way, or the code of a refusal. */
    fun join(channelId: String, answer: (String?) -> Unit)
}

/** A person's volume and mute for this phone alone, as set in this call. */
data class Tuned(val volume: Int = 100, val mutedForMe: Boolean = false)

/**
 * What the voice pages share and no single page keeps, as long as the process (as the iPhone's Session keeps it): the dock as the person's presses
 * leave it, the call that was lost out of sight, the room that was left. Used from the main thread alone.
 */
/** The room as it was read, with the number of the last press answered before the read ([CallDesk.read]). */
data class RoomSeen(val view: RoomView?, val asOf: Int)

class CallDesk {
    /**
     * The dock as the presses leave it, until a room would answer both buttons the same or one read after the engine answered them comes
     * (voice.json, press): a second press before then turns the first around.
     */
    private var pressed: DockState? = null
    private var presses = 0
    /** The room the person left or closed: what the engine still says of it does not open it again. */
    private var left: String? = null
    /** A join was asked for and the engine has not taken it yet: the end it still says is the call before's. */
    private var joining = false
    /** A call lost and not closed: Home offers to join it again. */
    var lost: RoomView? = null
        private set
    /** The room as it was read last, for the pages to begin with. */
    var last: RoomView? = null
        private set
    /** The presses the engine has answered, by number: a room read now was read after them. Read on any thread. */
    @Volatile private var answered = 0
    private val tuned = mutableMapOf<String, Tuned>()

    /** `voiceRoom()` as [read] answers it. On the thread that reads: the presses answered are counted before it is asked, never after. */
    fun read(read: () -> RoomView?): RoomSeen {
        val asOf = answered
        return RoomSeen(read(), asOf)
    }

    /** Takes in what [read] answered, and answers what the pages show of it. */
    fun seen(seen: RoomSeen, dock: (DockView) -> DockState): RoomView? {
        val (view, asOf) = seen
        if (view == null) {
            pressed = null
            last = null
            return null
        }
        if (view.channelId == left) return null
        if (view.end == null) joining = false else if (joining) return null
        if (view.channelId != last?.channelId) {
            pressed = null
            tuned.clear()
        }
        pressed?.let { press ->
            val shown = dock(view.dock)
            // The buttons' asks, not the fields: a deafened person's microphone reads Muted in the room, whatever the press left it at.
            val same = press.micPress == shown.micPress && press.headsetPress == shown.headsetPress
            if (asOf >= presses || same || shown.micPress == null && shown.headsetPress == null) pressed = null
        }
        lost = view.takeIf { it.end == VoiceEnd.Lost }
        last = view
        return view
    }

    fun join(call: PhoneCall, channelId: String, answer: (String?) -> Unit = {}) {
        left = null
        lost = null
        joining = true
        call.join(channelId) { code ->
            if (code != null) joining = false
            answer(code)
        }
    }

    /**
     * The dock a page draws where the room has [shown]: as the presses leave it while one is unanswered, the room's once all are answered
     * (voice.json, press). A pressed deafen reads muted, as the room will have it; what the room says is not the person's to switch stays.
     */
    fun drawn(shown: DockState): DockState {
        val press = pressed.takeUnless { answered >= presses } ?: return shown
        return shown.copy(
            mic = if (shown.micPress == null) shown.mic else if (press.deafened) Mic.Muted else press.mic,
            deafened = if (shown.headsetPress == null) shown.deafened else press.deafened,
        )
    }

    /** The microphone's button, on the dock or a bar, from the dock as [shown]. */
    fun microphone(call: CallControls, shown: DockState) {
        if (shown.micPress == null) return
        val dock = pressed.takeUnless { answered >= presses } ?: shown
        val mute = dock.micPress ?: return
        pressed = dock.copy(mic = if (mute) Mic.Muted else Mic.On, deafened = mute && dock.deafened)
        call.setMuted(mute, answers())
    }

    /** The headset's button. */
    fun headset(call: CallControls, shown: DockState) {
        if (shown.headsetPress == null) return
        val dock = pressed.takeUnless { answered >= presses } ?: shown
        val deafen = dock.headsetPress ?: return
        pressed = dock.copy(deafened = deafen)
        call.setDeafened(deafen, answers())
    }

    private fun answers(): () -> Unit {
        val press = ++presses
        return { answered = maxOf(answered, press) }
    }

    /** Leave: the room goes at once, and the call with it. */
    fun leave(call: CallControls) {
        pressed = null
        left = last?.channelId
        last = null
        lost = null
        call.leave()
    }

    /** The end was read and closed. */
    fun close(channelId: String) {
        left = channelId
        last = null
        lost = null
    }

    fun tuned(personId: String): Tuned = tuned[personId] ?: Tuned()
    fun tune(personId: String, to: Tuned) { tuned[personId] = to }
}

/** The call's bar, pressed on a page that is not the room. */
internal fun CallDesk.onBar(action: CallBarAction, call: PhoneCall, nav: Navigator, dock: (DockView) -> DockState) {
    val view = last ?: return
    when (action) {
        CallBarAction.Open -> nav.go(Page.VoiceRoom(view.channelId))
        CallBarAction.Mute, CallBarAction.Unmute -> {
            // The button pressed says what the bar drew.
            val room = dock(view.dock)
            val muted = action == CallBarAction.Unmute
            microphone(call, if (room.micPress == null) room else room.copy(mic = if (muted) Mic.Muted else Mic.On, deafened = muted && room.deafened))
        }
        CallBarAction.Leave -> leave(call)
    }
}
