package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.TypeToken
import chat.dilla.design.Words
import chat.dilla.design.at
import chat.dilla.design.spokenName
import chat.dilla.model.Emoji
import chat.dilla.model.Mark
import chat.dilla.model.MessageAction
import chat.dilla.model.Reaction
import chat.dilla.model.ThreadChip
import java.util.Locale
import kotlin.math.min

/** An emoji in the size of a [type]. It is silent: what it stands for is said by what is around it. */
@Composable
internal fun EmojiView(emoji: Emoji, type: TypeToken, modifier: Modifier = Modifier) = when (emoji) {
    is Emoji.Sign -> DillaText(emoji.text, type, modifier.unspoken(), Colors.text)
    is Emoji.Own -> Box(modifier.size(type.at(Dilla.look.textFactor).line.dp)) { Dilla.pictures.Picture(emoji.picture, Modifier.fillMaxSize(), whole = false) }
}

/**
 * Under a message: who thinks what of it. A tap adds this person or takes them out, a long press tells who it was. [canReact]: with a "+" at the end.
 * [silent]: under a message, whose one stop says them and has their taps among its actions. [all]: also those that have no room at first.
 * [onDown]: a finger is on one of them, whose long press is not the message's.
 */
@Composable
fun Reactions(reactions: List<Reaction>, canReact: Boolean, onAction: (MessageAction) -> Unit, modifier: Modifier = Modifier, silent: Boolean = false, all: Boolean = false, onDown: () -> Unit = {}) {
    val shown = reactions.shown(all)
    FlowRow(modifier, Arrangement.spacedBy(Sizes.chipRowGap)) {
        for (reaction in shown) ReactionChip(reaction, silent, { onAction(reaction.tapped(canReact)) }, onDown) { onAction(MessageAction.WhoReacted(reaction.emoji)) }
        val more = reactions.size - shown.size
        if (more > 0) DashedChip(Words.d4NMore(more), Words.d4N(more), silent) { onAction(MessageAction.ShowReactions) }
        if (canReact) DashedChip(Words.dEAMoreEmoji(), "+", silent) { onAction(MessageAction.MoreEmoji) }
    }
}
private fun List<Reaction>.shown(all: Boolean) = if (all) this else take(Sizes.reactionsShown)
/** What a reader hears of them, and what can be pressed there: as many as are drawn. */
@Composable
internal fun List<Reaction>.spoken(all: Boolean): List<String> = shown(all).map { it.spoken() } + listOfNotNull((size - shown(all).size).takeIf { it > 0 }?.let { Words.d4NMore(it) })
@Composable
internal fun List<Reaction>.parts(canReact: Boolean, all: Boolean): List<Part> = shown(all).map { Part(it.spoken(), it.tapped(canReact)) } +
    listOfNotNull((size - shown(all).size).takeIf { it > 0 }?.let { Part(Words.d4NMore(it), MessageAction.ShowReactions) }, if (canReact && isNotEmpty()) Part(Words.dEAMoreEmoji(), MessageAction.MoreEmoji) else null)
private fun Reaction.tapped(canReact: Boolean): MessageAction = if (canReact) MessageAction.React(emoji) else MessageAction.WhoReacted(emoji)
@Composable
internal fun Reaction.spoken(): String {
    val called = emoji.name.replaceFirstChar { it.uppercase(Locale.ROOT) }
    return if (yours) Words.dAChannelEmojiNReactionsIncludingYours(called, count) else Words.dAChannelEmojiNReactions(called, count)
}
@Composable
internal fun ThreadChip.spoken(): String = listOfNotNull(Words.threadSummaryOther(replies), Words.threadSummaryLast(last), if (unread > 0) Mark.New(unread).spoken() else null).joinToString(" · ")
/** For a part that is said and done by the one stop of what is around it. */
internal fun Modifier.silentIf(silent: Boolean) = if (silent) unspoken() else this

