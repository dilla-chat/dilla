package chat.dilla.app

import android.util.Log

/**
 * What the app may say in a log: a code, never a name, an id, a route, who speaks or is muted, or an error's text (phone voice plan,
 * section 6). check-phone-sources.mjs holds every other file to no log at all, and this one to a code alone.
 */
enum class DiagCode {
    VoiceStartRefused,
    VoiceJoinFailed,
    VoiceLeaveFailed,
    VoiceMuteFailed,
    AudioFocusLost,
    AudioRouteChanged,
}

/** The app's one log, in a debug build alone: BuildConfig.DEBUG is fixed when the app is built, false in a release. */
object Diag {
    /** Notes `code`. */
    fun note(code: DiagCode) {
        if (BuildConfig.DEBUG) Log.d("dilla", code.name)
    }
}
