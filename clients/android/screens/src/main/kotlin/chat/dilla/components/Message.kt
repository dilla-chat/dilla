package chat.dilla.components

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.awaitEachGesture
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
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.InlineTextContent
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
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
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.Placeholder
import androidx.compose.ui.text.PlaceholderVerticalAlign
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withAnnotation
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.roundToIntRect
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Motion
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.railFolds
import chat.dilla.design.stepped
import chat.dilla.design.Type
import chat.dilla.design.Fonts
import chat.dilla.design.TypeToken
import chat.dilla.design.TypeFamily
import chat.dilla.design.Words
import chat.dilla.design.at
import chat.dilla.design.isolated
import chat.dilla.design.plain
import chat.dilla.design.spokenName
import chat.dilla.design.style
import chat.dilla.design.time
import chat.dilla.design.written
import chat.dilla.model.ChangeStep
import chat.dilla.model.Emoji
import chat.dilla.model.Enclosed
import chat.dilla.model.Excerpt
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageActionKind
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageMark
import chat.dilla.model.MessageRow
import chat.dilla.model.Person
import chat.dilla.model.ReplyLine
import chat.dilla.model.Span
import chat.dilla.model.openedOf
import chat.dilla.model.excerpt
import chat.dilla.model.holds
import chat.dilla.model.isUnknown
import kotlin.math.min
import kotlin.math.roundToInt
import kotlinx.coroutines.launch

/** Something in a message that can be pressed: what it is called, and what a tap on it does. */
internal class Part(val words: String, val tap: MessageAction)

/**
 * A message with what hangs on it. A long press opens its sheet and a swipe to the right answers it. To a reader all of it is one stop,
 * with who wrote it and when, also where that is not drawn; its actions are the sheet's, and then its parts. Where there are too many of
 * those (Sizes.messagePartsAsActions), each part is a stop of its own after the message's instead, in the order in which it is drawn.
 * [swiped]: as if a finger held it, for a picture of that.
 */
@Composable
fun MessageView(message: MessageRow, onAction: (MessageAction) -> Unit, modifier: Modifier = Modifier, swiped: Boolean = false) {
    val large = Dilla.look.stacks
    val body = message.body
    if (body is MessageBody.Blocked && body.shown == null) {
        Box(modifier.fillMaxWidth().padding(horizontal = Sizes.marginRow, vertical = Sizes.rowPreviewGap)) { ShowBlocked { onAction(MessageAction.ShowBlocked) } }
        return
    }
    val spans = (body as? MessageBody.Text ?: (body as? MessageBody.Blocked)?.shown)?.spans
    val aboutYou = !message.own && spans.orEmpty().any { it is Span.Mention && it.you }
    // Round 5: one line of the body above a group, a quarter of it between two messages of one group.
    val above = if (message.startsGroup) betweenGroups()
    else stepped(Sizes.messageWithinGroup, Sizes.messageWithinGroupSmallest, Sizes.messageWithinGroupLarge)
    val folds = Dilla.look.railFolds
    val rail = stepped(Sizes.railAvatar, Sizes.railAvatarSmallest, Sizes.railAvatarLarge)
    val railGap = stepped(Sizes.railGap, Sizes.railGapSmallest, Sizes.railGapLarge)
    val canReact = MessageActionKind.React in message.actions
    val parts = message.parts(spans, canReact)
    val isOne = parts.size <= Sizes.messagePartsAsActions
    val held = remember { Held() }
    SwipeToReply(if (MessageActionKind.Reply in message.actions) ({ onAction(MessageAction.Do(MessageActionKind.Reply)) }) else null, modifier, swiped) {
        Row(
            Modifier.fillMaxWidth().then(if (aboutYou) Modifier.aboutYou() else Modifier).onLongPress(message.actions.isNotEmpty(), held) { onAction(MessageAction.OpenActions) }
                .then(if (isOne) Modifier else Modifier.semantics { isTraversalGroup = true }).padding(start = Sizes.listSide, top = above, end = Sizes.listSide),
        ) {
            // The rail: the author's avatar at the top of a group, your own sign "›" on your own; nothing ever starts under it. From the
            // first accessibility size the avatar goes into the name's line, and the body takes the whole width.
            if (!folds) Box(Modifier.width(rail + railGap)) { if (message.startsGroup && spans != null) RailMark(message, rail) }
        Column(Modifier.weight(1f)) {
            Written(message, spans, parts.takeIf { isOne }, onAction)
            if (MessageMark.NotSent in message.marks) {
                val (retry, discard) = listOf(MessageActionKind.Retry, MessageActionKind.Discard).map { kind -> MessageAction.Do(kind).takeIf { kind in message.actions } }
                Failed(Words.shellMessageFailed(), retry, discard, onAction)
            }
            if (message.files.isNotEmpty()) Attachments(message.files, onAction, Modifier.padding(top = Sizes.attachmentGap), silent = isOne)
            if (message.preview != null) PreviewCard(message.preview, { onAction(MessageAction.OpenPreview) }, Modifier.padding(top = Sizes.attachmentGap), silent = isOne)
            if (message.reactions.isNotEmpty()) Reactions(message.reactions, canReact, onAction, silent = isOne, all = message.opened.reactions, onDown = { held.byPart = true })
            if (message.thread != null) ThreadChipView(message.thread, { onAction(MessageAction.OpenThread) }, silent = isOne)
            Changes(message.shownChanges, onAction)
        }
        }
    }
}

