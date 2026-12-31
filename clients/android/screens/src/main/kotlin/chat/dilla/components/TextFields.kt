package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.LocalTextSelectionColors
import androidx.compose.foundation.text.selection.TextSelectionColors
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.autofill.ContentType
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentType
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.VerbatimTtsAnnotation
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.withAnnotation
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.TypeToken
import chat.dilla.design.Words
import chat.dilla.design.at
import chat.dilla.design.plain
import chat.dilla.design.spokenName
import chat.dilla.design.style
import kotlin.math.min

/**
 * The text of a field belongs to the view-model, its cursor to the field. A view-model may answer a moment later: until then the
 * field shows what was typed, knows its own words when they come back, and takes everything else as the new text. What never comes back
 * was refused: it goes when the person leaves the field. [ownsText]: from the first letter on the text is the field's, and nothing takes its place but [begin].
 */
internal class Typing(text: String, selection: TextRange, private val showsStart: Boolean = false, private val ownsText: Boolean = false) {
    var value by mutableStateOf(TextFieldValue(text, TextRange(selection.start.coerceAtMost(text.length), selection.end.coerceAtMost(text.length))))
        private set
    private var seen = text
    private val sent = ArrayDeque<String>()
    private var isTouched = false

    fun given(text: String) {
        if (text == seen || isTouched) return
        seen = text
        val own = sent.indexOf(text)
        if (own >= 0) repeat(own + 1) { sent.removeFirst() }
        else begin(text)
    }

    /** Another text, whatever stood there. */
    fun begin(text: String) {
        seen = text
        isTouched = false
        sent.clear()
        value = TextFieldValue(text, TextRange(if (showsStart) 0 else text.length))
    }

    /** The person's own doing. Whether it is another text than before. */
    fun put(new: TextFieldValue): Boolean {
        val changed = new.text != value.text
        value = new
        if (changed && ownsText) isTouched = true else if (changed) sent += new.text
        return changed
    }

    fun left() {
        if (ownsText) return
        sent.clear()
        if (value.text != seen) value = TextFieldValue(seen, TextRange(seen.length))
    }

    companion object {
        /** The cursor alone: what is saved is written to the phone's storage, and what was typed may be private. */
        fun saver(text: String, ownsText: Boolean = false) = Saver<Typing, List<Int>>({ listOf(it.value.selection.start, it.value.selection.end) }, { (start, end) -> Typing(text, TextRange(start, end), ownsText = ownsText) })
    }
}

/**
 * The part that both kinds of field share. [clean] leaves out what the field does not take. While it is [busy] it can only be read, but
 * whoever is in it stays there with the keyboard, for the next try: turned off or made to be read only, it would lose them. [onLeft]:
 * the person was in there and has gone. [staysAtEnd]: the cursor goes nowhere else. [isSecret]: not even the cursor is saved, as its place says how
 * long the secret is. [showsStart]: of a text that is put there and is too long for the line, the beginning is in sight. [lines]: so many at most, then it scrolls. [written]: the page has it, and hears by [onWritten], in the place of [onText], when something else stands there or the cursor went elsewhere.
 */
