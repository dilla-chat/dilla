package chat.dilla.components

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitHorizontalTouchSlopOrCancellation
import androidx.compose.foundation.gestures.awaitLongPressOrCancellation
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.InlineTextContent
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.runtime.Composable
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.findRootCoordinates
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.Placeholder
import androidx.compose.ui.text.PlaceholderVerticalAlign
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withAnnotation
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Motion
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.at
import chat.dilla.design.isolated
import chat.dilla.design.style
import chat.dilla.design.time
import chat.dilla.design.spokenName
import chat.dilla.design.plain
import chat.dilla.model.Emoji
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageActionKind
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageMark
import chat.dilla.model.MessageRow
import chat.dilla.model.Person
import chat.dilla.model.ReplyLine
import chat.dilla.model.Span
import kotlin.math.min
import kotlin.math.roundToInt
import kotlinx.coroutines.launch

/**
 * A message with what hangs on it. A long press opens its sheet and a swipe to the right answers it. To a reader the text is one stop,
 * with who wrote it and when, also where that is not drawn; its actions are the sheet's. Files, a preview, the reactions and the thread come after it.
 */
@Composable
fun MessageView(message: MessageRow, onAction: (MessageAction) -> Unit, modifier: Modifier = Modifier) {
    val large = Dilla.look.stacks
    val body = message.body
    if (body is MessageBody.Blocked && body.shown == null) {
        Box(modifier.fillMaxWidth().padding(horizontal = Sizes.marginRow, vertical = Sizes.rowPreviewGap)) { ShowBlocked("${message.author.name}, ${message.time} · ${Words.d2BlockedMessage()}") { onAction(MessageAction.ShowBlocked) } }
        return
    }
    val spans = (body as? MessageBody.Text ?: (body as? MessageBody.Blocked)?.shown)?.spans
    val aboutYou = !message.own && spans.orEmpty().any { it is Span.Mention && it.you }
    val gap = Sizes.messagePaddingBottom / 2
    val above = if (!message.startsGroup || spans == null) gap else if (large) Sizes.largestRowPadding else Sizes.messagePaddingTop + gap
    SwipeToReply(if (MessageActionKind.Reply in message.actions) ({ onAction(MessageAction.Do(MessageActionKind.Reply)) }) else null, modifier) {
        Column(
            Modifier.fillMaxWidth().then(if (aboutYou) Modifier.aboutYou() else Modifier).onLongPress(message.actions.isNotEmpty()) { onAction(MessageAction.OpenActions) }
                .padding(start = Sizes.marginRow, top = above, end = Sizes.marginRow, bottom = gap),
        ) {
            Written(message, spans, onAction)
            if (MessageMark.NotSent in message.marks) NotSent(message, onAction)
            if (message.files.isNotEmpty()) Attachments(message.files, onAction, Modifier.padding(top = Sizes.attachmentGap))
            if (message.preview != null) PreviewCard(message.preview, { onAction(MessageAction.OpenPreview) }, Modifier.padding(top = Sizes.attachmentGap))
            if (message.reactions.isNotEmpty()) Reactions(message.reactions, MessageActionKind.React in message.actions, onAction, silent = true)
            if (message.thread != null) ThreadChipView(message.thread, { onAction(MessageAction.OpenThread) }, silent = true)
        }
    }
}

