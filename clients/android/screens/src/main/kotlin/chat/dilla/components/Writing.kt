package chat.dilla.components

import android.os.SystemClock
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.platform.LocalViewConfiguration
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import chat.dilla.model.FieldAction
import chat.dilla.model.FieldState
import chat.dilla.model.Suggestion
import chat.dilla.model.Written

/**
 * What a person is writing. The field has the words and the app follows: sending, picking a name and taking back what was refused happen here, in the same moment
 * as the tap, so no letter can be on its way to a text that is no longer there. See [FieldState.Open].
 */
internal class Writing(val typing: Typing, private var state: FieldState.Open, private val oneTap: Long, private var onAction: (FieldAction) -> Unit) {
    /** The highest number among the words given back that are in the field. */
    var returned = 0
        private set
    /** What the page showed as something was sent, and when. */
    private var sentOn: FieldState.Open? = null
    private var sentAt = 0L

    fun shows(state: FieldState.Open, onAction: (FieldAction) -> Unit) {
        this.onAction = onAction
        val isAnother = state.writing != this.state.writing
        this.state = state
        if (isAnother) typing.begin(state.text) else typing.given(state.text)
        takeReturned()
    }

    private fun written(): Written = typing.value.let { now ->
        Written(now.text, if (now.selection.collapsed) now.text.signs(now.selection.end) else null, state.writing, returned)
    }

    fun typed() = onAction(FieldAction.Edit(written()))

    fun send() {
        if (typing.value.text.isBlank() && state.files.isEmpty()) return
        // Files and a changed message stay until the app shows something else, and two quick taps are one.
        val now = SystemClock.uptimeMillis()
        if ((typing.value.text.isBlank() || state.editing != null) && sentOn === state && now - sentAt < oneTap) return
        sentOn = state
        sentAt = now
        onAction(FieldAction.Send(written()))
        // A changed message stays until it is saved.
        if (state.editing == null) typing.put(TextFieldValue())
    }

    /** The word that began with the sign goes, and nothing else: the list can be older than the words. Without such a word it stands where the cursor is. */
    fun pick(suggestion: Suggestion) {
        val (text, cursor) = typing.value.text to typing.value.selection.end
        // An emoji takes the place of its name, and does not begin with the sign.
        val sign = if (suggestion is Suggestion.OfEmoji) ':' else suggestion.typed.first()
        val start = (cursor - 1 downTo 0).firstOrNull { text[it] == sign && (it == 0 || text[it - 1].isWhitespace()) } ?: cursor
        val end = (start until cursor).firstOrNull { text[it].isWhitespace() } ?: cursor
        // The space behind it is there already.
        val typed = if (end < cursor && text[end] == ' ') suggestion.typed.trimEnd() else suggestion.typed
        typing.put(TextFieldValue(text.replaceRange(start, end, typed), TextRange(cursor + typed.length - (end - start))))
        onAction(FieldAction.Pick(suggestion, text.signs(start), written()))
    }

    /** They belong to a new message, and wait while an old one is changed. They also wait for the end of a word that the keyboard is at, as they would break it off. */
    private fun takeReturned() {
        val new = state.returned.filter { it.number > returned }.sortedBy { it.number }
        if (new.isEmpty() || state.editing != null || typing.value.composition != null) return
        returned = new.last().number
        val now = typing.value
        val before = new.joinToString(BETWEEN) { it.text } + if (now.text.isEmpty()) "" else BETWEEN
        typing.put(TextFieldValue(before + now.text, TextRange(before.length + now.selection.start, before.length + now.selection.end)))
        hasTaken = true
    }
    private var hasTaken = false
    /** So the app can let go of them: they are in the field. */
    fun tellsWhatItTook() {
        if (hasTaken) typed()
        hasTaken = false
    }
}
/** As the engine has it. */
private const val BETWEEN = "\n\n"
/** How many characters stand before the place [at], which the phone counts in units. */
private fun String.signs(at: Int) = codePointCount(0, at)

@Composable
internal fun rememberWriting(state: FieldState, onAction: (FieldAction) -> Unit): Writing? {
    if (state !is FieldState.Open) return null
    val typing = rememberSaveable(saver = Typing.saver(state.text, ownsText = true)) { Typing(state.text, TextRange(state.text.length), ownsText = true) }
    val oneTap = LocalViewConfiguration.current.doubleTapTimeoutMillis
    val writing = remember(typing) { Writing(typing, state, oneTap, onAction) }
    writing.shows(state, onAction)
    LaunchedEffect(writing.returned, state.writing) { writing.tellsWhatItTook() }
    return writing
}
