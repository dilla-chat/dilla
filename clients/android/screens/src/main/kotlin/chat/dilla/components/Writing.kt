package chat.dilla.components

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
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
internal class Writing(val typing: Typing, private var state: FieldState.Open, private var onAction: (FieldAction) -> Unit) {
    /** The highest number among the words given back that are in the field. */
    private var returned = 0
    /** What the page showed as something was sent. Until it shows something else, a second tap finds nothing to send. */
    private var sentOn: FieldState.Open? = null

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
        if (typing.value.text.isBlank() && (state.files.isEmpty() || sentOn === state)) return
        sentOn = state
        onAction(FieldAction.Send(written()))
        // A changed message stays until it is saved.
        if (state.editing == null) typing.put(TextFieldValue())
    }

    /** From the sign that opened the list to the cursor, whatever was typed there since. */
    fun pick(suggestion: Suggestion) {
        val (text, cursor) = typing.value.text to typing.value.selection.end
        val from = text.lastIndexOf(suggestion.typed.first(), cursor - 1).takeIf { it >= 0 && cursor > 0 } ?: cursor
        // An emoji takes the place of its name, and does not begin with the sign.
        val start = if (suggestion is Suggestion.OfEmoji) text.lastIndexOf(':', cursor - 1).takeIf { it >= 0 && cursor > 0 } ?: cursor else from
        typing.put(TextFieldValue(text.replaceRange(start, cursor, suggestion.typed), TextRange(start + suggestion.typed.length)))
        onAction(FieldAction.Pick(suggestion, text.signs(start), written()))
    }

    /** They belong to a new message, and wait while an old one is changed. */
    private fun takeReturned() {
        val new = state.returned.filter { it.number > returned }.sortedBy { it.number }
        if (new.isEmpty() || state.editing != null) return
        returned = new.last().number
        val now = typing.value
        val before = new.reversed().joinToString(BETWEEN) { it.text } + if (now.text.isEmpty()) "" else BETWEEN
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
    val writing = remember(typing) { Writing(typing, state, onAction) }
    writing.shows(state, onAction)
    LaunchedEffect(state.returned, state.writing) { writing.tellsWhatItTook() }
    return writing
}