/** The part that is one stop. */
@Composable
private fun Written(message: MessageRow, spans: List<Span>?, onAction: (MessageAction) -> Unit) {
    val touches = remember { MutableInteractionSource() }
    val openSheet = Words.s413MessageActions()
    val act by rememberUpdatedState(onAction)
    val opened = remember(spans) { mutableStateOf(emptySet<Int>()) }
    val reply = message.replyTo
    val answers = when (reply) { null -> null; is ReplyLine.To -> Words.s413ReplyToNameText(reply.author, reply.text); ReplyLine.Deleted -> Words.shellMessageReplyDeleted() }
    // What is drawn under the text is said with it. And whatever in a message can be tapped is one of its actions, after the sheet's, from the top down.
    val under = message.reactions.map { it.spoken() to it.tapped(MessageActionKind.React in message.actions) }
    val replies = message.thread?.spoken()
    val hidden = Words.d2HiddenTextTapToShow()
    val original = Words.shellMessageReplyJump()
    val inside: List<Pair<String, () -> Unit>> = buildList {
        fun leads(words: String, to: MessageAction) = add(words to { act(to) })
        if (reply is ReplyLine.To) leads(original, MessageAction.OpenOriginal)
        for ((at, span) in spans.orEmpty().withIndex()) {
            val to = span.leadsTo()
            if (to != null) leads(to.first, to.second) else if (span is Span.Spoiler && at !in opened.value) add(hidden to { opened.value += at })
        }
        for ((words, to) in under) leads(words, to)
        if (under.isNotEmpty() && MessageActionKind.React in message.actions) leads(Words.dEAMoreEmoji(), MessageAction.MoreEmoji)
        if (replies != null) leads(replies, MessageAction.OpenThread)
    }.distinctBy { it.first }
    val twins = message.actions.map { it.words(message.author.name) to MessageAction.Do(it) }
    val canAct = message.actions.isNotEmpty()
    val asButton = if (!canAct) Modifier else Modifier.onKeyEvent { event -> (event.key == Key.Enter && event.type == KeyEventType.KeyUp).also { if (it) act(MessageAction.OpenActions) } }
        .focusable(interactionSource = touches).indication(touches, Touch.raised(Sizes.radiusRow))
    Column(
        asButton.fillMaxWidth().semantics(mergeDescendants = true) {
            val opens = if (canAct) listOf(CustomAccessibilityAction(openSheet) { act(MessageAction.OpenActions); true }) else emptyList()
            customActions = opens + twins.map { (words, action) -> CustomAccessibilityAction(plain(words)) { act(action); true } } + inside.map { (words, tap) -> CustomAccessibilityAction(plain(words)) { tap(); true } }
        },
    ) {
        if (spans == null) {
            Quiet(if (message.body == MessageBody.Deleted) Words.shellMessageDeleted() else Words.shellMessageCannotRead())
            return@Column
        }
        if (reply != null) ReplyLineView(reply, original) { act(MessageAction.OpenOriginal) }
        if (message.startsGroup) Head(message)
        val shared = message.marks.firstNotNullOfOrNull { it as? MessageMark.SharedBy }?.let { Words.historySharedBy(it.name) }
        val state = when {
            MessageMark.Sending in message.marks -> Words.shellMessagePending()
            MessageMark.Waiting in message.marks -> Words.d2WaitingToSendNoConnection()
            else -> null
        }
        val before = listOfNotNull("${message.author.name}, ${message.time}", Words.voiceRoomYou().takeIf { message.own }, Words.d2BlockedMessage().takeIf { message.body is MessageBody.Blocked })
        val after = listOfNotNull(
            Words.shellMessageEdited().takeIf { MessageMark.Edited in message.marks }, Words.shellMessagePinned().takeIf { MessageMark.Pinned in message.marks }, shared, answers, state, Words.shellMessageFailed().takeIf { MessageMark.NotSent in message.marks },
        ) + under.map { it.first } + listOfNotNull(replies)
        val isOnItsWay = state != null || MessageMark.NotSent in message.marks
        Box(Modifier.padding(top = if (Dilla.look.stacks) Sizes.rowPreviewGap else if (message.startsGroup) Sizes.messagePaddingBottom else 0.dp)) {
            Said(before)
            MessageText(spans, onAction, opened = opened, color = if (isOnItsWay) Dilla.colors.textQuiet else Dilla.colors.textBody)
            Said(after)
        }
        if (state != null) DillaText(state, Type.extraSmall, Modifier.padding(top = Sizes.messageStateGap).unspoken(), Dilla.colors.textQuiet)
    }
}

/** What a reader hears at this place of the text, and nobody sees: it is drawn elsewhere, or not at all. */
@Composable
private fun BoxScope.Said(parts: List<String>) {
    if (parts.isNotEmpty()) Box(Modifier.matchParentSize().semantics { text = AnnotatedString(plain(parts.joinToString(" · "))) })
}