/** What stands in the rail at the top of a group: the author's avatar, or on your own messages the sign "›" in the accent, centred where the avatar would be. */
@Composable
private fun RailMark(message: MessageRow, size: Dp) {
    if (!message.own) return Avatar(message.author, size)
    val height = stepped(Sizes.ownSignHeight, Sizes.ownSignHeightSmallest, Sizes.ownSignHeightLarge)
    Box(Modifier.width(size).heightIn(min = height), Alignment.Center) { DillaText("›", Type.ownSign, Modifier.unspoken(), Dilla.colors.accentSign) }
}

/** Whether the finger that is down is on a part with a long press of its own. */
private class Held { var byPart = false }

/** All that can be pressed in it, from the top down. What leads to the same is one. */
@Composable
private fun MessageRow.parts(spans: List<Span>?, canReact: Boolean): List<Part> {
    val (hidden, original) = Words.d2HiddenTextTapToShow() to Words.shellMessageReplyJump()
    val above = if (replyTo is ReplyLine.To && spans != null) listOf(Part(original, MessageAction.OpenOriginal)) else emptyList()
    val shown = spans.orEmpty().openedOf(opened.hidden)
    val inText = spans.orEmpty().mapIndexedNotNull { at, span ->
        when (span) {
            is Span.Mention -> if (span.you) null else Part("@${span.name}", MessageAction.OpenPerson(span.id))
            is Span.ChannelLink -> Part("#${span.name}", MessageAction.OpenChannel(span.id))
            // Named as it is drawn: a long address shortened, a worded link by its words.
            is Span.Link -> Part(span.shown ?: span.to.shown, MessageAction.OpenLink(span.to))
            is Span.Spoiler -> if (at in shown) null else Part(hidden, MessageAction.ShowHidden(at))
            is Span.Plain, is Span.Code, is Span.Emoji, is Span.Styled, is Span.Muted -> null
        }
    }
    val below = files.parts() + listOfNotNull(preview?.let { Part(it.spoken(), MessageAction.OpenPreview) }) + reactions.parts(canReact, opened.reactions)
    return (above + inText + below + listOfNotNull(thread?.let { Part(it.spoken(), MessageAction.OpenThread) })).distinctBy { it.tap }
}

