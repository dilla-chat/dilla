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
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.contentType
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.TypeToken
import chat.dilla.design.Words
import chat.dilla.design.style

/**
 * The text of a field belongs to the view-model, its cursor to the field. A view-model may answer a moment later: until then the
 * field shows what was typed, knows its own words when they come back, and takes everything else as the new text.
 */
private class Typing(text: String, selection: TextRange) {
    var value by mutableStateOf(TextFieldValue(text, TextRange(selection.start.coerceAtMost(text.length), selection.end.coerceAtMost(text.length))))
        private set
    private var seen = text
    private val sent = ArrayDeque<String>()

    fun given(text: String) {
        if (text == seen) return
        seen = text
        val own = sent.indexOf(text)
        if (own >= 0) repeat(own + 1) { sent.removeFirst() }
        else {
            sent.clear()
            value = TextFieldValue(text, TextRange(text.length))
        }
    }

    fun typed(new: TextFieldValue, send: (String) -> Unit) {
        val changed = new.text != value.text
        value = new
        if (!changed) return
        sent += new.text
        send(new.text)
    }

    companion object {
        /** The cursor alone: the text may be a password or the recovery key, and what is saved is written to the phone's storage. */
        fun saver(text: String) = Saver<Typing, List<Int>>({ listOf(it.value.selection.start, it.value.selection.end) }, { (start, end) -> Typing(text, TextRange(start, end)) })
    }
}

/** The part that both kinds of field share. [clean] leaves out what the field does not take. */
@Composable
private fun Field(
    text: String, onText: (String) -> Unit, modifier: Modifier, enabled: Boolean, type: TypeToken, error: String?, name: String?, content: ContentType?, keyboard: KeyboardOptions, onDone: (() -> Unit)?,
    shown: VisualTransformation = VisualTransformation.None, clean: (String) -> String = { it }, look: @Composable (isFocused: Boolean, inner: @Composable () -> Unit) -> Unit,
) {
    val typing = rememberSaveable(saver = Typing.saver(text)) { Typing(text, TextRange(text.length)) }
    typing.given(text)
    val touches = remember { MutableInteractionSource() }
    val isFocused by touches.collectIsFocusedAsState()
    CompositionLocalProvider(LocalTextSelectionColors provides SELECTION) {
        BasicTextField(
            typing.value,
            onValueChange = { new ->
                val kept = clean(new.text)
                val taken = if (kept == new.text) new else TextFieldValue(kept, TextRange(clean(new.text.take(new.selection.end)).length))
                typing.typed(taken, onText)
            },
            modifier.semantics {
                if (name != null) contentDescription = name
                if (error != null) error(error)
                if (content != null) contentType = content
            },
            enabled, textStyle = type.style(if (enabled) Colors.text else Dilla.colors.textQuiet), keyboardOptions = keyboard, keyboardActions = KeyboardActions(onAny = { if (onDone != null) onDone() else defaultKeyboardAction(ImeAction.Next) }),
            singleLine = true, visualTransformation = shown, interactionSource = touches, cursorBrush = SolidColor(Colors.accent),
        ) { inner -> look(isFocused && enabled, inner) }
    }
}
private val SELECTION = TextSelectionColors(handleColor = Colors.accent, backgroundColor = Colors.accent.copy(alpha = 0.4f))

@Composable
private fun Modifier.fieldEdge(isFocused: Boolean, isWrong: Boolean): Modifier {
    val color = if (isWrong) Colors.danger else if (isFocused) Colors.accent else Dilla.colors.controlEdge
    return border(if (isFocused && Dilla.look.contrast) Sizes.focusRing else 1.dp, color, RoundedCornerShape(Sizes.radiusButton))
}

/** What the keyboard is for. The password manager and the keyboard's suggestions go by it. */
enum class FieldKind { Address, Username, Password, Key }

/**
 * A field with its [label] above. [spoken] replaces what a screen reader says of it, the text included: a recovery key is read in
 * its groups, not here. [count] stands at the right of the label. [hint] shows while it is empty. [onDone]: the way on from the
 * keyboard; without it the keyboard leads to the next field.
 */