@Composable
private fun Head(message: MessageRow) {
    val large = Dilla.look.stacks
    val about = listOfNotNull(
        message.time, message.marks.firstNotNullOfOrNull { it as? MessageMark.SharedBy }?.let { Words.historySharedBy(isolated(it.name)) }, Words.voiceRoomYou().takeIf { message.own },
        Words.d2BlockedMessage().takeIf { message.body is MessageBody.Blocked }, Words.shellMessageEdited().takeIf { MessageMark.Edited in message.marks }, Words.shellMessagePinned().takeIf { MessageMark.Pinned in message.marks },
    ).joinToString(" · ")
    Row(horizontalArrangement = Arrangement.spacedBy(if (large) Sizes.dmRowGap else Sizes.messageAvatarGap), verticalAlignment = Alignment.CenterVertically) {
        Avatar(message.author, if (large) Sizes.avatarDmRow else Sizes.avatarMessage)
        val name: @Composable (Modifier) -> Unit = { DillaText(message.author.name, Type.interfaceLarge.copy(weight = BOLD), it.unspoken(), Colors.text, shorten = Shortening.Name, maxLines = 1) }
        val time: @Composable () -> Unit = { DillaText(about, Type.extraSmall, Modifier.unspoken(), Dilla.colors.textQuiet) }
        if (large) Column { name(Modifier); time() }
        else Row(horizontalArrangement = Arrangement.spacedBy(Sizes.messageAvatarGap), verticalAlignment = Alignment.CenterVertically) { name(Modifier.weight(1f, fill = false)); time() }
    }
}

/** What it answers, above it. */
@Composable
private fun ReplyLineView(reply: ReplyLine, name: String, onOpen: () -> Unit) = Row(
    Modifier.then(if (reply is ReplyLine.To) Modifier.clickable(null, Touch.raised(Sizes.radiusRow), role = Role.Button, onClick = onOpen).semantics { spokenName = name }.unspoken() else Modifier).padding(start = Sizes.textGapSmall, bottom = Sizes.messagePaddingBottom), Arrangement.spacedBy(Sizes.chipGap),
) {
    DillaText("↳", Type.`interface`, Modifier.unspoken(), Dilla.colors.decoration)
    when (reply) {
        is ReplyLine.To -> {
            DillaText(reply.author, Type.`interface`.copy(weight = SEMI_BOLD), Modifier.unspoken(), Colors.textStrong, shorten = Shortening.Name, maxLines = 1)
            DillaText(reply.text, Type.`interface`, Modifier.weight(1f, fill = false).unspoken(), Dilla.colors.textQuiet, shorten = Shortening.Preview, maxLines = 1)
        }
        ReplyLine.Deleted -> DillaText(Words.shellMessageReplyDeleted(), Type.`interface`, Modifier.unspoken(), Dilla.colors.textQuiet)
    }
}

/** Where another day begins in a conversation, and where what is new does. */
@Composable
fun DayLine(day: String, modifier: Modifier = Modifier) = SectionLine(day, modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.dayLinePaddingVertical).semantics(mergeDescendants = true) { heading() })
@Composable
fun NewMessagesLine(modifier: Modifier = Modifier) = SectionLine(Words.messagesNewDivider(), modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.dayLinePaddingVertical).semantics(mergeDescendants = true) { heading() }, accent = true)

/** For what is no text of anybody. */
@Composable
private fun Quiet(text: String) =
    BasicText(text, Modifier.padding(vertical = Sizes.messageStateGap), Type.`interface`.style(Dilla.colors.textQuiet).copy(fontStyle = FontStyle.Italic))

@Composable
private fun NotSent(message: MessageRow, onAction: (MessageAction) -> Unit) = FlowRow(Modifier.overlapping(Sizes.fieldPadding), itemVerticalAlignment = Alignment.CenterVertically) {
    DillaText(Words.shellMessageFailed(), Type.`interface`, Modifier.unspoken(), Colors.danger)
    val type = Type.`interface`
    if (MessageActionKind.Retry in message.actions) WordButton(Words.shellMessageRetry(), { onAction(MessageAction.Do(MessageActionKind.Retry)) }, type = type)
    if (MessageActionKind.Discard in message.actions) WordButton(Words.shellMessageDiscard(), { onAction(MessageAction.Do(MessageActionKind.Discard)) }, type = type, color = Colors.textStrong)
}