/** The part that is one stop. [parts]: what is said and done here for all of the message; null where each part does that itself. */
@Composable
private fun Written(message: MessageRow, spans: List<Span>?, parts: List<Part>?, onAction: (MessageAction) -> Unit) {
    val touches = remember { MutableInteractionSource() }
    val openSheet = Words.s413MessageActions()
    val whoReacted = Words.d4WhoReacted()
    val act by rememberUpdatedState(onAction)
    val reply = message.replyTo
    val answers = when (reply) {
        null -> null
        is ReplyLine.To -> if (reply.excerpt == Excerpt.Blocked) Words.d2OriginalFromBlocked() else Words.s413ReplyToNameText(reply.named(), reply.excerpt.words())
        ReplyLine.Deleted -> Words.shellMessageReplyDeleted()
        ReplyLine.Missing -> Words.shellMessageReplyMissing()
    }
    val hanging = if (parts == null) emptyList() else message.files.spoken() + listOfNotNull(message.preview?.spoken()) + message.reactions.spoken(message.opened.reactions) + listOfNotNull(message.thread?.spoken())
    val canAct = message.actions.isNotEmpty()
    val failed = message.shownChanges.filter { it.step == ChangeStep.Failed }
    val actions = buildList {
        if (canAct) add(Part(openSheet, MessageAction.OpenActions))
        for (kind in message.actions) add(Part(kind.words(message.author.name), MessageAction.Do(kind)))
        for (change in failed.take(MOST_CHANGES)) {
            val name = change.name(spoken = true)
            for (action in change.actions()) add(Part(when (action) {
                is MessageAction.RetryChange -> Words.d2ChangeRowRetryChange(name)
                is MessageAction.CopyChange -> Words.d2ChangeRowCopyTheUnsavedText()
                else -> Words.d2ChangeRowDiscardChange(name)
            }, action))
        }
        // The thread stands below the reactions.
        val (last, others) = parts.orEmpty().partition { it.tap == MessageAction.OpenThread }
        addAll(others)
        if (message.reactions.isNotEmpty()) add(Part(whoReacted, MessageAction.WhoReacted(null)))
        addAll(last)
    }
    val asButton = if (!canAct) Modifier else Modifier.onKeyEvent { event -> (event.key == Key.Enter && event.type == KeyEventType.KeyUp).also { if (it) act(MessageAction.OpenActions) } }
        .focusable(interactionSource = touches).indication(touches, Touch.raised(Sizes.radiusRow))
    Column(
        asButton.fillMaxWidth().semantics(mergeDescendants = true) {
            if (parts == null) traversalIndex = -1f
            customActions = actions.map { part -> CustomAccessibilityAction(plain(part.words)) { act(part.tap); true } }
        },
    ) {
        val state = when {
            MessageMark.Sending in message.marks -> Words.shellMessagePending()
            MessageMark.Waiting in message.marks -> Words.d2WaitingToSendNoConnection()
            else -> null
        }
        val stateLine = @Composable { if (state != null) DillaText(state, Type.extraSmall, Modifier.padding(top = Sizes.messageStateGap).unspoken(), Dilla.colors.textQuiet) }
        val notSaved = if (failed.isEmpty()) null else Words.d2ChangeRowNChangesNotSaved(failed.size)
        if (spans == null) {
            Box {
                val body = message.body
                RemovedWords(if (body is MessageBody.Deleted) removedWords(body.isChecked) else Words.shellMessageCannotRead())
                Said(listOfNotNull(state, notSaved))
            }
            stateLine()
            return@Column
        }
        if (message.startsGroup) Head(message)
        if (reply != null) ReplyLineView(reply, silent = parts != null) { act(MessageAction.OpenOriginal) }
        val shared = message.marks.firstNotNullOfOrNull { it as? MessageMark.SharedBy }?.let { Words.historySharedBy(it.name) }
        val before = listOfNotNull(listOfNotNull(message.author.name, Tag.Bot.spoken().takeIf { message.author.isBot }, message.time).joinToString(), Words.voiceRoomYou().takeIf { message.own }, Words.shellMessageReplyBlocked().takeIf { message.body is MessageBody.Blocked })
        val after = listOfNotNull(
            Words.shellMessageEdited().takeIf { MessageMark.Edited in message.marks }, Words.shellMessagePinned().takeIf { MessageMark.Pinned in message.marks }, Words.archiveLabel().takeIf { MessageMark.FromArchive in message.marks }, shared, Words.h2H3ReportYouReportedThisMessage().takeIf { MessageMark.Reported in message.marks }, answers, state, Words.shellMessageFailed().takeIf { MessageMark.NotSent in message.marks },
        ) + hanging + listOfNotNull(notSaved)
        val isOnItsWay = message.marks.any { it == MessageMark.Sending || it == MessageMark.Waiting || it == MessageMark.NotSent }
        Box(Modifier.padding(top = if (message.startsGroup && reply == null) stepped(Sizes.messageNameBody, Sizes.messageNameBodySmallest, Sizes.messageNameBodyLarge) else 0.dp)) {
            Said(before)
            if (message.isUnknown) RemovedWords(Words.g1SomethingThisAppCannotShow())
            else {
                val ink = if (isOnItsWay) Dilla.colors.textQuiet else Dilla.colors.textBody
                val blocks = ((message.body as? MessageBody.Blocked)?.shown ?: message.body as? MessageBody.Text)?.blocks
                val shown = spans.orEmpty().openedOf(message.opened.hidden)
                if (blocks != null) MessageBlocks(blocks, onAction, ink, shown, parts != null)
                else MessageText(spans, onAction, color = ink, opened = shown, isOne = parts != null)
            }
            Said(after)
        }
        stateLine()
    }
}

/** What a reader hears at this place of the text, and nobody sees: it is drawn elsewhere, or not at all. */
@Composable
internal fun BoxScope.Said(parts: List<String>) {
    if (parts.isNotEmpty()) Box(Modifier.matchParentSize().semantics { text = AnnotatedString(plain(parts.joinToString(" · "))) })
}

