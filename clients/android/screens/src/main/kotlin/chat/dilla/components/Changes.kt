package chat.dilla.components

import android.os.SystemClock
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.compositionLocalOf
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
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Motion
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.TypeToken
import chat.dilla.design.Words
import chat.dilla.design.at
import chat.dilla.design.isolated
import chat.dilla.design.spokenName
import chat.dilla.design.time
import chat.dilla.model.Change
import chat.dilla.model.ChangeOffer
import chat.dilla.model.ChangeStep
import chat.dilla.model.Emoji
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageActionKind
import kotlinx.coroutines.delay

/** What was asked, by the name of its action. An emoji is [spoken] by its name and drawn as itself. */
@Composable
internal fun Change.name(spoken: Boolean = false): String = when {
    what != MessageActionKind.React -> what.words("")
    // The eye has a sign for whether it was to be added, see [ReactionSign].
    emoji == null -> if (!spoken) Words.d2Reaction() else if (removes) Words.d2RemoveReaction() else Words.d2AddReaction()
    spoken -> if (removes) Words.d2ChangeRowRemoveReactionEmoji(emoji.written(spoken)) else Words.d2ChangeRowAddReactionEmoji(emoji.written(spoken))
    else -> Words.d2ChangeRowReactionEmoji(emoji.written())
}
/** In the middle of a text. */
internal fun Emoji.written(spoken: Boolean = false): String = when (this) {
    is Emoji.Sign -> if (spoken) name else text
    is Emoji.Own -> if (spoken) isolated(name) else ":$name:"
}

/** What its row offers once it has failed, in this order. */
internal fun Change.actions(): List<MessageAction> = when (offers) {
    ChangeOffer.Retry -> listOf(MessageAction.RetryChange(id), MessageAction.DiscardChange(id))
    ChangeOffer.Discard, ChangeOffer.Overtaken -> listOfNotNull(if (text != null) MessageAction.CopyChange(id) else null, MessageAction.DiscardChange(id))
    ChangeOffer.Nothing -> emptyList()
}

/** Under a message: each of its [changes] that is on its way or did not arrive, in a row of its own. They keep their order, and one that is tried again its place. */
@Composable
internal fun Changes(changes: List<Change>, onAction: (MessageAction) -> Unit) {
    // What comes to a message that had none moves what stands below it.
    val hadNone = remember { booleanArrayOf(false) }
    if (changes.isEmpty()) { hadNone[0] = true; return }
    // Those that have been in sight. They stay so, also when the row of the message was scrolled away.
    var seen by rememberSaveable { mutableStateOf(arrayListOf<String>()) }
    val shown = changes.filter { it.step == ChangeStep.Failed || it.id in seen }
    // One guard for all of them: as a row comes or goes, another one stands under the finger.
    val once = rememberOnceRead(shown.map { it.id }, hadNone[0], onAction)
    Column(Modifier.padding(top = Sizes.textGapSmall)) { for (change in changes) key(change.id) { ChangeRow(change, change in shown, once) { if (change.id !in seen) seen = ArrayList(seen + change.id) } } }
}

