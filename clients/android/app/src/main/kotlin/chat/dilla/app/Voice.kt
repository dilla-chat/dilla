package chat.dilla.app

/**
 * The engine's voice calls (clients/phone-engine/SURFACE.md, "Voice, v1"): what the system's call (Telecom, its foreground service and notification)
 * and the voice pages ask of it. They block: they are made off the main thread. The system's call reads the part of the room it needs ([CallView]).
 */
interface VoiceCalls {
    /** Answers once the call's media is in, or fails. [micAllowed] false joins listen-only. A call elsewhere is left first. */
    fun voiceJoin(channelId: String, micAllowed: Boolean)
    /** Acts at once, beside a join under way (that join then answers E_CANCELLED): the microphone off, the leave issued. */
    fun voiceLeave()
    fun voiceMute(on: Boolean)
    fun voiceDeafen(on: Boolean)
    /** The platform's hold: while true the call's microphone and speaker are closed at the media, the person's own switches left as they are. */
    fun voiceInterrupted(on: Boolean)
    /** The microphone and the speaker reopen on the current default. */
    fun voiceRouteChanged()
    /** `voiceRoom()` as the system's call reads it: null with no call. Cheap. */
    fun callView(): CallView?
    /** The channel before joining it; sends nothing. */
    fun voicePreview(channelId: String): VoicePreviewView
    /** The room while a call joins, runs or has just ended; null with no call. Cheap. */
    fun voiceRoom(): RoomView?
    /** For this person alone: 0 to 200 %. */
    fun voicePersonVolume(personId: String, percent: Int)
    fun voiceMuteForMe(personId: String, on: Boolean)
}

// The engine's voice records, by SURFACE.md's names. Each prints kinds and counts only.

/** Somebody in a voice channel. [speaking]: this device's own only while its microphone sends. [muted] and [deafened]: the person's own; a deafened person is muted too. */
data class VoicePersonView(
    val person: PersonView, val isYou: Boolean = false, val speaking: Boolean = false, val muted: Boolean = false, val deafened: Boolean = false,
    val mutedByModerator: Boolean = false, val idle: Boolean = false,
) {
    override fun toString() = "VoicePersonView($isYou, $speaking, $muted, $deafened, $mutedByModerator, $idle)"
}

/** A voice channel with people in it, for Home. [people] is empty while only the [count] is known. */
data class VoiceRowView(val channelId: String, val serverId: String, val name: String, val people: List<VoicePersonView>, val count: Int, val isAfk: Boolean = false) {
    override fun toString() = "VoiceRowView(${people.size}, $count, $isAfk)"
}

sealed interface VoiceStop {
    data class PersonChanged(val name: String) : VoiceStop { override fun toString() = "PersonChanged(${name.length})" }
    data object UnknownDevice : VoiceStop
    data object OtherIdentity : VoiceStop
    data object NothingToCompare : VoiceStop
    data object LeafFailed : VoiceStop
}

sealed interface VoiceDoor {
    data class Open(val leaves: String? = null, val failed: Boolean = false) : VoiceDoor { override fun toString() = "Open(${leaves?.length}, $failed)" }
    data object Joining : VoiceDoor
    data class Full(val here: Int, val max: Int) : VoiceDoor
    data class HeldBack(val stop: VoiceStop) : VoiceDoor
    data class NetworkBlocks(val instance: String) : VoiceDoor { override fun toString() = "NetworkBlocks(${instance.length})" }
    data object Gone : VoiceDoor
}

/** [people]: null until the voice list has come. */
data class VoicePreviewView(val channelId: String, val room: String, val server: String, val people: List<VoicePersonView>?, val door: VoiceDoor) {
    override fun toString() = "VoicePreviewView(${people?.size}, $door)"
}

data class DockView(val mic: MicView, val deafened: Boolean = false, val deafenedByModerator: Boolean = false)

sealed interface VoiceBanner {
    data class Weak(val ping: Int) : VoiceBanner
    data object Rejoining : VoiceBanner
    data class Moved(val back: String?) : VoiceBanner { override fun toString() = "Moved(${back?.length})" }
    data object MutedByModerator : VoiceBanner
    data object NoMicrophone : VoiceBanner
    data object MicrophoneBlocked : VoiceBanner
    data class PausedSafetyNumber(val name: String) : VoiceBanner { override fun toString() = "PausedSafetyNumber(${name.length})" }
    data object PausedUncheckedDevice : VoiceBanner
    data object OnHoldForPhoneCall : VoiceBanner
}

sealed interface VoiceEnd {
    data object Lost : VoiceEnd
    data object Over : VoiceEnd
    data object Closed : VoiceEnd
    data class TakenOver(val device: String) : VoiceEnd { override fun toString() = "TakenOver(${device.length})" }
    data object Disconnected : VoiceEnd
    data object Removed : VoiceEnd
}

/** The room while a call joins, runs, or has just ended ([end] set). */
data class RoomView(
    val channelId: String, val room: String, val server: String, val phase: CallPhase, val connected: Boolean, val people: List<VoicePersonView>, val ping: Int?,
    val dock: DockView, val banner: VoiceBanner?, val end: VoiceEnd?, val paused: Boolean,
) {
    override fun toString() = "RoomView($phase, $connected, ${people.size}, $ping, $dock, $banner, $end, $paused)"
}

enum class CallPhase { Joining, Live, Rejoining, Ended }
/** SURFACE.md's MicView. */
enum class MicView { On, Muted, Off, MutedByModerator }

/** What the system's call reads of the engine's RoomView: no name, no person. [ended]: RoomView.end is set, the call is over for this phone. */
data class CallView(val phase: CallPhase, val connected: Boolean, val mic: MicView, val ended: Boolean, val paused: Boolean)

/** What the app may note of a call: a code, nothing else (Diag). */
enum class VoiceNote { StartRefused, JoinFailed, LeaveFailed, MuteFailed }

/**
 * Whether the room's Resume may make our held call active, by the phone's audio mode. Measured on the emulator: a carrier call is
 * MODE_IN_CALL; once it is over, our held call leaves the mode MODE_IN_COMMUNICATION (owned by Telecom), sometimes MODE_NORMAL. Those two
 * alone let it through; every other mode is refused (a carrier call, ringing, screening, a redirect, one not known). Another VoIP call's
 * MODE_IN_COMMUNICATION cannot be told from ours without READ_PHONE_STATE: Telecom then holds that call for ours, as a call switch.
 */
fun lineIsFree(mode: Int): Boolean = mode == android.media.AudioManager.MODE_NORMAL || mode == android.media.AudioManager.MODE_IN_COMMUNICATION