@Composable
private fun Head(message: MessageRow) {
    val large = Dilla.look.stacks
    // Round 5: "· you" after the time is gone, and "Shared by" stands under the group.
    val about = listOfNotNull(
        message.time, Words.shellMessageReplyBlocked().takeIf { message.body is MessageBody.Blocked }, Words.shellMessageEdited().takeIf { MessageMark.Edited in message.marks },
        Words.shellMessagePinned().takeIf { MessageMark.Pinned in message.marks }, Words.h2H3ReportYouReportedThisMessage().takeIf { MessageMark.Reported in message.marks },
    ).joinToString(" · ")
    val gap = stepped(Sizes.messageNameTime, Sizes.messageNameTimeSmallest, Sizes.messageNameTimeLarge)
    // Above the large text the avatar stands in the name's line: its top the top of that line, as in the rail (rail-avatar).
    val folds = Dilla.look.railFolds
    Row(horizontalArrangement = Arrangement.spacedBy(gap), verticalAlignment = if (folds) Alignment.Top else Alignment.CenterVertically) {
        if (folds) RailMark(message, stepped(Sizes.railAvatar, Sizes.railAvatarSmallest, Sizes.railAvatarLarge))
        val name: @Composable (Modifier) -> Unit = {
            if (message.own) DillaText(Words.d2OwnYou(), Type.ownName, it.unspoken(), Dilla.colors.accentSign, maxLines = 1)
            else DillaText(message.author.name, Type.authorName, it.unspoken(), Colors.text, shorten = Shortening.Name, maxLines = 1)
        }
        val time: @Composable () -> Unit = { DillaText(about, Type.time, Modifier.unspoken(), Dilla.colors.textQuiet) }
        val named: @Composable (Modifier) -> Unit = {
            Row(it, Arrangement.spacedBy(Sizes.chipGap), Alignment.CenterVertically) {
                name(Modifier.weight(1f, fill = false))
                if (message.author.isBot) TagView(Tag.Bot, silent = true)
            }
        }
        if (large) Column { named(Modifier); time() }
        else Row(horizontalArrangement = Arrangement.spacedBy(gap), verticalAlignment = Alignment.Bottom) { named(Modifier.weight(1f, fill = false)); time() }
    }
}

/** Who wrote what is quoted: "You" for this person's own. */
@Composable
internal fun ReplyLine.To.named(): String = if (mine) Words.d2OwnYou() else author

/** What it answers, above it. A tap leads there; a blocked person is not named. */
@Composable
private fun ReplyLineView(reply: ReplyLine, silent: Boolean, onOpen: () -> Unit) {
    val name = Words.shellMessageReplyJump()
    val leads = if (reply !is ReplyLine.To) Modifier else Modifier.clickable(null, Touch.raised(Sizes.radiusRow), role = Role.Button, onClick = onOpen).semantics { spokenName = name }.silentIf(silent)
    val (top, bottom) = stepped(Sizes.quoteAbove, Sizes.quoteAboveSmallest, Sizes.quoteAboveLarge) to stepped(Sizes.quoteBelow, Sizes.quoteBelowSmallest, Sizes.quoteBelowLarge)
    Row(leads.padding(top = top, bottom = bottom).height(IntrinsicSize.Min), Arrangement.spacedBy(Sizes.quoteBarGap), Alignment.CenterVertically) {
        Box(Modifier.width(Sizes.quoteBar).fillMaxHeight().background(Dilla.colors.controlEdge))
        if (reply is ReplyLine.To && reply.excerpt != Excerpt.Blocked) {
            // Your own message is quoted as "You", in the accent as on your own messages.
            DillaText(reply.named(), Type.quoteName, Modifier.unspoken(), if (reply.mine) Dilla.colors.accentSign else Dilla.colors.textQuiet, shorten = Shortening.Name, maxLines = 1)
            DillaText(reply.excerpt.words(), Type.quoteText, Modifier.weight(1f, fill = false).unspoken(), Dilla.colors.textQuiet, shorten = Shortening.Preview, maxLines = 1)
        } else DillaText(when (reply) { is ReplyLine.To -> Words.d2OriginalFromBlocked(); ReplyLine.Deleted -> Words.shellMessageReplyDeleted(); ReplyLine.Missing -> Words.shellMessageReplyMissing() }, Type.quoteText, Modifier.unspoken(), Dilla.colors.textQuiet)
    }
}

/** What is hidden or from a blocked person is said to be so, and nothing else of it. */
@Composable
internal fun Excerpt.words(): String = when (this) {
    is Excerpt.Text -> text
    Excerpt.Hidden -> Words.d2HiddenText()
    Excerpt.Blocked -> Words.shellMessageReplyBlocked()
    is Excerpt.Holds -> when (what) {
        Enclosed.Picture -> Words.g1NPictures(count)
        Enclosed.Gif -> Words.shellAttachmentGif()
        Enclosed.File -> if (count == 1) Words.activityFile() else Words.s48NFiles(count)
        Enclosed.Poll -> Words.activityPoll()
        Enclosed.Other -> Words.g1SomethingThisAppCannotShow()
    }
}
/** With who wrote it in front, but for a blocked person, who is not named. */
@Composable
internal fun Excerpt.writtenBy(author: String?): String = written(author.takeIf { this != Excerpt.Blocked }, words())

/** An app may give a message 32 actions, and with more of them it has none. */
private const val MOST_CHANGES = 4

/** T-48: so many letters are in a line at most. */
private const val MOST_LETTERS = 72
private const val LETTER = 0.6f
private const val SYSTEM_LETTER = 0.47f