@Composable
internal fun Field(
    text: String, onText: (String) -> Unit, modifier: Modifier, busy: Boolean, isSecret: Boolean, type: TypeToken, error: String?, name: String?, state: String?, content: ContentType?, keyboard: KeyboardOptions, onDone: (() -> Unit)?,
    shown: VisualTransformation = VisualTransformation.None, onLeft: () -> Unit = {}, staysAtEnd: Boolean = false, showsStart: Boolean = false, lines: Int = 1, written: Typing? = null, onWritten: () -> Unit = {}, clean: (String) -> String = { it }, look: @Composable (isFocused: Boolean, inner: @Composable () -> Unit) -> Unit,
) {
    val fresh = { Typing(text, TextRange(if (showsStart) 0 else text.length), showsStart) }
    val typing = written ?: if (isSecret) remember(calculation = fresh) else rememberSaveable(saver = Typing.saver(text), init = fresh)
    if (written == null) typing.given(text)
    val touches = remember { MutableInteractionSource() }
    val isFocused by touches.collectIsFocusedAsState()
    var wasFocused by remember { mutableStateOf(false) }
    LaunchedEffect(isFocused) {
        if (wasFocused && !isFocused) {
            typing.left()
            onLeft()
        }
        wasFocused = isFocused
    }
    val stays = remember(busy) { isFocused }
    CompositionLocalProvider(LocalTextSelectionColors provides if (staysAtEnd) NONE else SELECTION) {
        BasicTextField(
            typing.value,
            onValueChange = { new ->
                if (busy) return@BasicTextField
                val kept = clean(new.text)
                val taken = if (kept == new.text) new else TextFieldValue(kept, TextRange(clean(new.text.take(new.selection.end)).length))
                val put = if (staysAtEnd) TextFieldValue(kept, TextRange(kept.length)) else taken
                val moves = put.selection != typing.value.selection
                val changed = typing.put(put)
                if (written == null && changed) onText(put.text)
                if (written != null && (changed || moves)) onWritten()
            },
            modifier.semantics {
                if (name != null) spokenName = name
                if (state != null) stateDescription = state
                // Who is in the field hears it from the line below, which says it as it comes.
                if (error != null && !isFocused) error(error)
                if (content != null) contentType = content
            },
            readOnly = busy && !stays, textStyle = type.style(if (busy) Dilla.colors.textQuiet else Colors.text), keyboardOptions = keyboard, keyboardActions = KeyboardActions(onAny = { if (busy) Unit else if (onDone != null) onDone() else defaultKeyboardAction(ImeAction.Next) }),
            singleLine = lines == 1, maxLines = lines, visualTransformation = shown, interactionSource = touches, cursorBrush = SolidColor(Colors.accent),
        ) { inner -> look(isFocused, inner) }
    }
}
/** For cells that show the text in the place of the field: its handle would lie across them. */
private val NONE = TextSelectionColors(Color.Transparent, Color.Transparent)
private val SELECTION = TextSelectionColors(handleColor = Colors.accent, backgroundColor = Colors.accent.copy(alpha = 0.4f))

@Composable
private fun Modifier.fieldEdge(isFocused: Boolean, isWrong: Boolean): Modifier {
    val color = if (isWrong) Colors.danger else if (isFocused) Colors.accent else Dilla.colors.controlEdge
    return border(if (isFocused) Dilla.lengths.fieldBorder else 1.dp, color, RoundedCornerShape(Sizes.radiusButton))
}

/** The box of a field, with what stands [before] and [after] the text in it. [hint] is drawn where the text begins. */
@Composable
internal fun FieldBox(isFocused: Boolean, isWrong: Boolean, high: Dp, around: Dp, inner: @Composable () -> Unit, modifier: Modifier = Modifier, before: (@Composable () -> Unit)? = null, after: (@Composable () -> Unit)? = null, hint: @Composable () -> Unit) = Row(
    modifier.fillMaxWidth().heightIn(min = high).background(Colors.surface, RoundedCornerShape(Sizes.radiusButton)).fieldEdge(isFocused, isWrong).padding(start = Sizes.fieldPadding, end = if (after == null) Sizes.fieldPadding else Sizes.textGapSmall),
    Arrangement.spacedBy(Sizes.fieldGap), Alignment.CenterVertically,
) {
    before?.invoke()
    Box(Modifier.weight(1f).padding(vertical = around)) {
        hint()
        inner()
    }
    after?.invoke()
}

/** It finds as somebody types. [label] says what, in the field until something is typed. */
@Composable
internal fun SearchField(label: String, query: String, onQuery: (String) -> Unit, modifier: Modifier = Modifier) {
    val keyboard = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false, KeyboardType.Text, ImeAction.Search)
    val focus = LocalFocusManager.current
    Field(query, onQuery, modifier.fillMaxWidth(), busy = false, isSecret = false, Type.field, error = null, name = null, state = null, content = null, keyboard, onDone = { focus.clearFocus() }) { isFocused, inner ->
        Box {
            Box(Modifier.matchParentSize().semantics { text = AnnotatedString(label) })
            FieldBox(isFocused, isWrong = false, Sizes.touchTarget, Sizes.fieldGap, inner, before = { Sign(Icons.search, Sizes.rowIcon, Dilla.colors.textQuiet) }) {
                if (query.isEmpty()) DillaText(label, Type.field, Modifier.unspoken(), Dilla.colors.textQuiet)
            }
        }
    }
}