@Composable
private fun ChangeRow(change: Change, isShown: Boolean, once: (MessageAction) -> Unit, onSeen: () -> Unit) {
    val failed = change.step == ChangeStep.Failed
    val hasFailed = rememberSaveable { mutableStateOf(failed) }
    val see by rememberUpdatedState(onSeen)
    // Most arrive at once, and then nothing moves for them.
    val wait = Dilla.time(Motion.changeRowAppearsAfter).toLong()
    LaunchedEffect(Unit) { if (!isShown) { delay(wait); see() } }
    SideEffect { if (failed) { see(); hasFailed.value = true } }
    if (!isShown) return
    val (name, said) = change.name() to change.name(spoken = true)
    val type = Type.`interface`
    val why = if (failed && change.offers == ChangeOffer.Overtaken) Words.d2ChangeRowTheMessageHasChangedSince() else null
    val line: @Composable (Modifier) -> Unit = { modifier ->
        val spoken = listOfNotNull(if (failed) Words.d2ChangeRowChangeNotSaved(said) else Words.d2ChangeRowChangeSaving(said), why).joinToString(" · ")
        val calls = if (said == name && why == null) modifier else modifier.semantics { spokenName = spoken }
        if (failed) {
            val body = Dilla.colors.textBody
            DillaText(Words.d2ChangeRowChangeNotSaved(name), type, calls, Colors.danger, marks = { drawn -> listOf(AnnotatedString.Range(SpanStyle(body), 0, name.length.coerceAtMost(drawn.length))) })
        } else DillaText(Words.d2ChangeRowChangeSaving(name), type, calls, Dilla.colors.textQuiet)
    }
    val words: @Composable (Modifier) -> Unit = { modifier ->
        if (change.what != MessageActionKind.React) line(modifier)
        else Row(modifier, Arrangement.spacedBy(Sizes.fieldGap), Alignment.CenterVertically) { ReactionSign(change.removes); line(Modifier.weight(1f)) }
    }
    // While it is tried again they are not there, and the row stays as high as it was.
    val buttons: @Composable () -> Unit = {
        if (failed || hasFailed.value) Row(if (failed) Modifier else Modifier.clearAndSetSemantics {}.keepsPlace()) {
            for (action in change.actions()) when (action) {
                is MessageAction.DiscardChange -> WordButton(Words.shellMessageDiscard(), { once(action) }, type = type, color = Colors.textStrong)
                is MessageAction.CopyChange -> Box(Modifier.widthIn(min = Sizes.copyButtonWidth), Alignment.Center) {
                    // As wide as before: "discard" must not come under the finger.
                    if (LocalCopied.current == change.id) {
                        Box(Modifier.clearAndSetSemantics {}.keepsPlace()) { WordButton(Words.d2ChangeRowCopyTheText(), {}, type = type) }
                        Copied(type)
                    } else WordButton(Words.d2ChangeRowCopyTheText(), { once(action) }, Modifier.widthIn(min = Sizes.copyButtonWidth), type = type)
                }
                else -> WordButton(Words.shellMessageRetry(), { once(action) }, type = type)
            }
        }
    }
    if (Dilla.look.stacks) Column(Modifier.fillMaxWidth().heightIn(min = Sizes.changeRowHeight).padding(top = Sizes.rowPreviewGap)) { words(Modifier); Box(Modifier.offset(x = -Sizes.toastButtonPadding)) { buttons() } }
    else Row(Modifier.fillMaxWidth().heightIn(min = Sizes.changeRowHeight), verticalAlignment = Alignment.CenterVertically) { words(Modifier.weight(1f)); buttons() }
    // What somebody wrote and could lose. While it is on its way for the first time nothing is lost.
    val text = change.text?.takeIf { change.what == MessageActionKind.Edit && (failed || hasFailed.value) }
    if (why != null || text != null) Column((if (Dilla.look.stacks) Modifier else Modifier.lifted()).padding(bottom = Sizes.listPadding), Arrangement.spacedBy(Sizes.rowPreviewGap)) {
        if (why != null) DillaText(why, Type.extraSmall, Modifier.unspoken(), Colors.textStrong)
        if (text != null) DillaText("“${isolated(text)}”", Type.extraSmall, color = Dilla.colors.textQuiet, shorten = Shortening.Preview)
    }
}

/** Whether a reaction was to be added or taken away. A reader hears it in [Change.name]. */
@Composable
private fun ReactionSign(removes: Boolean) {
    val by = Type.`interface`.run { at(Dilla.look.textFactor).size / size }
    Box(Modifier.size(Sizes.changeSign * by).border(1.dp, Dilla.colors.controlEdge, RoundedCornerShape(Sizes.radiusSmall)), Alignment.Center) { Sign(if (removes) Icons.minus else Icons.plus, Sizes.changeSignIcon * by, Colors.text) }
}
/** For as long as it stands there, there is nothing to press. */
@Composable
private fun Copied(type: TypeToken) = Row(Modifier.heightIn(min = Sizes.touchTarget).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(Sizes.chipGap), Alignment.CenterVertically) {
    Sign(Icons.check, Sizes.copiedIcon, Dilla.colors.textBody)
    DillaText(Words.d2ChangeRowCopied(), type.copy(weight = SEMI_BOLD), color = Dilla.colors.textBody)
}

/** The change whose text was copied a moment ago. The page of a conversation knows it by itself; from outside only the gallery gives one, to draw that moment. */
val LocalCopied = compositionLocalOf<String?> { null }

/** It takes its room, and is neither drawn nor pressed. */
private fun Modifier.keepsPlace(): Modifier = layout { measurable, room -> measurable.measure(room).let { layout(it.width, it.height) {} } }
/** Into the empty lower edge of the row above. */
private fun Modifier.lifted(): Modifier = layout { measurable, room ->
    val inside = measurable.measure(room)
    val by = Sizes.changeTextLift.roundToPx()
    layout(inside.width, (inside.height - by).coerceAtLeast(0)) { inside.place(0, -by) }
}

/**
 * Once something is settled, by a tap or by itself, the next one stands in its place and may look the same. So after a tap, and after [what] is there has changed, the
 * buttons take none for so long that whoever taps has seen which one it is. What is there at first has moved nothing, and waits for nobody, unless it [isNew].
 */
@Composable
internal fun rememberOnceRead(what: Any?, isNew: Boolean = false, onAction: (MessageAction) -> Unit): (MessageAction) -> Unit {
    val act by rememberUpdatedState(onAction)
    val pressed = remember { mutableStateOf<Long?>(null) }
    val isFirst = remember { booleanArrayOf(true) }
    val began = remember(what) { if (isFirst[0] && !isNew) null.also { isFirst[0] = false } else SystemClock.uptimeMillis() }
    return { action ->
        val now = SystemClock.uptimeMillis()
        val last = pressed.value
        if ((last == null || now - last >= AFTER_A_TAP) && (began == null || now - began >= NEXT_IS_READ)) { pressed.value = now; act(action) }
    }
}
/** In milliseconds. */
private const val AFTER_A_TAP = 1000L
private const val NEXT_IS_READ = 500L