/**
 * Where another day begins in a conversation, and where what is new does. Round 5 (R5-B): one line of the body above it, as above a group
 * (message-between-groups); what follows has room of its own above it.
 */
@Composable
fun DayLine(day: String, modifier: Modifier = Modifier) = SectionLine(day, modifier.padding(start = Sizes.listSide, top = betweenGroups(), end = Sizes.listSide).semantics(mergeDescendants = true) { heading() }, type = Type.dayLine)
@Composable
fun NewMessagesLine(modifier: Modifier = Modifier) = SectionLine(Words.messagesNewDivider(), modifier.padding(start = Sizes.listSide, top = betweenGroups(), end = Sizes.listSide).semantics(mergeDescendants = true) { heading() }, accent = true, type = Type.newMessagesLine)

/** Above a group, a day line and "NEW MESSAGES": one line of the body at the phone's text size. */
@Composable
internal fun betweenGroups(): Dp = stepped(Sizes.messageBetweenGroups, Sizes.messageBetweenGroupsSmallest, Sizes.messageBetweenGroupsLarge)

/** Who shared the messages above it: under the group, in the body's column (round 5, R5-1: shared-by-above, Type.note). */
@Composable
internal fun SharedByLine(name: String) {
    val indent = if (Dilla.look.railFolds) 0.dp else stepped(Sizes.railAvatar, Sizes.railAvatarSmallest, Sizes.railAvatarLarge) + stepped(Sizes.railGap, Sizes.railGapSmallest, Sizes.railGapLarge)
    val above = stepped(Sizes.sharedByAbove, Sizes.sharedByAboveSmallest, Sizes.sharedByAboveLarge)
    DillaText(Words.historySharedBy(isolated(name)), Type.note, Modifier.padding(start = Sizes.listSide + indent, top = above, end = Sizes.listSide), Dilla.colors.textQuiet)
}

/** The message did not go. */
@Composable
private fun Failed(what: String, retry: MessageAction?, discard: MessageAction?, onAction: (MessageAction) -> Unit) = FlowRow(Modifier.overlapping(Sizes.fieldPadding), itemVerticalAlignment = Alignment.CenterVertically) {
    val once = rememberOnceRead(retry ?: discard, onAction = onAction)
    val type = Type.`interface`
    DillaText(what, type, Modifier.unspoken(), Colors.danger)
    if (retry != null) WordButton(Words.shellMessageRetry(), { once(retry) }, type = type)
    if (discard != null) WordButton(Words.shellMessageDiscard(), { once(discard) }, type = type, color = Colors.textStrong)
}

/** Nothing of it is drawn or said, nor who wrote it, before a tap. */
@Composable
private fun ShowBlocked(onShow: () -> Unit) = Box(
    Modifier.heightIn(min = Sizes.touchTarget).dashed(DASH, Dilla.colors.controlEdge, Sizes.radiusButton).clickable(null, Touch.raised(Sizes.radiusButton), role = Role.Button, onClick = onShow)
        .padding(horizontal = Sizes.fieldPadding, vertical = Sizes.rowPreviewGap),
    Alignment.CenterStart,
) { DillaText(Words.h2H3ReportBlockedMessageShow(), Type.interfaceLarge, color = Dilla.colors.textQuiet) }

/** The ground of a message that names this person, and with more contrast an edge. */
@Composable
private fun Modifier.aboutYou(): Modifier {
    val edge = if (Dilla.look.contrast) Sizes.mentionEdge else 0.dp
    return background(Colors.tintWarn).drawBehind { drawRect(Colors.warn, size = Size(edge.toPx(), size.height)) }
}

/**
 * What people write. Links, channels and names in it can be tapped, and so can what is hidden: [opened] names, by their place, what of it is
 * shown. [isOne]: what is around it does for a reader what can be tapped here; without that, each is a stop of its own.
 */