@Composable
private fun ReactionChip(reaction: Reaction, silent: Boolean, onTap: () -> Unit, onDown: () -> Unit, onHold: () -> Unit) {
    val down by rememberUpdatedState(onDown)
    val whoReacted = Words.d4WhoReacted()
    val name = reaction.spoken()
    val shape = RoundedCornerShape(Sizes.chip)
    // no role: it only tells the message whose finger it is.
    val tells = Modifier.pointerInput(Unit) { awaitEachGesture { awaitFirstDown(requireUnconsumed = false); down() } }
    Box(Modifier.sizeIn(minWidth = Sizes.touchTarget, minHeight = Sizes.touchTarget).then(tells).combinedClickable(null, Touch.raised(Sizes.chip / 2), role = Role.Button, onLongClickLabel = whoReacted, onLongClick = onHold, onClick = onTap).semantics { spokenName = name }.silentIf(silent), Alignment.Center) {
        Row(
            Modifier.heightIn(min = Sizes.chip).background(if (reaction.yours) Colors.tintAccent else Colors.surface, shape).border(1.dp, if (reaction.yours) Colors.accent else Dilla.colors.cardEdge, shape).padding(horizontal = Sizes.chipPadding),
            Arrangement.spacedBy(Sizes.chipGap), Alignment.CenterVertically,
        ) {
            EmojiView(reaction.emoji, Type.`interface`)
            DillaText("${reaction.count}", Type.`interface`.copy(weight = BOLD), Modifier.unspoken(), Colors.text)
        }
    }
}

@Composable
private fun DashedChip(name: String, sign: String, silent: Boolean, onClick: () -> Unit) =
    Box(Modifier.sizeIn(minWidth = Sizes.touchTarget, minHeight = Sizes.touchTarget).clickable(null, Touch.raised(Sizes.chip / 2), role = Role.Button, onClick = onClick).semantics { spokenName = name }.silentIf(silent), Alignment.CenterStart) {
        Box(Modifier.sizeIn(minWidth = Sizes.chip, minHeight = Sizes.chip).dashed(DASH, Dilla.colors.controlEdge, Sizes.chip / 2).padding(horizontal = if (sign.length > 1) Sizes.chipPadding else 0.dp), Alignment.Center) {
            DillaText(sign, Type.`interface`, Modifier.unspoken(), Colors.textStrong)
        }
    }

/** How much was answered in the thread of a message, and when last. It opens the thread. [silent]: as with [Reactions]. */
@Composable
fun ThreadChipView(thread: ThreadChip, onOpen: () -> Unit, modifier: Modifier = Modifier, silent: Boolean = false) {
    val name = thread.spoken()
    val isNew = thread.unread > 0
    Box(modifier.heightIn(min = Sizes.touchTarget).clickable(null, Touch.raised(Sizes.radiusRow), role = Role.Button, onClick = onOpen).semantics { spokenName = name }.silentIf(silent), Alignment.CenterStart) {
        FlowRow(
            Modifier.heightIn(min = Sizes.threadChip).background(Colors.surface, RoundedCornerShape(Sizes.radiusRow)).border(1.dp, if (isNew) Colors.accent else Dilla.colors.controlEdge, RoundedCornerShape(Sizes.radiusRow))
                .padding(start = Sizes.threadChipPadding, top = Sizes.fieldGap, end = if (isNew && !Dilla.look.stacks) Sizes.chipGap else Sizes.threadChipPadding, bottom = Sizes.fieldGap),
            Arrangement.spacedBy(Sizes.chipGap), itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            DillaText(Words.threadSummaryOther(thread.replies), Type.`interface`.copy(weight = BOLD), Modifier.unspoken(), Dilla.colors.accentSign)
            DillaText("·", Type.`interface`, Modifier.unspoken(), Dilla.colors.textQuiet)
            DillaText(Words.threadSummaryLast(thread.last), Type.`interface`, Modifier.unspoken(), Dilla.colors.textQuiet)
            if (isNew) MarkChip(Mark.New(thread.unread), if (Dilla.look.stacks) Modifier else Modifier.padding(start = Sizes.rowPreviewGap))
        }
    }
}
