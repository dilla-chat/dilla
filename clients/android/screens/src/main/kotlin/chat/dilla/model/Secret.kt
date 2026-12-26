package chat.dilla.model

import androidx.compose.ui.semantics.text

/**
 * A password, a code, a key or an invite. What prints a state or an action, such as a log line or the report of a crash, prints three dots
 * instead: every state and action holds its secrets as this and never as a plain text.
 *
 * On the iPhone a struct also needs a `debugDescription` and a `customMirror` with the dots: Swift prints it inside of another by the
 * first, and `dump` goes by the second.
 */
@JvmInline
value class Secret(val text: String) {
    override fun toString() = "•••"
}
