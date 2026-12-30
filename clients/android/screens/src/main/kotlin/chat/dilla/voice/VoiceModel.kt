package chat.dilla.voice

import chat.dilla.home.VoicePerson
import chat.dilla.model.DockAction
import chat.dilla.model.DockState
import chat.dilla.model.Output
import chat.dilla.model.RemoteId
import chat.dilla.model.TrustStop
import chat.dilla.model.printed

/** A voice channel before joining it: who is there ([people]: null until the voice list has come), and whether one can go in. Opening it sends nothing. */
data class VoicePreviewState(val id: RemoteId, val room: String, val server: String, val people: List<VoicePerson>?, val door: Door) {
    override fun toString() = printed(room, server, people, door, id = id)
}

/** Whether the person can join, and if not, why. */
sealed interface Door {
    /** [leaves]: the call that joining ends first, by its place. [failed]: the last try did not work. */
    data class Open(val leaves: String? = null, val failed: Boolean = false) : Door { override fun toString() = printed(leaves, failed) }
    data object Joining : Door
    /** [here] of [max] are in it. */
    data class Full(val here: Int, val max: Int) : Door
    /** A person's number changed ([TrustStop.PersonChanged]), or a device failed the check (any other): joining waits. */
    data class HeldBack(val stop: TrustStop) : Door
    /** Calls do not get through on this network to [instance]. */
    data class NetworkBlocks(val instance: String) : Door { override fun toString() = printed(instance) }
    /** The channel is gone, or the person can no longer see it. */
    data object Gone : Door
}

sealed interface PreviewAction {
    data object Back : PreviewAction
    data object Join : PreviewAction
    data object Compare : PreviewAction
    data object TryAgain : PreviewAction
    data object ContactHost : PreviewAction
}

/**
 * Inside a voice channel. [people] as the room draws them, the person among them; the person's own microphone and headset are drawn as the dock has them.
 * [connected]: the call is in. [ping]: in milliseconds, null until one is measured. [sheet]: what lies over it.
 * The first version has no chat, sounds, share or camera of its own (`RoomV1`).
 */
data class RoomState(
    val id: RemoteId,
    val room: String,
    val server: String,
    val people: List<VoicePerson>,
    val ping: Int?,
    val connected: Boolean,
    val dock: DockState,
    val sheet: RoomSheet? = null,
) {
    override fun toString() = printed(room, server, people, ping, connected, dock, sheet, id = id)
}

sealed interface RoomSheet {
    /** Where the sound can go. */
    data class Outputs(val outputs: List<Output>) : RoomSheet
    /**
     * Somebody else in the call: how loud they are for this person alone ([volume] in percent, 0 to 200) and whether they are muted for this person alone.
     * Both only for somebody in this call: a person in no call, also one who left it while the menu is open, is offered Profile, Message and Block only.
     */
    data class PersonMenu(val person: VoicePerson, val volume: Int, val mutedForMe: Boolean) : RoomSheet
}

sealed interface RoomAction {
    data object Back : RoomAction
    data class Dock(val action: DockAction) : RoomAction
    data class PickOutput(val id: String) : RoomAction
    data class OpenPerson(val id: RemoteId) : RoomAction
    data class Volume(val id: RemoteId, val percent: Int) : RoomAction
    data class MuteForMe(val id: RemoteId, val on: Boolean) : RoomAction
    data class Profile(val id: RemoteId) : RoomAction
    data class Message(val id: RemoteId) : RoomAction
    data class Block(val id: RemoteId) : RoomAction
    data object CloseSheet : RoomAction
}
