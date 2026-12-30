package chat.dilla.call

import chat.dilla.model.DockState
import chat.dilla.model.Output
import chat.dilla.model.Person
import chat.dilla.model.RemoteId
import chat.dilla.model.printed

/**
 * Our own screen of a DM call, from the moment it opens: the ringing of a call that comes is the system's (M4). [id]: the conversation. [people]: the others,
 * one or a group. [title]: the person's name or the group's, as the conversation is called.
 */
data class CallState(
    val id: RemoteId,
    val people: List<Person>,
    val title: String,
    val phase: CallPhase,
    val dock: DockState,
    val sheet: CallSheet? = null,
    /** With the microphone off: the phone has none (true), rather than Dilla may not use it. Then the settings do not help. */
    val micMissing: Boolean = false,
) {
    override fun toString() = printed(people, title, phase, dock, sheet, micMissing, id = id)
}

/** Where the call is. The four ends after [Ringing] are said as the desktop says them; [Ended] after it was answered. */
sealed interface CallPhase {
    /** Calling: the others' devices ring, for up to 30 seconds, and the caller hears no ringing tone. */
    data object Ringing : CallPhase
    /** [time]: how long it has been going, as "00:42". [speaking]: the other one speaks now. */
    data class Live(val time: String, val speaking: Boolean) : CallPhase { override fun toString() = printed(time, speaking) }
    data class Ended(val time: String) : CallPhase { override fun toString() = printed(time) }
    data object NoAnswer : CallPhase
    data object Declined : CallPhase
    /** Rung too recently: one person rings another once in 15 seconds. */
    data object NotRung : CallPhase
    data object Offline : CallPhase
}

/** Whether a call is over, and the screen offers only the way back. */
val CallPhase.isOver get() = this !is CallPhase.Ringing && this !is CallPhase.Live

sealed interface CallSheet {
    data class Outputs(val outputs: List<Output>) : CallSheet
}

sealed interface CallAction {
    data object Mute : CallAction
    data object Unmute : CallAction
    /** The microphone is off for Dilla: the system's settings. */
    data object OpenSettings : CallAction
    data object ChooseOutput : CallAction
    data class PickOutput(val id: String) : CallAction
    data object CloseSheet : CallAction
    /** To the conversation; the call goes on. The arrow at the top does the same. */
    data object Message : CallAction
    data object End : CallAction
    data object CallAgain : CallAction
    /** After the call. */
    data object BackToConversation : CallAction
}
