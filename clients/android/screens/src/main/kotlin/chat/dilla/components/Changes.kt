package chat.dilla.components

import android.os.SystemClock
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.layout
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Motion
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.design.spokenName
import chat.dilla.design.time
import chat.dilla.model.Change
import chat.dilla.model.ChangeStep
import chat.dilla.model.Emoji
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageActionKind
import kotlinx.coroutines.delay

/** What was asked, by the name of its action. An emoji is [spoken] by its name and drawn as itself. */
@Composable
internal fun Change.name(spoken: Boolean = false): String = when {
    what != MessageActionKind.React -> what.words("")
    emoji == null -> Words.d2Reaction()
    else -> Words.d2ChangeRowReactionEmoji(emoji.written(spoken))
}
/** In the middle of a text. */
internal fun Emoji.written(spoken: Boolean = false): String = when (this) {
    is Emoji.Sign -> if (spoken) name else text
    is Emoji.Own -> if (spoken) isolated(name) else ":$name:"
}

/** Under a message: each of its [changes] that is on its way or did not arrive, in a row of its own. They keep their order, and one that is tried again its place. */
@Composable
internal fun Changes(changes: List<Change>, onAction: (MessageAction) -> Unit) {
    if (changes.isEmpty()) return
    // One guard for all of them: as a row goes, the next one stands under the finger.
    val once = rememberOnceRead(changes.filter { it.step == ChangeStep.Failed }.map { it.id }, onAction)
    Column(Modifier.padding(top = Sizes.textGapSmall)) { for (change in changes) key(change.id) { ChangeRow(change, once) } }
}

@Composable
private fun ChangeRow(change: Change, once: (MessageAction) -> Unit) {
    val failed = change.step == ChangeStep.Failed
    val (isOld, hasFailed) = rememberSaveable { mutableStateOf(failed) } to rememberSaveable { mutableStateOf(failed) }
    // Most arrive at once, and then nothing moves for them.
    val wait = Dilla.time(Motion.changeRowAppearsAfter).toLong()
    LaunchedEffect(Unit) { if (!isOld.value) { delay(wait); isOld.value = true } }
    SideEffect { if (failed) { isOld.value = true; hasFailed.value = true } }
    if (!isOld.value && !failed) return
    val (name, said) = change.name() to change.name(spoken = true)
    val type = Type.`interface`
    val words: @Composable (Modifier) -> Unit = { modifier ->
        val spoken = if (failed) Words.d2ChangeRowChangeNotSaved(said) else Words.d2ChangeRowChangeSaving(said)
        val calls = if (said == name) modifier else modifier.semantics { spokenName = spoken }
        if (failed) {
            val body = Dilla.colors.textBody
            DillaText(Words.d2ChangeRowChangeNotSaved(name), type, calls, Colors.danger, marks = { drawn -> listOf(AnnotatedString.Range(SpanStyle(body), 0, name.length.coerceAtMost(drawn.length))) })
        } else DillaText(Words.d2ChangeRowChangeSaving(name), type, calls, Dilla.colors.textQuiet)
    }
    // While it is tried again they are not there, and the row stays as high as it was.
    val buttons: @Composable () -> Unit = {
        if (failed || hasFailed.value) Row(if (failed) Modifier else Modifier.clearAndSetSemantics {}.keepsPlace()) {
            if (change.canRetry) WordButton(Words.shellMessageRetry(), { once(MessageAction.RetryChange(change.id)) }, type = type)
            WordButton(Words.shellMessageDiscard(), { once(MessageAction.DiscardChange(change.id)) }, type = type, color = Colors.textStrong)
        }
    }
    if (Dilla.look.stacks) Column(Modifier.fillMaxWidth().heightIn(min = Sizes.changeRowHeight).padding(top = Sizes.rowPreviewGap)) { words(Modifier); Box(Modifier.offset(x = -Sizes.toastButtonPadding)) { buttons() } }
    else Row(Modifier.fillMaxWidth().heightIn(min = Sizes.changeRowHeight), verticalAlignment = Alignment.CenterVertically) { words(Modifier.weight(1f)); buttons() }
    // What somebody wrote and could lose. While it is on its way for the first time nothing is lost.
    if (change.what == MessageActionKind.Edit && change.text != null && (failed || hasFailed.value)) {
        val lift = if (Dilla.look.stacks) Modifier else Modifier.lifted()
        DillaText("“${isolated(change.text)}”", Type.extraSmall, lift.padding(bottom = Sizes.listPadding), Dilla.colors.textQuiet, shorten = Shortening.Preview)
    }
}

/** It takes its room, and is neither drawn nor pressed. */
private fun Modifier.keepsPlace(): Modifier = layout { measurable, room -> measurable.measure(room).let { layout(it.width, it.height) {} } }
/** Into the empty lower edge of the row above. */
private fun Modifier.lifted(): Modifier = layout { measurable, room ->
    val inside = measurable.measure(room)
    val by = Sizes.changeTextLift.roundToPx()
    layout(inside.width, (inside.height - by).coerceAtLeast(0)) { inside.place(0, -by) }
}

/**
 * Once something is settled, the next one that failed stands in its place and may look the same. So after a tap, and after [what] is there has changed, the buttons take
 * none for so long that whoever taps again has seen which one it is.
 */
@Composable
internal fun rememberOnceRead(what: Any?, onAction: (MessageAction) -> Unit): (MessageAction) -> Unit {
    val act by rememberUpdatedState(onAction)
    val pressed = remember { mutableStateOf<Long?>(null) }
    val began = remember(what) { SystemClock.uptimeMillis() }
    return { action ->
        val now = SystemClock.uptimeMillis()
        val last = pressed.value
        if (last == null || now - last >= AFTER_A_TAP && now - began >= NEXT_IS_READ) { pressed.value = now; act(action) }
    }
}
/** In milliseconds. */
private const val AFTER_A_TAP = 1000L
private const val NEXT_IS_READ = 500L
