package chat.dilla.app

import chat.dilla.home.VoicePerson
import chat.dilla.model.CallBar
import chat.dilla.model.CallBarState
import chat.dilla.model.CallPlace
import chat.dilla.model.DockState
import chat.dilla.model.Host
import chat.dilla.model.Mic
import chat.dilla.model.OutputKind
import chat.dilla.model.RemoteId
import chat.dilla.model.TrustStop
import chat.dilla.model.micPress
import chat.dilla.voice.Door
import chat.dilla.voice.RoomBanner
import chat.dilla.voice.RoomEnd
import chat.dilla.voice.RoomState
import chat.dilla.voice.RoomSheet
import chat.dilla.voice.VoicePreviewState

// The engine's voice records as the screens draw them. clients/phone-core/cases/voice.json holds what both phones make of them.

internal fun voicePersonOf(host: Host, view: VoicePersonView) = VoicePerson(
    personOf(host, view.person), isYou = view.isYou, speaking = view.speaking, microphoneOff = view.muted || view.mutedByModerator,
    soundOff = view.deafened, idle = view.idle, mutedByModerator = view.mutedByModerator,
)

internal fun previewOf(host: Host, view: VoicePreviewView) = VoicePreviewState(
    RemoteId(host, view.channelId), view.room, view.server, view.people?.map { voicePersonOf(host, it) },
    when (val door = view.door) {
        is VoiceDoor.Open -> Door.Open(door.leaves, door.failed)
        VoiceDoor.Joining -> Door.Joining
        is VoiceDoor.Full -> Door.Full(door.here, door.max)
        is VoiceDoor.HeldBack -> Door.HeldBack(trustStopOf(door.stop))
        is VoiceDoor.NetworkBlocks -> Door.NetworkBlocks(door.instance)
        VoiceDoor.Gone -> Door.Gone
    },
)

private fun trustStopOf(stop: VoiceStop): TrustStop = when (stop) {
    is VoiceStop.PersonChanged -> TrustStop.PersonChanged(stop.name)
    VoiceStop.UnknownDevice -> TrustStop.UnknownDevice
    VoiceStop.OtherIdentity -> TrustStop.OtherIdentity
    VoiceStop.NothingToCompare -> TrustStop.NothingToCompare
    VoiceStop.LeafFailed -> TrustStop.LeafFailed
}

private fun micOf(mic: MicView) = when (mic) {
    MicView.On -> Mic.On
    MicView.Muted -> Mic.Muted
    MicView.Off -> Mic.Off
    MicView.MutedByModerator -> Mic.MutedByModerator
}

/** The dock as the engine has it, with the phone's own: where the sound goes. */
internal fun dockOf(dock: DockView, output: OutputKind) = DockState(micOf(dock.mic), dock.deafened, output, dock.deafenedByModerator)

/** The room as the engine has it, with the phone's own: where the sound goes, and the sheet that lies over it (not over an end). */
internal fun roomOf(host: Host, view: RoomView, output: OutputKind, sheet: RoomSheet? = null): RoomState {
    val banner = when (val it = view.banner) {
        null -> null
        is VoiceBanner.Weak -> RoomBanner.Weak(it.ping)
        VoiceBanner.Rejoining -> RoomBanner.Rejoining
        is VoiceBanner.Moved -> RoomBanner.Moved(it.back)
        VoiceBanner.MutedByModerator -> RoomBanner.MutedByModerator
        VoiceBanner.NoMicrophone -> RoomBanner.NoMicrophone
        VoiceBanner.MicrophoneBlocked -> RoomBanner.MicrophoneBlocked
        is VoiceBanner.PausedSafetyNumber -> RoomBanner.PausedSafetyNumber(it.name)
        VoiceBanner.PausedUncheckedDevice -> RoomBanner.PausedUncheckedDevice
        VoiceBanner.OnHoldForPhoneCall -> RoomBanner.OnHoldForPhoneCall
    }
    val end = when (val it = view.end) {
        null -> null
        VoiceEnd.Lost -> RoomEnd.Lost
        VoiceEnd.Over -> RoomEnd.Over
        VoiceEnd.Closed -> RoomEnd.Closed
        is VoiceEnd.TakenOver -> RoomEnd.TakenOver(it.device)
        VoiceEnd.Disconnected -> RoomEnd.Disconnected
        VoiceEnd.Removed -> RoomEnd.Removed
    }
    return RoomState(
        RemoteId(host, view.channelId), view.room, view.server, view.people.map { voicePersonOf(host, it) }, view.ping, view.connected, dockOf(view.dock, output),
        sheet = sheet?.takeIf { end == null }, banner = banner, end = end, paused = view.paused,
    )
}

/** The call's bar on Home, the messages and a conversation: rejoining wins, then any microphone but On is muted; none once the call is over. */
/** [dock]: as it is drawn (CallDesk.drawn), which is ahead of the room's while a press is unanswered. */
internal fun callBarOf(view: RoomView, dock: DockState): CallBar? {
    if (view.end != null || view.phase == CallPhase.Ended) return null
    val state = if (view.phase == CallPhase.Rejoining) CallBarState.Rejoining else if (dock.mic == Mic.On) CallBarState.Connected else CallBarState.Muted
    return CallBar(CallPlace.Room(view.room, view.server), time = null, state, micLocked = dock.micPress == null)
}

/** Whether the system's call shows muted: any microphone but On, and a deafened person. */
internal fun systemMuted(dock: DockView): Boolean = dock.mic != MicView.On || dock.deafened

/** The microphone as the notification's mute offers it. */
internal fun systemMic(dock: DockView): MicView = if (dock.mic == MicView.On && systemMuted(dock)) MicView.Muted else dock.mic