@Composable
private fun ShowBlocked(name: String, onShow: () -> Unit) {
    val blocked = Words.d2BlockedMessage()
    Box(
        Modifier.semantics(mergeDescendants = true) { spokenName = name; customActions = listOf(CustomAccessibilityAction(blocked) { onShow(); true }) }.heightIn(min = Sizes.touchTarget).dashed(DASH, Dilla.colors.controlEdge, Sizes.radiusButton).clickable(null, Touch.raised(Sizes.radiusButton), role = Role.Button, onClick = onShow)
            .padding(horizontal = Sizes.fieldPadding, vertical = Sizes.rowPreviewGap),
        Alignment.CenterStart,
    ) { DillaText(Words.h2H3ReportBlockedMessageShow(), Type.interfaceLarge, Modifier.unspoken(), Dilla.colors.textQuiet) }
}

/** The ground of a message that names this person, and with more contrast an edge. */
@Composable
private fun Modifier.aboutYou(): Modifier {
    val edge = if (Dilla.look.contrast) Sizes.mentionEdge else 0.dp
    return background(Colors.tintWarn).drawBehind { drawRect(Colors.warn, size = Size(edge.toPx(), size.height)) }
}

/** What people write. Links, channels and names in it can be tapped, and what is hidden shows after a tap. */
@Composable
fun MessageText(spans: List<Span>, onAction: (MessageAction) -> Unit, modifier: Modifier = Modifier, color: Color = Dilla.colors.textBody, opened: MutableState<Set<Int>> = remember(spans) { mutableStateOf(emptySet()) }) {
    var shown by opened
    val act by rememberUpdatedState(onAction)
    val hidden = Words.d2HiddenTextTapToShow()
    val (accent, contrast) = Dilla.colors.accentSign to Dilla.look.contrast
    val line = Dilla.lengths.mentionUnderline
    // To draw, each piece of somebody stands in an isolate, so that none turns what is beside it. A reader gets the same without the signs.
    fun written(piece: (String) -> String) = buildAnnotatedString {
        fun leads(to: Lead, words: String, ink: Color, underlined: Boolean, ground: Ground?, tapped: () -> Unit) {
            val look = TextLinkStyles(SpanStyle(ink, textDecoration = if (underlined && contrast) TextDecoration.Underline else null), focusedStyle = SpanStyle(background = Colors.tintAccent))
            val at = pushLink(LinkAnnotation.Clickable(to.name, look) { tapped() })
            if (ground != null) withAnnotation(ground.name, ground.name) { append(piece(words)) } else append(piece(words))
            pop(at)
        }
        for ((at, span) in spans.withIndex()) when (span) {
            is Span.Plain -> append(plain(span.text))
            // Your own name leads nowhere: you know who you are.
            is Span.Mention -> if (span.you) withAnnotation(Ground.You.name, Ground.You.name) { withStyle(SpanStyle(Colors.warn)) { append(piece("@${span.name}")) } } else leads(Lead.Person, "@${span.name}", accent, false, Ground.Someone) { act(MessageAction.OpenPerson(span.name)) }
            is Span.ChannelLink -> leads(Lead.Channel, "#${span.name}", accent, false, null) { act(MessageAction.OpenChannel(span.name)) }
            is Span.Link -> leads(Lead.Link, span.to.shown, accent, true, null) { act(MessageAction.OpenLink(span.to)) }
            is Span.Spoiler -> if (at in shown) withAnnotation(Ground.Shown.name, Ground.Shown.name) { append(piece(span.text)) } else leads(Lead.Hidden, hidden, Colors.controlEdge, false, Ground.Hidden) { shown += at }
            is Span.Code -> withAnnotation(Ground.Shown.name, Ground.Shown.name) { withStyle(SpanStyle(Colors.text)) { append(piece(span.text)) } }
            is Span.Emoji -> appendInlineContent("$at", plain(span.name).ifEmpty { " " })
        }
    }
    val text = remember(spans, shown, accent, contrast, hidden) { written(::isolated) }
    val said = remember(spans, shown, accent, contrast, hidden) { written(::plain) }
    val emoji = spans.withIndex().filter { it.value is Span.Emoji }.associate { (at, span) ->
        "$at" to InlineTextContent(Placeholder(EMOJI.em, EMOJI.em, PlaceholderVerticalAlign.Center)) { Dilla.pictures.Picture((span as Span.Emoji).picture, Modifier.fillMaxSize()) }
    }
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    BasicText(text, modifier.semantics { this.text = said }.drawBehind { layout?.let { drawGrounds(it, line.toPx()) } }, Type.body.style(color), onTextLayout = { layout = it }, inlineContent = emoji)
}
/** One of the server's own is a little higher than the letters around it. */
private const val EMOJI = 1.4f