@Composable
fun MessageText(
    spans: List<Span>, onAction: (MessageAction) -> Unit, modifier: Modifier = Modifier, color: Color = Dilla.colors.textBody, opened: Set<Int> = emptySet(), isOne: Boolean = true,
    from: Int = 0, type: TypeToken = Type.messageBody,
) {
    val act by rememberUpdatedState(onAction)
    val hidden = Words.d2HiddenTextTapToShow()
    val (accent, contrast) = Dilla.colors.accentSign to Dilla.look.contrast
    val quiet = Dilla.colors.textQuiet
    // Inline code and a link's host in JetBrains Mono, at their own sizes (round 5: Type.inlineCode, Type.linkHost).
    val (codeSize, hostSize) = Type.inlineCode.style().fontSize to Type.linkHost.style().fontSize
    val line = Dilla.lengths.mentionUnderline
    // To draw, each piece of somebody stands in an isolate, so that none turns what is beside it. A reader gets the same without the signs.
    // [padded]: what is drawn, where inline code has its room at both sides (round 5: inline-code-padding); a reader gets the words alone.
    fun written(piece: (String) -> String, padded: Boolean) = buildAnnotatedString {
        fun leads(to: Lead, words: String, ink: Color, underlined: Boolean, ground: Ground?, tapped: () -> Unit) {
            // Round 5: a link is underlined; the other leads only with more contrast.
            val look = TextLinkStyles(SpanStyle(ink, textDecoration = if (underlined) TextDecoration.Underline else null), focusedStyle = SpanStyle(background = Colors.tintAccent))
            val at = pushLink(LinkAnnotation.Clickable(to.name, look) { tapped() })
            if (ground != null) withAnnotation(ground.name, ground.name) { append(piece(words)) } else append(piece(words))
            pop(at)
        }
        for ((place, span) in spans.withIndex()) { val at = place + from; when (span) {
            is Span.Plain -> append(plain(span.text))
            is Span.Styled -> withStyle(SpanStyle(fontWeight = if (span.strong) FontWeight.Bold else null, fontStyle = if (span.em) FontStyle.Italic else null, textDecoration = if (span.strike) TextDecoration.LineThrough else null)) { append(piece(span.text)) }
            is Span.Muted -> withStyle(SpanStyle(quiet, fontSize = hostSize, fontFamily = Fonts.mono)) { append(piece(span.text)) }
            // Your own name leads nowhere: you know who you are.
            is Span.Mention -> if (span.you) withAnnotation(Ground.You.name, Ground.You.name) { withStyle(SpanStyle(Colors.warn)) { append(piece("@${span.name}")) } } else leads(Lead.Person, "@${span.name}", accent, false, Ground.Someone) { act(MessageAction.OpenPerson(span.id)) }
            is Span.ChannelLink -> leads(Lead.Channel, "#${span.name}", accent, false, null) { act(MessageAction.OpenChannel(span.id)) }
            is Span.Link -> leads(Lead.Link, span.shown ?: span.to.shown, accent, true, null) { act(MessageAction.OpenLink(span.to)) }
            is Span.Spoiler -> if (at in opened) withAnnotation(Ground.Shown.name, Ground.Shown.name) { append(piece(span.text)) } else leads(Lead.Hidden, hidden, Colors.controlEdge, false, Ground.Hidden) { act(MessageAction.ShowHidden(at)) }
            // Inline code: JetBrains Mono, text-1 on the raised ground (round 5).
            is Span.Code -> {
                if (padded) appendInlineContent(PAD, " ")
                withAnnotation(Ground.Code.name, Ground.Code.name) { withStyle(SpanStyle(Colors.text, fontSize = codeSize, fontFamily = Fonts.mono)) { append(piece(span.text)) } }
                if (padded) appendInlineContent(PAD, " ")
            }
            is Span.Emoji -> appendInlineContent("$place", plain(span.name).ifEmpty { " " })
        } }
    }
    // In JetBrains Mono all letters are as wide as another, 0.6 of their size; in the phone's face a letter of a text is 0.47 of it, on the whole.
    val letter = if (Type.messageBody.family == TypeFamily.System) SYSTEM_LETTER else LETTER
    val widest = with(LocalDensity.current) { (Type.messageBody.style().fontSize.toPx() * letter * MOST_LETTERS).toDp() }
    val text = remember(spans, opened, accent, contrast, hidden) { written(::isolated, padded = true) }
    val said = remember(spans, opened, accent, contrast, hidden) { written(::plain, padded = false) }
    val pad = with(LocalDensity.current) { Sizes.inlineCodePadding.toSp() }
    val emoji = spans.withIndex().filter { it.value is Span.Emoji }.associate { (at, span) ->
        "$at" to InlineTextContent(Placeholder((Sizes.emojiInText / WHOLE).em, (Sizes.emojiInText / WHOLE).em, PlaceholderVerticalAlign.Center)) { Dilla.pictures.Picture((span as Span.Emoji).picture, Modifier.fillMaxSize(), whole = false) }
    } + (PAD to InlineTextContent(Placeholder(pad, codeSize, PlaceholderVerticalAlign.TextCenter)) {})
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    val drawn: @Composable (Modifier) -> Unit = { BasicText(text, it.semantics { this.text = said }.drawBehind { layout?.let { drawGrounds(it, line.toPx()) } }, type.style(color), onTextLayout = { layout = it }, inlineContent = emoji) }
    if (isOne) drawn(modifier.widthIn(max = widest)) else Box(modifier.widthIn(max = widest)) {
        drawn(Modifier)
        for (piece in text.getLinkAnnotations(0, text.length)) PieceStop(plain(text.substring(piece.start, piece.end)), { layout?.getPathForRange(piece.start, piece.end)?.getBounds() }) { piece.item.linkInteractionListener?.onClick(piece.item) }
    }
}
/** Where a reader stops at a piece of a text, over the [place] where it is drawn. A finger goes through it to the text. */
@Composable
private fun PieceStop(name: String, place: () -> Rect?, onTap: () -> Unit) = Box(
    Modifier.layout { inside, _ ->
        val at = place()?.roundToIntRect() ?: IntRect.Zero
        val box = inside.measure(Constraints.fixed(at.width, at.height))
        layout(0, 0) { box.place(at.topLeft) }
    }.semantics(mergeDescendants = true) {
        spokenName = name
        role = Role.Button
        onClick { onTap(); true }
    },
)

