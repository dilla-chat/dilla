package chat.dilla.model


// The parts that a voice channel and a call share.

/** Off: the phone has no microphone, or Dilla may not use it. */
enum class Mic { On, Muted, Off, MutedByModerator }
/** Where the sound goes. A cable and Bluetooth are both a headset to the dock. */
/** [Other]: USB, a car, a cast and the like, which no word of ours names: the system's own name says it. */
enum class OutputKind { Speaker, Earpiece, Bluetooth, Wired, Other }
/** [name] is what a Bluetooth device or an [OutputKind.Other] route calls itself. The others have a word of ours. */
data class Output(val id: String, val kind: OutputKind, val name: String?, val inUse: Boolean) { override fun toString() = printed(kind, name, inUse, id = id) }
/** [deafenedByModerator]: only a moderator can undo it. */
data class DockState(val mic: Mic, val deafened: Boolean, val output: OutputKind, val deafenedByModerator: Boolean = false)

/**
 * What the microphone's button asks: mute (true) or unmute, or null where it is not the person's to open (no microphone, a moderator's mute or deafen).
 * Unmuting undeafens too, so a deafened person's asks to unmute (clients/phone-core/cases/voice.json, toggle).
 */
val DockState.micPress: Boolean? get() = if (deafenedByModerator || mic != Mic.On && mic != Mic.Muted) null else !(mic == Mic.Muted || deafened)

/** What the headset's button asks: deafen (true) or undeafen, or null under a moderator's deafen. */
val DockState.headsetPress: Boolean? get() = if (deafenedByModerator) null else !deafened

/**
 * A button of the voice pages that leads to a page the app does not have yet: it is drawn only where the state offers it, and each is offered once its
 * page is there. Until then what it stands by (a banner's words, the menu) is drawn without it.
 */
enum class VoiceLead { Compare, ContactHost, GoBack, Profile, Message, Block }

enum class DockAction { Mute, Unmute, WhyMicOff, Deafen, Undeafen, ChooseOutput, Leave }

/**
 * A frame of a share or a camera, from the engine. Not a [PictureRef]: nothing hands it to the ordinary picture source, so only `SharePicture`, which holds the cover,
 * draws it. It is never saved.
 */
data class ShareFrame(private val id: String) {
    internal val picture get() = PictureRef(id)
    override fun toString() = printed(id = id)
}

/** A shared screen or a camera on the stage. */
data class StageTileState(
    val id: String,
    val by: String,
    val picture: ShareFrame,
    val isCamera: Boolean,
    val quality: String,
    val lowered: Boolean,
    val watchers: Int,
    val phase: TilePhase,
    val hasSound: Boolean,
) {
    override fun toString() = printed(by, picture, isCamera, quality, lowered, watchers, phase, hasSound, id = id)
}
enum class TilePhase { Starting, Live, Paused }
sealed interface StageAction {
    data object ToggleControls : StageAction
    data object MakeSmall : StageAction
    data object FullScreen : StageAction
    data class Volume(val percent: Int) : StageAction
    data object Stop : StageAction
}
