package chat.dilla.app

/**
 * The engine's voice calls (clients/phone-engine/SURFACE.md, "Voice, v1") that the platform's side makes: the system's call (Telecom), its
 * foreground service and notification answer with these. They block: [VoiceLine] makes them off the main thread. The room's screens (task A6)
 * read more of the room than [CallView]; this is the part the system's call needs.
 */
interface VoiceCalls {
    /** Answers once the call's media is in, or fails. [micAllowed] false joins listen-only. */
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
