package chat.dilla.model


// The parts that a voice channel and a call share.

/** Off: the phone has no microphone, or Dilla may not use it. */
enum class Mic { On, Muted, Off, MutedByModerator }
/** Where the sound goes. A cable and Bluetooth are both a headset to the dock. */
enum class OutputKind { Speaker, Earpiece, Bluetooth, Wired }
/** [name] is what a Bluetooth device calls itself. The others have a word of ours. */
data class Output(val id: String, val kind: OutputKind, val name: String?, val inUse: Boolean) { override fun toString() = printed(kind, name, inUse, id = id) }
data class DockState(val mic: Mic, val deafened: Boolean, val output: OutputKind)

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