/** What the keyboard is for. The password manager and the keyboard's suggestions go by it. */
/** [Text]: a name or a line of one's own; [LongText]: a few lines, as a bio. */
enum class FieldKind { Address, Invite, Username, NewUsername, Password, NewPassword, Key, BackupCode, Text, LongText }
/** What is read from paper: in capitals, and in groups. */
private val FieldKind.isKey get() = this == FieldKind.Key || this == FieldKind.BackupCode
private val FieldKind.isPassword get() = this == FieldKind.Password || this == FieldKind.NewPassword
private val FieldKind.isSecret get() = isPassword || this == FieldKind.Invite || isKey
/** How much of the text is there. [done]: all of it. */
class FieldCount(val text: String, val done: Boolean)

/**
 * A field with its [label] above. [spoken] replaces what a screen reader says of it, the text included: a recovery key is read in
 * its groups, not here. [count] stands at the right of the label, and at large text below it. [hint] shows while it is empty. [onDone]: the way on from the
 * keyboard; without it the keyboard leads to the next field. [onLeft]: the person was in the field and has gone.
 * An invite may be from somebody else: signs that turn letters, and controls, are neither shown nor taken. A password is taken as it is typed.
 */
@Composable
fun LabelledField(
    label: String, text: String, onText: (String) -> Unit, kind: FieldKind, modifier: Modifier = Modifier, busy: Boolean = false, hint: String = "", error: String? = null,
    spoken: String? = null, onDone: (() -> Unit)? = null, onLeft: () -> Unit = {}, count: FieldCount? = null, helper: (@Composable () -> Unit)? = null,
) {
    val keyboard = KeyboardOptions(
        capitalization = if (kind.isKey) KeyboardCapitalization.Characters else KeyboardCapitalization.None,
        autoCorrectEnabled = false,
        // All but the password are shown, but the keyboard has to take each for one: any other text it may suggest again, and learn.
        keyboardType = if (kind.isSecret) KeyboardType.Password else if (kind == FieldKind.Address) KeyboardType.Uri else KeyboardType.Text,
        imeAction = if (onDone == null) ImeAction.Next else ImeAction.Go,
    )
    val content = when (kind) { FieldKind.Username -> ContentType.Username; FieldKind.NewUsername -> ContentType.NewUsername; FieldKind.Password -> ContentType.Password; FieldKind.NewPassword -> ContentType.NewPassword; else -> null }
    val type = if (kind == FieldKind.Key) Type.field.copy(tracking = Type.key.tracking) else Type.field
    Field(
        if (kind.isPassword) text else plain(text), onText, modifier.fillMaxWidth(), busy, kind.isSecret, type, error, spoken, state = null, content, keyboard, onDone,
        if (kind.isPassword) PasswordVisualTransformation() else VisualTransformation.None, onLeft, showsStart = kind == FieldKind.Invite, lines = if (kind == FieldKind.LongText) LONG_LINES else 1, clean = { typed -> if (kind.isKey) typed.keyLetters() else if (kind.isPassword) typed else plain(typed) },
    ) { isFocused, inner ->
        // The label lies inside the field, so that a reader says both at one stop and a tap on it opens the keyboard.
        Column {
            Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(Sizes.fieldGap)) {
                DillaText(label, Type.`interface`, Modifier.weight(1f).then(if (spoken == null) Modifier else Modifier.unspoken()), Dilla.colors.textQuiet)
                if (count != null && !Dilla.look.stacks) Count(count)
            }
            if (count != null && Dilla.look.stacks) Count(count)
            FieldBox(isFocused, error != null, Sizes.fieldHeight, Sizes.buttonPaddingVertical, inner, Modifier.padding(top = Sizes.fieldLabelGap), after = helper) {
                if (text.isEmpty() && hint.isNotEmpty()) DillaText(hint, Type.field, color = Dilla.colors.textQuiet)
            }
        }
    }
}