/** What a tap in a text leads to. */
private enum class Lead { Person, Channel, Link, Hidden }
/** What lies behind a piece of a text. */
/** The key of the room beside inline code: no number, so no emoji's. */
private val PAD = Ground.Code.name

private enum class Ground(val color: Color) { You(Colors.tintMention), Someone(Colors.tintAccent), Hidden(Colors.controlEdge), Shown(Colors.surfaceHigh), Code(Colors.surfaceHigh) }

/** Behind each piece, on every line that it is on. [line]: under a name, with more contrast. */
private fun DrawScope.drawGrounds(layout: TextLayoutResult, line: Float) {
    for (ground in Ground.entries) for (piece in layout.layoutInput.text.getStringAnnotations(ground.name, 0, layout.layoutInput.text.length)) {
        for (row in layout.getLineForOffset(piece.start)..layout.getLineForOffset(piece.end - 1)) {
            val (from, to) = maxOf(piece.start, layout.getLineStart(row)) to minOf(piece.end, layout.getLineEnd(row, visibleEnd = true)) - 1
            if (to < from) continue
            val (one, other) = layout.getBoundingBox(from) to layout.getBoundingBox(to)
            // Inline code's ground takes in the room beside it (round 5: inline-code-padding, inline-code-radius).
            val (side, above) = (if (ground == Ground.Code) Sizes.inlineCodePadding else Sizes.mentionPadding).toPx() to Sizes.textGapSmall.toPx()
            val place = Rect(minOf(one.left, other.left) - side, layout.getLineTop(row) + above, maxOf(one.right, other.right) + side, layout.getLineBottom(row) - above)
            drawRoundRect(ground.color, place.topLeft, place.size, CornerRadius((if (ground == Ground.Code) Sizes.inlineCodeRadius else Sizes.radiusTag).toPx()))
            if (line > 0f && (ground == Ground.You || ground == Ground.Someone)) drawRect(if (ground == Ground.You) Colors.warn else Colors.accent, Offset(place.left, place.bottom - line), Size(place.width, line))
        }
    }
}

/** A press that stays, but where a part has one of its own ([held]). Nothing tells a reader of it here: what it opens is among the actions of the text. */
@Composable
private fun Modifier.onLongPress(enabled: Boolean, held: Held, open: () -> Unit): Modifier {
    val act by rememberUpdatedState(open)
    val feel = LocalHapticFeedback.current
    // no role: it is no button, and a reader has the same as an action.
    return if (!enabled) this else pointerInput(Unit) {
        awaitEachGesture {
            // A part hears of the finger before the message around it does.
            held.byPart = false
            val down = awaitDownOnARow()
            if (held.byPart || awaitLongPressOrCancellation(down.id) == null) return@awaitEachGesture
            feel.performHapticFeedback(HapticFeedbackType.LongPress)
            act()
            // The finger goes up over a link or a button, which is not what it came for.
            do { val event = awaitPointerEvent(PointerEventPass.Initial).also { it.changes.forEach { change -> change.consume() } } } while (event.changes.any { it.pressed })
        }
    }
}

