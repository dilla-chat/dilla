package chat.dilla.voice

import chat.dilla.home.VoicePerson
import chat.dilla.model.DockAction
import chat.dilla.model.DockState
import chat.dilla.model.Mic
import chat.dilla.model.VoiceLead
import chat.dilla.model.Output
import chat.dilla.model.RemoteId
import chat.dilla.model.StageAction
import chat.dilla.model.StageTileState
import chat.dilla.model.TrustStop
import chat.dilla.model.printed

/** A voice channel before joining it: who is there ([people]: null until the voice list has come), and whether one can go in. Opening it sends nothing. */
data class VoicePreviewState(val id: RemoteId, val room: String, val server: String, val people: List<VoicePerson>?, val door: Door, val offers: Set<VoiceLead> = emptySet()) {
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
    val banner: RoomBanner? = null,
    /** The call is over for this phone: the room gives way to why, and the dock goes. */
    val end: RoomEnd? = null,
    val stage: Stage = Stage.None,
    /**
     * Nothing is sent or played for this phone (a changed safety number, an unchecked device, a phone call). The room's own, not its banner's: another banner may
     * stand while it lasts, and the header and the wide view still say it.
     */
    val paused: Boolean = false,
    /** The buttons whose page is there: the others are not drawn. */
    val offers: Set<VoiceLead> = emptySet(),
    /** How often Resume was refused: each time is told. */
    val resumeRefused: Int = 0,
) {
    override fun toString() = printed(room, server, people, ping, connected, dock, sheet, banner, end, stage, paused, id = id)
}

/** The line under the room's name: what is known of the connection, and no more. */
sealed interface RoomLine {
    data object NotConnected : RoomLine
    data object Paused : RoomLine
    data object Connecting : RoomLine
    data class Weak(val ping: Int) : RoomLine
    data class Connected(val ping: Int?) : RoomLine
}

val RoomState.line: RoomLine get() {
    val banner = banner
    return when {
        end != null || !connected -> RoomLine.NotConnected
        paused -> RoomLine.Paused
        banner == RoomBanner.Rejoining -> RoomLine.Connecting
        banner is RoomBanner.Weak -> RoomLine.Weak(banner.ping)
        else -> RoomLine.Connected(ping)
    }
}

/** What the room says by itself: who came or went, and one's own microphone. */
sealed interface RoomNews {
    data class Joined(val name: String) : RoomNews { override fun toString() = printed(name) }
    data class Left(val name: String) : RoomNews { override fun toString() = printed(name) }
    data class Microphone(val on: Boolean) : RoomNews
}

/** Up to so many people the room tells who comes and goes; with more only on request. */
private const val FEW = 5

/** Whether the list can be compared with the next one: not while the call is not in, rejoining or paused. */
private val RoomState.canTell: Boolean get() = connected && !paused && banner != RoomBanner.Rejoining

/**
 * What is told between two rooms ([before] null: the first, which tells nothing). Who comes or goes, by name, only while five are here at most before
 * and after, never oneself, and nothing while the call cannot tell. One's own microphone only between On and Muted, also while paused, and never while
 * the banner says it is lost or refused. Never who speaks, nor anybody else's microphone.
 */
fun roomNews(before: RoomState?, after: RoomState): List<RoomNews> {
    if (before == null) return emptyList()
    return buildList {
        val old = before.people
        val new = after.people
        if (before.canTell && after.canTell && old.size <= FEW && new.size <= FEW) {
            val ids = old.map { it.person.id }.toSet()
            val newIds = new.map { it.person.id }.toSet()
            new.filter { !it.isYou && it.person.id !in ids }.forEach { add(RoomNews.Joined(it.person.name)) }
            old.filter { !it.isYou && it.person.id !in newIds }.forEach { add(RoomNews.Left(it.person.name)) }
        }
        val micSays = after.banner != RoomBanner.NoMicrophone && after.banner != RoomBanner.MicrophoneBlocked
        if (micSays && setOf(before.dock.mic, after.dock.mic) == setOf(Mic.On, Mic.Muted)) add(RoomNews.Microphone(after.dock.mic == Mic.On))
    }
}

/**
 * What the person watches. Nothing is watched until they tap Watch: a share that starts is offered by a banner. [tiles]: the shares and cameras that can be watched,
 * [onStage] the one on the stage. Their pictures come only from the engine's frames, through the app's picture source; nothing of them is kept, captured by the app
 * or put into a notification. [volume] of the stage's sound, 0 to 100. [controls]: the words and buttons on the picture, which a tap shows and hides. [zoom]: 1 or 2.
 */
sealed interface Stage {
    data object None : Stage
    data class Watching(val tiles: List<StageTileState>, val onStage: String, val volume: Int, val controls: Boolean = true, val zoom: Int = 1) : Stage {
        val shown: StageTileState? get() = tiles.firstOrNull { it.id == onStage }
        override fun toString() = printed(tiles, onStage, volume, controls, zoom)
    }
}

/** One at a time, under the header. Fourteen, as the boards have them. */
sealed interface RoomBanner {
    /** [quality] as "1080p60", finished short text. */
    data class SharingRuns(val by: String, val quality: String, val watchers: Int) : RoomBanner { override fun toString() = printed(by, quality, watchers) }
    data class ShareStarted(val by: String, val quality: String) : RoomBanner { override fun toString() = printed(by, quality) }
    data class ShareOnMobileData(val by: String) : RoomBanner { override fun toString() = printed(by) }
    data class ShareEnded(val by: String) : RoomBanner { override fun toString() = printed(by) }
    data class SharerLeft(val by: String) : RoomBanner { override fun toString() = printed(by) }
    /** [ping] in milliseconds: the header says it, in the colour of a warning. */
    data class Weak(val ping: Int) : RoomBanner
    data object Rejoining : RoomBanner
    /** To this room by a moderator. [back]: the room one came from, where one may go back. */
    data class Moved(val back: String?) : RoomBanner { override fun toString() = printed(back) }
    data object MutedByModerator : RoomBanner
    data object NoMicrophone : RoomBanner
    data object MicrophoneBlocked : RoomBanner
    /** [name]'s number changed: nothing is sent or played for this phone until it is compared, or they leave. */
    data class PausedSafetyNumber(val name: String) : RoomBanner { override fun toString() = printed(name) }
    data object PausedUncheckedDevice : RoomBanner
    data object OnHoldForPhoneCall : RoomBanner
}

/** Why the call is over for this phone. [Over]: for a reason the engine does not give: nothing is claimed, and nothing offered but Close. */
sealed interface RoomEnd {
    /** The connection dropped: the only end with Rejoin. */
    data object Lost : RoomEnd
    data object Over : RoomEnd
    data object Closed : RoomEnd
    /** [device]: where the call goes on, by the name the person gave it. */
    data class TakenOver(val device: String) : RoomEnd { override fun toString() = printed(device) }
    data object Disconnected : RoomEnd
    data object Removed : RoomEnd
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
    /** What a banner's button does. */
    data object Resume : RoomAction
    data object Watch : RoomAction
    data object GoBack : RoomAction
    data object OpenSettings : RoomAction
    data object Compare : RoomAction
    /** What the end offers. */
    data object Rejoin : RoomAction
    data object MoveBack : RoomAction
    data object Close : RoomAction
    /** On the stage. */
    data class OnStage(val action: StageAction) : RoomAction
    /** Another share or camera to the stage. */
    data class Pick(val id: String) : RoomAction
    data class Zoom(val level: Int) : RoomAction
    /** Back to the room upright, from the picture on its side. */
    data object Upright : RoomAction
}