@Composable
private fun Count(count: FieldCount) = DillaText(count.text, Type.`interface`, Modifier.unspoken(), if (count.done) Colors.liveText else Dilla.colors.textQuiet)

private const val LONG_LINES = 4

/** Of a typed or pasted key: its letters and digits, and what people put between its groups. No key holds anything else. */
private fun String.keyLetters() = map { if (it.isWhitespace()) ' ' else it }.filter { it in '0'..'9' || it in 'A'..'Z' || it in 'a'..'z' || it == ' ' || it == '-' }.joinToString("")

/**
 * What is wrong with the field above it, and in quiet where to look. [first]: what a person has to know before that. It is one announcement with the
 * rest: of two that come at once, a reader says the more urgent one first. [waits]: another one may come at the same time, and is told first and to its end.
 */
@Composable
fun FieldError(text: String, modifier: Modifier = Modifier, look: String? = null, first: String? = null, waits: Boolean = false) = Column(
    modifier.padding(top = Sizes.fieldErrorGap).semantics(mergeDescendants = true) { liveRegion = if (waits) LiveRegionMode.Polite else LiveRegionMode.Assertive }, Arrangement.spacedBy(Sizes.fieldErrorGap),
) {
    if (first != null) DillaText(first, Type.interfaceLarge, color = Colors.textStrong)
    Row(horizontalArrangement = Arrangement.spacedBy(Sizes.chipGap)) {
        DillaText("!", Type.`interface`, Modifier.unspoken(), Colors.danger)
        DillaText(text, Type.`interface`, Modifier.weight(1f), Colors.danger)
    }
    if (look != null) DillaText(look, Type.`interface`, color = Colors.textStrong)
}

/**
 * The six digits, one field in six cells: a pasted code and the one that the phone offers land in it whole, with or without spaces. A
 * reader has them as one stop, digit by digit.
 */
@Composable
fun CodeField(digits: String, onDigits: (String) -> Unit, onDone: () -> Unit, modifier: Modifier = Modifier, busy: Boolean = false, error: String? = null) {
    val type = Type.heading.copy(weight = SEMI_BOLD)
    val name = Words.s413SixDigitCode()
    Field(
        digits, onDigits, modifier.fillMaxWidth(), busy, isSecret = false, type, error, name = null, state = Words.s413NOf6Digits(digits.length), AuthenticatorCode, KeyboardOptions(keyboardType = KeyboardType.NumberPassword, imeAction = ImeAction.Go), onDone, DigitByDigit, staysAtEnd = true,
        clean = { typed -> typed.filter { it in '0'..'9' }.take(DIGITS) },
    ) { isFocused, inner ->
        Box {
            // A label that nobody sees. As the name of the field it would keep a reader from what is in there.
            Box(Modifier.matchParentSize().semantics { this.text = AnnotatedString(name) })
            Row(horizontalArrangement = Arrangement.spacedBy(Sizes.codeDigitGap)) {
                for (at in 0 until DIGITS) Box(
                    Modifier.weight(1f).heightIn(min = Sizes.codeDigit).background(Colors.surface, RoundedCornerShape(Sizes.radiusButton)).fieldEdge(isFocused && at == digits.length.coerceAtMost(DIGITS - 1), error != null),
                    Alignment.Center,
                ) { DillaText(digits.getOrNull(at)?.toString().orEmpty(), type, Modifier.unspoken(), if (busy) Dilla.colors.textQuiet else Colors.text, TextAlign.Center) }
            }
            // The field itself is there for the cursor and the keyboard; the cells show what it holds.
            Box(Modifier.matchParentSize().alpha(0f)) { inner() }
        }
    }
}
internal const val DIGITS = 6
/** "902715" is no number. */
private val DigitByDigit = VisualTransformation { typed -> TransformedText(buildAnnotatedString { withAnnotation(VerbatimTtsAnnotation(typed.text)) { append(typed) } }, OffsetMapping.Identity) }
/** Android's own name for the code of an authenticator app. Compose only knows the one for a code that comes as a text message. */
private val AuthenticatorCode = ContentType("2faAppOTPCode")
