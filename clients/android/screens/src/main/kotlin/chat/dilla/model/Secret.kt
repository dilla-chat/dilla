package chat.dilla.model

/**
 * A password, a code or a key. What prints a state or an action, such as a log line or the report of a crash, prints three dots
 * instead: every state and action holds its secrets as this and never as a plain text.
 */
@JvmInline
value class Secret(val text: String) {
    override fun toString() = "•••"
}