@Composable
fun LabelledField(
    label: String, text: String, onText: (String) -> Unit, kind: FieldKind, modifier: Modifier = Modifier, enabled: Boolean = true, hint: String = "", error: String? = null,
    spoken: String? = null, onDone: (() -> Unit)? = null, count: (@Composable () -> Unit)? = null, helper: (@Composable () -> Unit)? = null,
) {
    val keyboard = KeyboardOptions(
        capitalization = if (kind == FieldKind.Key) KeyboardCapitalization.Characters else KeyboardCapitalization.None,
        autoCorrectEnabled = false,
        keyboardType = when (kind) { FieldKind.Address -> KeyboardType.Uri; FieldKind.Password -> KeyboardType.Password; else -> KeyboardType.Text },
        imeAction = if (onDone == null) ImeAction.Next else ImeAction.Go,
    )
    val content = when (kind) { FieldKind.Username -> ContentType.Username; FieldKind.Password -> ContentType.Password; else -> null }
    val type = if (kind == FieldKind.Key) Type.field.copy(tracking = Type.key.tracking) else Type.field
    Field(text, onText, modifier.fillMaxWidth(), enabled, type, error, spoken, content, keyboard, onDone, if (kind == FieldKind.Password) PasswordVisualTransformation() else VisualTransformation.None) { isFocused, inner ->
        // The label lies inside the field, so that a reader says both at one stop and a tap on it opens the keyboard.
        Column {
            Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(Sizes.fieldGap)) {
                DillaText(label, Type.`interface`, Modifier.weight(1f).then(if (spoken == null) Modifier else Modifier.unspoken()), Dilla.colors.textQuiet)
                count?.invoke()
            }
            Row(
                Modifier.padding(top = Sizes.fieldLabelGap).fillMaxWidth().heightIn(min = Sizes.fieldHeight).background(Colors.surface, RoundedCornerShape(Sizes.radiusButton)).fieldEdge(isFocused, error != null)
                    .padding(start = Sizes.fieldPadding, end = if (helper == null) Sizes.fieldPadding else Sizes.textGapSmall),
                Arrangement.spacedBy(Sizes.fieldGap), Alignment.CenterVertically,
            ) {
                Box(Modifier.weight(1f).padding(vertical = Sizes.buttonPaddingVertical)) {
                    if (text.isEmpty() && hint.isNotEmpty()) DillaText(hint, Type.field, color = Dilla.colors.textQuiet)
                    inner()
                }
                helper?.invoke()
            }
        }
    }
}

/** What is wrong with the field above it. */
@Composable
fun FieldError(text: String, modifier: Modifier = Modifier) = Row(modifier.padding(top = Sizes.fieldErrorGap), Arrangement.spacedBy(Sizes.chipGap)) {
    DillaText("!", Type.`interface`, Modifier.unspoken(), Colors.danger)
    DillaText(text, Type.`interface`, Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Assertive }, Colors.danger)
}

/** The six digits, one field in six cells: a pasted code and the one that the phone offers land in it whole, with or without spaces. */
@Composable
fun CodeField(digits: String, onDigits: (String) -> Unit, onDone: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true, error: String? = null) {
    val type = Type.heading.copy(weight = SEMI_BOLD)
    Field(
        digits, onDigits, modifier.fillMaxWidth(), enabled, type, error, Words.a2Step2SixDigitCode(), ContentType.SmsOtpCode, KeyboardOptions(keyboardType = KeyboardType.NumberPassword, imeAction = ImeAction.Go), onDone,
        clean = { typed -> typed.filter { it in '0'..'9' }.take(DIGITS) },
    ) { isFocused, inner ->
        Box {
            Row(horizontalArrangement = Arrangement.spacedBy(Sizes.codeDigitGap)) {
                for (at in 0 until DIGITS) Box(
                    Modifier.weight(1f).heightIn(min = Sizes.codeDigit).background(Colors.surface, RoundedCornerShape(Sizes.radiusButton)).fieldEdge(isFocused && at == digits.length.coerceAtMost(DIGITS - 1), error != null),
                    Alignment.Center,
                ) { DillaText(digits.getOrNull(at)?.toString().orEmpty(), type, Modifier.unspoken(), if (enabled) Colors.text else Dilla.colors.textQuiet, TextAlign.Center) }
            }
            // The field itself is there for the cursor and the keyboard; the cells show what it holds.
            Box(Modifier.matchParentSize().alpha(0f)) { inner() }
        }
    }
}
private const val DIGITS = 6
