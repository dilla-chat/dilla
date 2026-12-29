package chat.dilla.components

import android.os.SystemClock
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.focus.FocusRequester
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
    /** Of the field. */
    val focus = FocusRequester()

    fun shows(state: FieldState.Open, onAction: (FieldAction) -> Unit) {
        this.onAction = onAction
        val isAnother = state.writing != this.state.writing
        this.state = state
        if (isAnother) { typing.begin(state.text); word = null } else typing.given(state.text)
        takeReturned()
    }

    private fun written(): Written = typing.value.let { now ->
        Written(now.text, if (now.selection.collapsed) now.text.signs(now.selection.end) else null, state.writing, returned)
    }

    fun typed() {
        aim()
        onAction(FieldAction.Edit(written()))
    }

    fun send() {
        if (typing.value.text.isBlank() && state.files.isEmpty()) return
        // Files and a changed message stay until the app shows something else, and two quick taps are one.
        val now = SystemClock.uptimeMillis()
        if ((typing.value.text.isBlank() || state.editing != null) && sentOn === state && now - sentAt < oneTap) return
        sentOn = state
        sentAt = now
        onAction(FieldAction.Send(written()))
        // A changed message stays until it is saved.
        if (state.editing == null) { typing.put(TextFieldValue()); word = null }
    }

    /** Where the word begins that a name is picked for: the last one with a sign that the cursor was in, wherever it is now. Null: the cursor was in none yet. */
    private var word: Int? = null

    private fun aim() {
        val (text, selection) = typing.value.text to typing.value.selection
        if (selection.collapsed) text.wordAt(selection.end)?.let { word = it }
    }

    /**
     * The word that begins with the sign goes, and nothing else: the list can be older than the words. Without such a word the name stands where the cursor is.
     * Once a name was picked there is nothing to pick for until the next sign, so that a list that is still there takes no name away.
     */
    fun pick(suggestion: Suggestion) {
        val (text, cursor) = typing.value.text to typing.value.selection.end
        val from = word ?: text.wordAt(cursor)
        if (from == PICKED) return
        val start = from?.takeIf { it < cursor && text[it] in SIGNS } ?: cursor
        val end = (start until cursor).firstOrNull { text[it].isWhitespace() } ?: cursor
        // The space behind it is there already.
        val typed = if (end < cursor && text[end] == ' ') suggestion.typed.trimEnd() else suggestion.typed
        typing.put(TextFieldValue(text.replaceRange(start, end, typed), TextRange(cursor + typed.length - (end - start))))
        word = PICKED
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
        word = word?.let { if (it == PICKED) it else it + before.length }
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
private const val PICKED = -1
private const val SIGNS = "@#:"
/** What a sign may follow, besides a space: as on the desktop. */
private const val OPENERS = "([{\"'"
/** The nearest sign before the place [at] that begins a word. */
private fun String.signBefore(at: Int): Int? = (at - 1 downTo 0).firstOrNull { this[it] in SIGNS && (it == 0 || this[it - 1].isWhitespace() || this[it - 1] in OPENERS) }
/** Where the word begins that is being written at the place [at], if it begins with a sign. */
private fun String.wordAt(at: Int): Int? = signBefore(at)?.takeIf { from -> (from until at).none { this[it].isWhitespace() } }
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
