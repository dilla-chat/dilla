package chat.dilla.notices

import chat.dilla.model.printed

/**
 * Before the system asks for something, what it is for and what works without it ([need]). [refusedForGood]: the system will not ask again, so the main
 * button leads to its settings and the text says what still works.
 */
data class ExplainerState(val need: Need, val refusedForGood: Boolean = false)

/**
 * What an explainer is about, as far as this app asks for it today. Notifications, the home network on Android, calls over the lock screen and a phone
 * without a push service come with what needs them (see the contract).
 */
sealed interface Need {
    /** The first time a voice channel is joined: [room]. */
    data class Microphone(val room: String) : Need { override fun toString() = printed(room) }
    data object Camera : Need
    /** Only saving to the photos asks; picking from them never does. */
    data object SavePictures : Need
    /** Android, the first time a Bluetooth headset is chosen as the sound output. */
    data object Headset : Need
}

sealed interface ExplainerAction {
    /** The system's own question comes next. */
    data object Continue : ExplainerAction
    /** Without it: "Not now", or "Join and listen only". */
    data object Without : ExplainerAction
    data object OpenSettings : ExplainerAction
}

/** A whole screen that stands in the place of an instance, or of the app, until it is solved. [ask]: the question before something is cleared. */
/** [hostContact]: the host has given a way to reach them; without one there is no button to it. */
data class WholeScreenState(val screen: WholeScreen, val ask: Boolean = false, val hostContact: Boolean = true)

sealed interface WholeScreen {
    /** What is seen while the app starts: the same mark in the same place as the phone's own launch screen, on the ground. */
    data object Starting : WholeScreen
    /** [nothingWritten]: the start failed before anything was written, so nothing was lost; only then is that said. */
    data class CouldNotStart(val code: String, val nothingWritten: Boolean) : WholeScreen { override fun toString() = printed(code, nothingWritten) }
    /** This device can no longer open what it saved, as after moving to a new phone from a backup. */
    data class DataUnreadable(val instance: String) : WholeScreen { override fun toString() = printed(instance) }
    /** [updateReady]: the store has a newer version for this app. */
    data class AppTooOld(val instance: String, val updateReady: Boolean) : WholeScreen { override fun toString() = printed(instance, updateReady) }
    data class InstanceTooOld(val instance: String) : WholeScreen { override fun toString() = printed(instance) }
    data class SignedOut(val instance: String) : WholeScreen { override fun toString() = printed(instance) }
    data object AppOlderThanData : WholeScreen
}

sealed interface WholeScreenAction {
    data object Update : WholeScreenAction
    data object TryAgain : WholeScreenAction
    data object ContactHost : WholeScreenAction
    data object OpenAnother : WholeScreenAction
    data object Copy : WholeScreenAction
    data object Reload : WholeScreenAction
    /** Forget this device, or reset it: asks first. */
    data object Clear : WholeScreenAction
    data object ClearForGood : WholeScreenAction
    data object CloseQuestion : WholeScreenAction
}