/** What a tap on a piece of a text does, with the words it is on. */
private fun Span.leadsTo(): Pair<String, MessageAction>? = when (this) {
    is Span.Mention -> if (you) null else "@$name" to MessageAction.OpenPerson(name)
    is Span.ChannelLink -> "#$name" to MessageAction.OpenChannel(name)
    is Span.Link -> to.shown to MessageAction.OpenLink(to)
    is Span.Plain, is Span.Spoiler, is Span.Code, is Span.Emoji -> null
}
/** What a tap in a text leads to. */
private enum class Lead { Person, Channel, Link, Hidden }
/** What lies behind a piece of a text. */
private enum class Ground(val color: Color) { You(Colors.tintMention), Someone(Colors.tintAccent), Hidden(Colors.controlEdge), Shown(Colors.surfaceHigh) }

/** Behind each piece, on every line that it is on. [line]: under a name, with more contrast. */
private fun DrawScope.drawGrounds(layout: TextLayoutResult, line: Float) {
    for (ground in Ground.entries) for (piece in layout.layoutInput.text.getStringAnnotations(ground.name, 0, layout.layoutInput.text.length)) {
        for (row in layout.getLineForOffset(piece.start)..layout.getLineForOffset(piece.end - 1)) {
            val (from, to) = maxOf(piece.start, layout.getLineStart(row)) to minOf(piece.end, layout.getLineEnd(row, visibleEnd = true)) - 1
            if (to < from) continue
            val (one, other) = layout.getBoundingBox(from) to layout.getBoundingBox(to)
            val (side, above) = Sizes.mentionPadding.toPx() to Sizes.textGapSmall.toPx()
            val place = Rect(minOf(one.left, other.left) - side, layout.getLineTop(row) + above, maxOf(one.right, other.right) + side, layout.getLineBottom(row) - above)
            drawRoundRect(ground.color, place.topLeft, place.size, CornerRadius(Sizes.radiusTag.toPx()))
            if (line > 0f && (ground == Ground.You || ground == Ground.Someone)) drawRect(if (ground == Ground.You) Colors.warn else Colors.accent, Offset(place.left, place.bottom - line), Size(place.width, line))
        }
    }
}

/** A press that stays. Nothing tells a reader of it here: what it opens is among the actions of the text. */
@Composable
private fun Modifier.onLongPress(enabled: Boolean, open: () -> Unit): Modifier {
    val act by rememberUpdatedState(open)
    val feel = LocalHapticFeedback.current
    // no role: it is no button, and a reader has the same as an action.
    return if (!enabled) this else pointerInput(Unit) {
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false)
            if (awaitLongPressOrCancellation(down.id) == null) return@awaitEachGesture
            feel.performHapticFeedback(HapticFeedbackType.LongPress)
            act()
            // The finger goes up over a link or a button, which is not what it came for.
            do { val event = awaitPointerEvent(PointerEventPass.Initial).also { it.changes.forEach { change -> change.consume() } } } while (event.changes.any { it.pressed })
        }
    }
}

