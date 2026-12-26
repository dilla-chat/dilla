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

/**
 * What is printed of a state, an action or a part of one: its kind and what [part] it has, and of every text only how long it is. That goes for what people
 * write and for the names of people, channels, servers, files and devices, for handles and addresses. An [id] is opaque and says which one a line is about.
 */
internal fun Any.printed(vararg part: Any?, id: String? = null): String =
    (listOfNotNull(id?.let { "id=$it" }) + part.map { if (it is String) "${it.length}" else "$it" }).joinToString(prefix = "${javaClass.simpleName}(", postfix = ")")
