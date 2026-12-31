package chat.dilla.components

import android.os.SystemClock
import android.view.InputDevice
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalViewConfiguration
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import chat.dilla.model.Editing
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
        if (state.suggestions != this.state.suggestions) marked = 0
        this.state = state
        if (isAnother) { typing.begin(state.text); word = null; closedFor = null } else typing.given(state.text)
        takeReturned()
    }

    private fun written(): Written = typing.value.let { now ->
        Written(now.text, if (now.selection.collapsed) now.text.signs(now.selection.end) else null, state.writing, returned)
    }

    fun typed() {
        val press = pressed
        if (press != null && isLineOfPress() && enter()) {
            // The line of a second quick press may still come, and must not begin the next message.
            if (press.times > 1) pressed = Press(typing.value, press.at, press.times - 1)
            return
        }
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
        if (state.editing == null) { typing.put(TextFieldValue()); word = null; closedFor = null }
    }

    /** Where the word begins that a name is picked for: the last one with a sign that the cursor was in, wherever it is now. Null: the cursor was in none yet. */
    private var word: Int? = null

    private fun aim() {
        val (text, selection) = typing.value.text to typing.value.selection
        val now = if (selection.collapsed) text.wordAt(selection.end) else null
        if (now != null) word = now
        if (now != closedFor) closedFor = null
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
        closedFor = null
        onAction(FieldAction.Pick(suggestion, text.signs(start), written()))
    }

    /** Which of the names a connected keyboard would take, and whether it was used for that. */
    var marked by mutableIntStateOf(0)
        private set
    var usesKeys by mutableStateOf(false)
        private set
    /** Where the word begins for which nobody wants to pick a name. */
    private var closedFor by mutableStateOf<Int?>(null)
    val suggestions: List<Suggestion> get() = if (closedFor == null) state.suggestions else emptyList()
    /** Those that a key can take: of the word that the cursor is in, and not of one that is done and that the app still shows the names for. */
    private val inReach: List<Suggestion> get() = if (word == PICKED || typing.value.run { !selection.collapsed || text.wordAt(selection.end) == null }) emptyList() else suggestions
    /** What stood in the field as Enter went to the input method, and when. Forgotten with the next thing that happens. */
    private var pressed: Press? = null
    private class Press(val before: TextFieldValue, val at: Long, val times: Int)

    /** Whether the method has written nothing but a line for the key, at the cursor. Then all is as it was before. */
    private fun isLineOfPress(): Boolean {
        val press = pressed ?: return false
        val (now, before) = typing.value to press.before
        val at = before.selection
        // The end of an open word is no change.
        if (now.text == before.text && now.selection == at) return false
        pressed = null
        if (SystemClock.uptimeMillis() - press.at >= ITS_LINE || now.selection != TextRange(at.min + 1) || now.text != before.text.replaceRange(at.min, at.max, "\n")) return false
        typing.put(TextFieldValue(before.text, at))
        return true
    }
    /** The key that is down and did something here. Until it is up it does nothing more. */
    private var held: Key? = null

    /**
     * Whether a key of a connected keyboard was meant for this page, and not for the text. A press does one thing, with its first event: one that began elsewhere, or
     * took a name, sends nothing by going on.
     * [isBefore] the phone's input method, which always has it first: it may be at a word that the field knows nothing of. What it passes on it did not want, and if
     * it writes a line for Enter, that is the press.
     */
    fun takes(event: KeyEvent, isBefore: Boolean): Boolean {
        if (!event.isOfKeyboard()) return false
        val key = event.key
        val isEnter = key == Key.Enter || key == Key.NumPadEnter
        if (event.type != KeyEventType.KeyDown) return (held == key).also { if (it) held = null }
        val names = inReach
        val step = when (key) { Key.DirectionUp -> -1; Key.DirectionDown -> 1; else -> 0 }
        if (event.nativeKeyEvent.repeatCount > 0) {
            if (held == key && step != 0 && names.isNotEmpty()) marked = (marked + step).mod(names.size)
            return held == key || isEnter
        }
        held = null
        val last = pressed
        pressed = null
        if (event.isCtrlPressed || event.isAltPressed || event.isMetaPressed || event.isShiftPressed && !isEnter) return false
        if (isBefore) {
            if (isEnter && !event.isShiftPressed) pressed = Press(typing.value, SystemClock.uptimeMillis(), if (last != null && last.before.text == typing.value.text) last.times + 1 else 1)
            return false
        }
        when {
            isEnter && event.isShiftPressed -> newLine()
            names.isNotEmpty() && step != 0 -> marked = (marked + step).mod(names.size)
            isEnter -> enter()
            names.isNotEmpty() && key == Key.Tab -> pick(names[marked.coerceAtMost(names.lastIndex)])
            names.isNotEmpty() && key == Key.Escape -> closedFor = word?.takeIf { it != PICKED } ?: typing.value.run { text.wordAt(selection.end) } ?: NOWHERE
            key == Key.Escape && (state.reply != null || state.editing != null) -> if (state.editing != Editing.Saving) onAction(FieldAction.Cancel(state.writing))
            else -> return false
        }
        if (names.isNotEmpty()) usesKeys = true
        held = key
        return true
    }
    /** Whether there was something for it to do. */
    private fun enter(): Boolean {
        val names = inReach
        if (names.isNotEmpty()) pick(names[marked.coerceAtMost(names.lastIndex)]) else if (state.copy(text = typing.value.text).canSend) send() else return false
        return true
    }
    private fun newLine() {
        if (state.editing == Editing.Saving) return
        val (text, selection) = typing.value.text to typing.value.selection
        typing.put(TextFieldValue(text.replaceRange(selection.min, selection.max, "\n"), TextRange(selection.min + 1)))
        typed()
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
private const val NOWHERE = -2
/** So long, in milliseconds, a method may take to write the line for a key. */
private const val ITS_LINE = 500L

/** Not the one on the screen, and none that only has a few keys: a remote control and a barcode reader send Enter as well. */
private fun KeyEvent.isOfKeyboard(): Boolean = nativeKeyEvent.run { flags and android.view.KeyEvent.FLAG_SOFT_KEYBOARD == 0 && InputDevice.getDevice(deviceId)?.let { !it.isVirtual && it.keyboardType == InputDevice.KEYBOARD_TYPE_ALPHABETIC } == true }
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
