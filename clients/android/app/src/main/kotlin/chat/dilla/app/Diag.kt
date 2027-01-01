package chat.dilla.app

import android.util.Log

/**
 * What the app may say in a log: a code, never a name, an id, a route, who speaks or is muted, or an error's text (phone voice plan,
 * section 6). check-phone-sources.mjs holds every other file to no log at all, and this one to a code alone.
 */
enum class DiagCode {
    VoiceJoinFailed,
    VoiceLeaveFailed,
    AudioFocusLost,
    AudioRouteChanged,
}

/** The app's one log, on only in a debuggable build (MainActivity's FLAG_DEBUGGABLE), never in a release. Used nowhere yet. */
object Diag {
    @Volatile
    private var on = false

    /** Turns the log on for a debuggable build. */
    fun start(debuggable: Boolean) {
        on = debuggable
    }

    /** Notes `code`. */
    fun note(code: DiagCode) {
        if (on) Log.d("dilla", code.name)
    }
}