/** The message follows the finger to the right and snaps back. Let go far enough, it is answered. From the edges of the screen the phone goes back instead. */
@Composable
private fun SwipeToReply(onReply: (() -> Unit)?, modifier: Modifier, swiped: Boolean, content: @Composable () -> Unit) {
    if (onReply == null) return Box(modifier) { content() }
    val reply by rememberUpdatedState(onReply)
    val scope = rememberCoroutineScope()
    val moved = remember { Animatable(0f) }
    val back = Dilla.tween<Float>(Motion.swipeToReplyBack)
    val place = remember { arrayOfNulls<LayoutCoordinates>(1) }
    var width by remember { mutableIntStateOf(0) }
    val at = if (swiped) width * Sizes.swipeToReply / WHOLE else moved.value
    Box(
        // no role: a reader answers by the action of the text.
        modifier.onSizeChanged { width = it.width }.onPlaced { place[0] = it }.pointerInput(Unit) {
            awaitEachGesture {
                val down = awaitDownOnARow()
                val here = place[0]?.takeIf { it.isAttached } ?: return@awaitEachGesture
                val (x, width) = here.localToRoot(down.position).x to here.findRootCoordinates().size.width
                if (x < Sizes.backSwipeEdge.toPx() || width - x < Sizes.backSwipeEdge.toPx()) return@awaitEachGesture
                val most = size.width * Sizes.swipeToReply / WHOLE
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
        if (at > 0f) Row(Modifier.matchParentSize().padding(start = Sizes.marginForm).unspoken(), Arrangement.spacedBy(Sizes.fieldGap), Alignment.CenterVertically) {
            Sign(Icons.reply, Sizes.rowSign, Dilla.colors.accentSign)
            DillaText(Words.shellMessageReply(), Type.`interface`, Modifier.unspoken(), Dilla.colors.accentSign)
        }
        Box(Modifier.offset { IntOffset(at.roundToInt(), 0) }.background(if (at > 0f) Colors.ground else Color.Transparent)) { content() }
    }
}

/** [name]: who wrote it. */
@Composable
fun MessageActionKind.words(name: String): String = when (this) {
    MessageActionKind.React -> Words.shellMessageReact()
    MessageActionKind.Reply -> Words.shellMessageReply()
    MessageActionKind.ReplyInThread -> Words.threadComposer()
    MessageActionKind.CopyText -> Words.messagesMenuCopyText()
    MessageActionKind.MarkUnread -> Words.shellMessageMarkUnread()
    MessageActionKind.Pin -> Words.shellMessagePin()
    MessageActionKind.Unpin -> Words.shellMessageUnpin()
    MessageActionKind.Edit -> Words.shellMessageEdit()
    MessageActionKind.Retry -> Words.commandsRetry()
    MessageActionKind.Discard -> Words.dDiscard()
    MessageActionKind.Delete -> Words.shellDeleteConfirm()
    MessageActionKind.Report -> Words.dEAReportThisMessage()
    MessageActionKind.Block -> Words.dEABlockName(name)
}
/** Red is what takes something away or stops it. A report does neither. */
private val DANGEROUS = setOf(MessageActionKind.Discard, MessageActionKind.Delete, MessageActionKind.Block)

/** Everything that can be done with a message, with the [recent] five emoji first. [saysWhich]: over them stands who wrote it and how it begins, without what is hidden in it. */
@Composable
fun MessageSheet(message: MessageRow, recent: List<Emoji>, onAction: (MessageAction) -> Unit, onClose: () -> Unit, saysWhich: Boolean = false) {
    val once = onceForAll(message.id, onAction)
    val excerpt = if (saysWhich) message.body.excerpt(message.opened, message.holds) else null
    val canReact = MessageActionKind.React in message.actions
    ActionSheet(
        Words.s413MessageActions(),
        message.actions.filter { it != MessageActionKind.React }.map { kind -> SheetAction(kind.words(isolated(message.author.name)), danger = kind in DANGEROUS) { once(MessageAction.Do(kind)) } },
        onClose,
        above = {
            if (excerpt != null) Which(message.author.name, excerpt)
            if (canReact) Row(Modifier.fillMaxWidth().padding(start = Sizes.sheetRowPadding, end = Sizes.sheetRowPadding, bottom = Sizes.messagePaddingTop), Arrangement.SpaceBetween) {
                for (emoji in recent.take(Sizes.recentEmoji)) SignButton(Words.dEAReactWithEmoji(emoji.name), { once(MessageAction.React(emoji)) }) {
                    Box(Modifier.size(Sizes.callBarDisc).background(Colors.surfaceHigh, CircleShape), Alignment.Center) { EmojiView(emoji, Type.large) }
                }
                SignButton(Words.dEAMoreEmoji(), { once(MessageAction.MoreEmoji) }) {
                    Box(Modifier.size(Sizes.callBarDisc).dashed(DASH, Dilla.colors.controlEdge, Sizes.callBarDisc / 2), Alignment.Center) { DillaText("+", Type.large.copy(weight = Type.body.weight), Modifier.unspoken(), Colors.textStrong) }
                }
            }
        },
    )
}

@Composable
private fun Which(author: String, excerpt: Excerpt) {
    val said = excerpt.writtenBy(author)
    Box(Modifier.fillMaxWidth().padding(start = Sizes.sheetRowPadding, end = Sizes.sheetRowPadding, bottom = Sizes.messagePaddingTop)) {
        Said(listOf(said))
        Row(horizontalArrangement = Arrangement.spacedBy(Sizes.chipGap)) {
            if (excerpt != Excerpt.Blocked) DillaText(author, Type.interfaceLarge.copy(weight = SEMI_BOLD), Modifier.unspoken(), Colors.textStrong, shorten = Shortening.Name, maxLines = 1)
            DillaText(excerpt.words(), Type.interfaceLarge, Modifier.weight(1f, fill = false).unspoken(), Dilla.colors.textQuiet, shorten = Shortening.Preview, maxLines = 1)
        }
    }
}