/** The message follows the finger to the right and snaps back. Let go far enough, it is answered. From the edges of the screen the phone goes back instead. */
@Composable
private fun SwipeToReply(onReply: (() -> Unit)?, modifier: Modifier, content: @Composable () -> Unit) {
    if (onReply == null) return Box(modifier) { content() }
    val reply by rememberUpdatedState(onReply)
    val scope = rememberCoroutineScope()
    val moved = remember { Animatable(0f) }
    val back = Dilla.tween<Float>(Motion.swipeToReplyBack)
    val place = remember { arrayOfNulls<LayoutCoordinates>(1) }
    Box(
        // no role: a reader answers by the action of the text.
        modifier.onPlaced { place[0] = it }.pointerInput(Unit) {
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false)
                val here = place[0]?.takeIf { it.isAttached } ?: return@awaitEachGesture
                val (x, width) = here.localToRoot(down.position).x to here.findRootCoordinates().size.width
                if (x < Sizes.backSwipeEdge.toPx() || width - x < Sizes.backSwipeEdge.toPx()) return@awaitEachGesture
                val most = size.width * REPLY
                var at = 0f
                val start = awaitHorizontalTouchSlopOrCancellation(down.id) { change, over ->
                    if (over > 0f) {
                        change.consume()
                        at = over
                    }
                } ?: return@awaitEachGesture
                val isDone = horizontalDrag(start.id) { change ->
                    at = (at + change.positionChange().x).coerceIn(0f, most)
                    change.consume()
                    scope.launch { moved.snapTo(at) }
                }
                if (isDone && at >= most) reply()
                scope.launch { moved.animateTo(0f, back) }
            }
        },
    ) {
        if (moved.value > 0f) Row(Modifier.matchParentSize().padding(start = Sizes.marginForm).unspoken(), Arrangement.spacedBy(Sizes.fieldGap), Alignment.CenterVertically) {
            Sign(Icons.reply, Sizes.rowSign, Dilla.colors.accentSign)
            DillaText(Words.shellMessageReply(), Type.`interface`, Modifier.unspoken(), Dilla.colors.accentSign)
        }
        Box(Modifier.offset { IntOffset(moved.value.roundToInt(), 0) }.background(if (moved.value > 0f) Colors.ground else Color.Transparent)) { content() }
    }
}
/** How much of the width makes way for the word: 84 of 390, as drawn. */
private const val REPLY = 0.215f

/** [name]: who wrote it. */
@Composable
fun MessageActionKind.words(name: String): String = when (this) {
    MessageActionKind.React -> Words.shellMessageReact()
    MessageActionKind.Reply -> Words.shellMessageReply()
    MessageActionKind.ReplyInThread -> Words.threadComposer()
    MessageActionKind.CopyText -> Words.messagesMenuCopyText()
    MessageActionKind.MarkUnread -> Words.shellMessageMarkUnread()
    MessageActionKind.Pin -> Words.shellMessagePin()
    MessageActionKind.Edit -> Words.shellMessageEdit()
    MessageActionKind.Retry -> Words.shellMessageRetry()
    MessageActionKind.Discard -> Words.dDiscard()
    MessageActionKind.Delete -> Words.shellDeleteConfirm()
    MessageActionKind.Report -> Words.dEAReportThisMessage()
    MessageActionKind.Block -> Words.dEABlockName(name)
}
private val DANGEROUS = setOf(MessageActionKind.Discard, MessageActionKind.Delete, MessageActionKind.Report, MessageActionKind.Block)

/** Everything that can be done with a message, with the [recent] five emoji first. */
@Composable
fun MessageSheet(message: MessageRow, recent: List<Emoji>, onAction: (MessageAction) -> Unit, onClose: () -> Unit) = ActionSheet(
    Words.s413MessageActions(),
    message.actions.filter { it != MessageActionKind.React }.map { kind -> SheetAction(kind.words(isolated(message.author.name)), danger = kind in DANGEROUS) { onAction(MessageAction.Do(kind)) } },
    onClose,
    above = if (MessageActionKind.React !in message.actions) null else ({
        Row(Modifier.fillMaxWidth().padding(start = Sizes.sheetRowPadding, end = Sizes.sheetRowPadding, bottom = Sizes.messagePaddingTop), Arrangement.SpaceBetween) {
            for (emoji in recent.take(RECENT)) SignButton(Words.dEAReactWithEmoji(emoji.name), { onAction(MessageAction.React(emoji)) }) {
                Box(Modifier.size(Sizes.callBarDisc).background(Colors.surfaceHigh, CircleShape), Alignment.Center) { EmojiView(emoji, Type.large) }
            }
            SignButton(Words.dEAMoreEmoji(), { onAction(MessageAction.MoreEmoji) }) {
                Box(Modifier.size(Sizes.callBarDisc).dashed(DASH, Dilla.colors.controlEdge, Sizes.callBarDisc / 2), Alignment.Center) { DillaText("+", Type.large.copy(weight = Type.body.weight), Modifier.unspoken(), Colors.textStrong) }
            }
        }
    }),
)
private const val RECENT = 5
