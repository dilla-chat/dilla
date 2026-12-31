package chat.dilla.conversation

import androidx.activity.compose.LocalActivity
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.Measurable
import androidx.compose.ui.layout.SubcomposeLayout
import androidx.compose.ui.platform.LocalAccessibilityManager
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.LifecycleOwner
import chat.dilla.components.AboveField
import chat.dilla.components.AttachSheet
import chat.dilla.components.BannerBlock
import chat.dilla.components.ButtonKind
import chat.dilla.components.CallBarView
import chat.dilla.components.CallLine
import chat.dilla.components.CentredPage
import chat.dilla.components.ConnectionLineView
import chat.dilla.components.EmojiPicker
import chat.dilla.components.EmptyPage
import chat.dilla.components.WaitingPage
import chat.dilla.components.FieldItself
import chat.dilla.components.HeaderAction
import chat.dilla.components.HeaderCall
import chat.dilla.components.Heard
import chat.dilla.components.LocalCopied
import chat.dilla.components.MessageSheet
import chat.dilla.components.NoticeLine
import chat.dilla.components.Once
import chat.dilla.components.PhoneHeader
import chat.dilla.components.Question
import chat.dilla.components.SheetAction
import chat.dilla.components.SheetOver
import chat.dilla.components.Suggestions
import chat.dilla.components.Toast
import chat.dilla.components.ToastHost
import chat.dilla.components.Waiting
import chat.dilla.components.WhoReacted
import chat.dilla.components.isLowWindow
import chat.dilla.components.isOn
import chat.dilla.components.mark
import chat.dilla.components.once
import chat.dilla.components.rememberWriting
import chat.dilla.components.stacks
import chat.dilla.components.words
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Motion
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.stepped
import chat.dilla.design.at
import chat.dilla.design.isolated
import chat.dilla.design.plain
import chat.dilla.design.safeName
import chat.dilla.design.style
import chat.dilla.model.BannerKind
import chat.dilla.model.CallBar
import chat.dilla.model.CallPlace
import chat.dilla.model.Editing
import chat.dilla.model.Excerpt
import chat.dilla.model.FieldAction
import chat.dilla.model.FieldClosed
import chat.dilla.model.FieldState
import chat.dilla.model.FileCard
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageActionKind
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageRow
import chat.dilla.model.Notice
import chat.dilla.model.Presence
import chat.dilla.model.RemoteId
import chat.dilla.model.TrustStop
import chat.dilla.model.excerpt
import chat.dilla.model.holds
import chat.dilla.people.ReportSheet
import kotlin.math.roundToInt
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first

/** What people have written, and the field to write in. [onAction] is told with each action for which conversation it is: the app may have gone on to another meanwhile. */
@Composable
fun ConversationScreen(state: ConversationState, onAction: (of: RemoteId, ConversationAction) -> Unit) = key(state.id) { Page(state) { onAction(state.id, it) } }

@Composable
private fun Page(state: ConversationState, send: (ConversationAction) -> Unit) {
    val sheet = state.sheet?.takeIf { it.stands(state) }
    // Whoever answers or changes a message writes next. What a draft held before, or what becomes of it, is no reason to open the keyboard.
    var writesNext by remember { mutableStateOf(false) }
    // Older phones show nothing of their own when something was copied.
    var copied by remember { mutableStateOf<String?>(null) }
    var copies by remember { mutableIntStateOf(0) }
    if (copied != null) LaunchedEffect(copies) { delay(COPIED); copied = null }
    val act = remember(send) { { action: ConversationAction ->
        when (val done = (action as? ConversationAction.Act)?.action) {
            is MessageAction.CopyChange -> { copied = done.id; copies++ }
            is MessageAction.Do -> if (done.kind == MessageActionKind.CopyText) copies++
            else -> Unit
        }
        if (action is ConversationAction.Act && action.action.let { it is MessageAction.Do && (it.kind == MessageActionKind.Reply || it.kind == MessageActionKind.Edit) }) writesNext = true
        send(action)
    } }
    if (writesNext) LaunchedEffect(Unit) { delay(ANSWERED_WITHIN); writesNext = false }
    SheetOver(sheet?.let { { Sheet(it, state, act) } }) { CompositionLocalProvider(LocalCopied provides (copied ?: LocalCopied.current)) { Conversation(state, writesNext && sheet == null, { writesNext = false }, copies, act) } }
}
/** So long the button says it, in milliseconds. */
private const val COPIED = 2000L

/** The app shows what a tap has brought long before that, in milliseconds. */
private const val ANSWERED_WITHIN = 1000L

/** For what lies over the page: nothing does over a message that was deleted. */
private fun ConversationState.message(id: String): MessageRow? = (content as? Content.Rows)?.rows?.firstNotNullOfOrNull { row -> (row as? ConversationRow.Message)?.message?.takeIf { it.id == id && it.body !is MessageBody.Deleted } }
/** The message [id] as the rows have it now, also one that was deleted; null where they do not have it. */
private fun ConversationState.row(id: String): MessageRow? = (content as? Content.Rows)?.rows?.firstNotNullOfOrNull { row -> (row as? ConversationRow.Message)?.message?.takeIf { it.id == id } }
/** Whether what it is about is still there, and can still be done. */
private fun ConversationSheet.stands(state: ConversationState): Boolean = when (this) {
    is ConversationSheet.Pins -> true
    // Nobody reports their own.
    is ConversationSheet.Report -> (state.row(report.id) ?: report.message)?.own != true
    is ConversationSheet.Viewer -> state.message(id)?.let { message -> message.shownLarge.any { it.id == file } } == true
    is ConversationSheet.Actions -> state.message(id)?.actions?.isNotEmpty() == true
    is ConversationSheet.AskDelete -> state.message(id)?.actions?.contains(MessageActionKind.Delete) == true
    is ConversationSheet.WhoReacted -> state.message(id)?.reactions?.isNotEmpty() == true
    is ConversationSheet.PickEmoji -> state.message(id)?.actions?.contains(MessageActionKind.React) == true
    is ConversationSheet.AskThrowAway -> (state.field as? FieldState.Open)?.let { (it.editing == Editing.Open || it.editing is Editing.Failed) && it.writing == writing } == true
    is ConversationSheet.Attach, is ConversationSheet.TooLarge -> true
}

/** [writesNext]: the field is to have the cursor, once it holds the answer or the change; [onWrites] is told. [copies]: how often a text was copied. */
@Composable
private fun Conversation(given: ConversationState, writesNext: Boolean, onWrites: () -> Unit, copies: Int, send: (ConversationAction) -> Unit) {
    // For what is drawn and for what is told, and looked for only as the rows change.
    val all = (given.content as? Content.Rows)?.rows
    val once = remember(all) { all.orEmpty().once { it.key } }
    val content = remember(given.content, once) { (given.content as? Content.Rows)?.copy(rows = once.rows) ?: given.content }
    val state = if (once.rows === all) given else given.copy(content = content)
    PausesInTheBackground(all.orEmpty(), send)
    Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing)) {
        if (state.connection != null) ConnectionLineView(state.connection)
        val isShort = isShort()
        // With the keyboard up the call goes into the header; where little is left, the header may go too, and the call is its one line.
        val writes = WindowInsets.ime.getBottom(LocalDensity.current) > 0 && !isShort
        val hold = remember { Hold() }
        MissedUnder(given, hold)
        val onField = { action: FieldAction ->
            if (action is FieldAction.Edit || action is FieldAction.Send) hold.writes()
            send(ConversationAction.Field(action))
        }
        val writing = rememberWriting(state.field, onField)
        val suggestions = writing?.suggestions.orEmpty()
        val holds = (state.field as? FieldState.Open)?.run { reply != null || editing != null } == true
        LaunchedEffect(writesNext, holds) {
            if (!writesNext || !holds) return@LaunchedEffect
            writing?.focus?.requestFocus()
            onWrites()
        }
        HeardHere(state, suggestions.size, copies)
        Shared(
            Modifier.weight(1f),
            // A window that is low by itself has both in one line.
            header = { Header(state, isShort && !isLowWindow(), send, callIn = state.callBar.takeIf { writes }) },
            banner = { AboveMessages(state, hold.leadsToRemoved, send) },
            messages = { Messages(state, once, hold, send) },
            lines = if (once.rows.isEmpty()) null else ({ NewestLines(once.rows) }),
            typing = { TypingPart(state.seenTyping, hold) },
            // While the person writes the call goes into the header.
            call = { if (state.callBar != null && !writes) CallBarView(state.callBar, { send(ConversationAction.OnCall(it)) }) },
            callLine = { if (state.callBar != null && !writes) CallLine(state.callBar) },
            suggestions = { if (suggestions.isNotEmpty()) Suggestions(suggestions, writing?.mark(), Modifier.padding(start = Sizes.composerPadding, end = Sizes.composerPadding, bottom = Sizes.composerGap)) { writing?.pick(it) } },
            above = {
                Column {
                    // What went wrong just now stands above the field, never over it. A failed save is a banner of its own, at the top.
                    state.notice?.takeIf { it != Notice.CouldNotSave }?.let { NoticeLine(it, { send(ConversationAction.DismissNotice) }) }
                    AboveField(state.field, onField, Modifier.verticalScroll(rememberScrollState()), isShort, saysOut = (state.content as? Content.Rows)?.rows?.isEmpty() != true)
                }
            },
            // R5-3: where what came did not pass, or was refused, there is nothing to write into.
            field = { if ((state.content as? Content.Failed)?.why?.let { it !is WhyFailed.Open } != true) FieldItself(state.field, writing, onField, isShort, isWhySaid = state.content is Content.WaitsForUpdate) },
            strips = (state.field as? FieldState.Open)?.run { listOf(holds, files.isNotEmpty()).count { it } } ?: 0, hold,
        )
    }
}

/** Nothing plays on, or begins to, once the app is left or the screen is locked: the phone would want a notification for it, and that says what is played. Turning the phone is not leaving. */
@Composable
private fun PausesInTheBackground(rows: List<ConversationRow>, send: (ConversationAction) -> Unit) {
    val activity = LocalActivity.current
    val now by rememberUpdatedState(rows)
    val tell by rememberUpdatedState(send)
    DisposableEffect(activity) {
        val life = (activity as? LifecycleOwner)?.lifecycle
        val left = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_STOP && activity?.isChangingConfigurations != true) for (row in now) {
                val message = (row as? ConversationRow.Message)?.message ?: continue
                for (file in message.files) if ((file as? FileCard.File)?.media?.step?.isOn == true) tell(ConversationAction.Act(message.id, MessageAction.Pause(file.id)))
            }
        }
        life?.addObserver(left)
        onDispose { life?.removeObserver(left) }
    }
}

/** The message of the open sheet that is removed takes the sheet with it, and one says why. */
@Composable
private fun MissedUnder(state: ConversationState, hold: Hold) {
    val of = state.sheet?.message
    val isThere = of != null && state.message(of) != null
    val before = remember { arrayOf<String?>(null) }
    LaunchedEffect(of, isThere) {
        if (of != null && !isThere && before[0] == of) hold.misses()
        before[0] = of.takeIf { isThere }
    }
}
private val ConversationSheet.message: String? get() = when (this) {
    is ConversationSheet.Actions -> id
    is ConversationSheet.AskDelete -> id
    is ConversationSheet.WhoReacted -> id
    is ConversationSheet.PickEmoji -> id
    is ConversationSheet.Viewer -> id
    // A report stays: it says itself that the message was deleted meanwhile.
    is ConversationSheet.AskThrowAway, is ConversationSheet.Attach, is ConversationSheet.TooLarge, is ConversationSheet.Pins, is ConversationSheet.Report -> null
}

/** Whether little is left above the keyboard. It changes when that line is crossed, and not with each step of the keyboard. */
@Composable
private fun isShort(): Boolean {
    val (window, density, insets) = Triple(LocalWindowInfo.current, LocalDensity.current, WindowInsets.safeDrawing)
    val isShort by remember(window, density, insets) { derivedStateOf { with(density) { window.containerSize.height - insets.getTop(density) - insets.getBottom(density) < Sizes.lowWindow.roundToPx() } } }
    return isShort
}

/** What a reader is told as it comes. It stands beside the page, so that it lives through all that the page shows, and each beside the other: a reader does not find what is covered. */
@Composable
private fun HeardHere(state: ConversationState, offered: Int, copies: Int) = Row {
    // Told once for each list, and not again as it gets shorter.
    val first = remember(offered == 0) { offered }
    Heard(offered == 0, if (first > 0) Words.eNToPickFrom(first) else null)
    HeardMessages(state.content)
    HeardFailures(state.content)
    HeardFiles(state.field)
    Heard(copies, if (copies > 0) Words.d2ChangeRowCopied() else null)
    val loading = state.content as? Content.Loading
    HeardAsItComes(loading?.slow == false, Words.shellLogLoading(), atFirst = true)
    // Whoever hears the page has no other way to know that it goes on.
    HeardAsItComes(loading?.slow == true, Words.s41CheckingWithTheServer())
    HeardAsItComes((state.content as? Content.Rows)?.older == Older.Failed, Words.d1OlderMessagesOlderMessagesCouldNotBe())
    var wasOut by remember { mutableStateOf(false) }
    val isOut = (state.field as? FieldState.Closed)?.reason == FieldClosed.WaitsToBeLetIn
    var isBack by remember { mutableStateOf(false) }
    // Told once: whoever is stopped for another reason after that was not out.
    SideEffect {
        if (isOut) { wasOut = true; isBack = false } else if (state.field is FieldState.Open) isBack = wasOut else if (isBack) { wasOut = false; isBack = false }
    }
    HeardAsItComes(wasOut && state.field is FieldState.Open, Words.s42WaitingThisPhoneIsBackIn())
}

/**
 * The height of the page, for all that wants some of it. Where all of it fits in its least form, all is there: the [field] with one line, the [strips] above it (the
 * reply or the change, the count of the files), the call in one line, one of the [suggestions], one line of the conversation, and the [header] and who is [typing].
 * If not, the header goes, and then who is typing. What is left over goes to the field first, then to the call, to what stands [above] the field, to the
 * suggestions, and last to the messages, of which the [banner] takes a part only where enough is left. Where not even the least fits, what is written, the first strip and the call come before the rest. [lines]: the
 * newest messages, for where a list has no room to be scrolled; null where there are none.
 */
@Composable
private fun Shared(
    modifier: Modifier, header: @Composable () -> Unit, banner: @Composable () -> Unit, messages: @Composable () -> Unit, lines: (@Composable () -> Unit)?, typing: @Composable () -> Unit, call: @Composable () -> Unit, callLine: @Composable () -> Unit,
    suggestions: @Composable () -> Unit, above: @Composable () -> Unit, field: @Composable () -> Unit, strips: Int, hold: Hold,
) {
    val text = Type.body.style(Colors.text)
    val typingHeight = typingHeight()
    val oneLine = if (Dilla.look.stacks) Sizes.largestField else stepped(Sizes.messageFieldHeight, Sizes.messageFieldHeightSmallest, Sizes.messageFieldHeightLarge)
    // The lines are only there while they are drawn. The list is always there, so that it keeps its place.
    SubcomposeLayout(modifier) { room ->
        fun part(which: Part, content: @Composable () -> Unit) = subcompose(which) { Box(propagateMinConstraints = true) { content() } }.single()
        val (top, list, types) = listOf(part(Part.Header, header), part(Part.Messages, messages), part(Part.Typing, typing))
        val (bar, barLine) = listOf(part(Part.Call, call), part(Part.CallLine, callLine))
        val (names, extra, writes) = listOf(part(Part.Suggestions, suggestions), part(Part.Above, above), part(Part.Field, field))
        val (width, height) = room.maxWidth to room.maxHeight
        fun Measurable.wants() = maxIntrinsicHeight(width)
        fun Measurable.within(high: Int) = measure(Constraints(minWidth = room.minWidth, maxWidth = width, maxHeight = high.coerceAtLeast(0)))
        val touch = Sizes.touchTarget.roundToPx()
        val line = (text.fontSize.toPx() * text.lineHeight.value + Sizes.messagePaddingBottom.toPx() + Sizes.listPadding.toPx()).roundToInt()
        val strip = minOf(extra.wants(), touch)
        val small = minOf(extra.wants(), strips.coerceAtLeast(1) * (Sizes.touchTarget + Sizes.composerGap).roundToPx())
        val oneName = minOf(names.wants(), touch * 3 / 2)
        val oneCall = barLine.wants()
        val oneWritten = minOf(writes.wants(), (oneLine + Sizes.composerPadding).roundToPx())
        val least = oneWritten + small + oneCall + oneName + line
        // Kept free whether somebody types or not: nothing but the list may change with that.
        val typed = typingHeight.roundToPx()
        val high = top.wants()
        val hasHead = high + typed + least <= height
        val hasTyping = hasHead || typed + least <= height
        val head = if (hasHead) top.within(high) else null
        val typing = if (hasTyping) types.within(typed) else null
        val kept = if (hasTyping) typed else 0
        var left = height - (head?.height ?: 0) - kept
        val written = writes.within(maxOf(oneWritten, left - (least - oneWritten)))
        left -= written.height
        val isWhole = left - small - oneName - line >= bar.wants()
        val called = (if (isWhole) bar else barLine).within(minOf(left, bar.wants()))
        left -= called.height
        val free = left - minOf(line, (left - strip).coerceAtLeast(0))
        val with = extra.within(maxOf(free - oneName, minOf(strip, free)))
        val listed = names.within(free - with.height)
        val under = (head?.height ?: 0) + if (isWhole) 0 else called.height
        val fieldAt = height - written.height
        val withAt = fieldAt - with.height
        val listedAt = withAt - listed.height
        val barAt = listedAt - if (isWhole) called.height else 0
        val end = barAt - (typing?.height ?: 0)
        // It waits for as long as the keyboard leaves no room for it, and it never takes all of the messages.
        val spare = barAt - kept - under
        val told = if (spare >= touch * 4) part(Part.Banner, banner).within(spare - touch * 3 / 2) else null
        val start = under + (told?.height ?: 0)
        val inside = Constraints.fixed(width, (end - start).coerceAtLeast(0))
        // Whoever has gone up keeps what they read, however little of it is seen. While a finger is on the list it does not turn into lines.
        val isList = lines == null || barAt - kept - start >= touch * 3 / 2 || !hold.isAtNewest
        if (isList && typing != null) hold.becomes(typing.height)
        val read = (if (isList) list else part(Part.Lines, lines)).measure(inside)
        layout(width, height) {
            if (!isWhole) called.place(0, 0)
            head?.place(0, if (isWhole) 0 else called.height)
            told?.place(0, under)
            read.place(0, start)
            typing?.place(0, end)
            if (isWhole) called.place(0, barAt)
            listed.place(0, listedAt)
            with.place(0, withAt)
            written.place(0, fieldAt)
        }
    }
}

private enum class Part { Header, Banner, Messages, Lines, Typing, Call, CallLine, Suggestions, Above, Field }

/** The newest messages with one line each, as many as there is room for whole. */
@Composable
private fun NewestLines(rows: List<ConversationRow>) {
    val newest = remember(rows) { rows.asReversed().asSequence().mapNotNull { (it as? ConversationRow.Message)?.message }.mapNotNull { message -> message.body.excerpt(message.opened, message.holds)?.let { message.author.name to it } }.take(LINES).toList().asReversed() }
    Layout({
        for ((author, excerpt) in newest) Row(Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}, Arrangement.spacedBy(Sizes.fieldGap)) {
            if (excerpt != Excerpt.Blocked) DillaText(isolated(author.cutTo(TYPING_NAME)), Type.body.copy(weight = Type.large.weight), color = Colors.text, maxLines = 1)
            DillaText(excerpt.words(), Type.body, Modifier.weight(1f), Colors.text, shorten = Shortening.Header)
        }
    }, Modifier.padding(horizontal = Sizes.marginRow)) { parts, room ->
        val lines = parts.map { it.measure(Constraints(maxWidth = room.maxWidth)) }.asReversed()
        // One that is not whole is not there.
        val seen = lines.indices.takeWhile { at -> lines.take(at + 1).sumOf { it.height } <= room.maxHeight }.map { lines[it] }
        layout(room.maxWidth, room.maxHeight) {
            val high = seen.sumOf { it.height }
            var at = room.maxHeight - high - minOf(Sizes.messagePaddingBottom.roundToPx(), room.maxHeight - high)
            // In the order in which they are read.
            for (line in seen.asReversed()) { line.place(0, at); at += line.height }
        }
    }
}
/** In less than one and a half touch targets there are never more. */
private const val LINES = 4

@Composable
private fun Sheet(sheet: ConversationSheet, state: ConversationState, send: (ConversationAction) -> Unit) {
    val close = { send(ConversationAction.CloseSheet) }
    when (sheet) {
        is ConversationSheet.Attach -> AttachSheet({ send(ConversationAction.Attach(it)) }, close, if (sheet.cameraIsOpen) null else ({ send(ConversationAction.OpenSettings) }))
        is ConversationSheet.TooLarge -> {
            val name = Words.e3NameIsSize(isolated(safeName(sheet.name, Words.shellAttachmentUnnamed())), sheet.size)
            val leaves = SheetAction(Words.e3DontSendIt(), onClick = close)
            if (sheet.smaller == null) Question(name, Words.shellTrayOverLimitToast(), leaves, other = null, close)
            else Question(name, "${Words.shellTrayOverLimitToast()}. ${Words.e3ASmallerVersionLooksLess()}", SheetAction(Words.e3SendASmallerVersionAbout(sheet.smaller)) { send(ConversationAction.SendSmaller(sheet.file)) }, leaves, close)
        }
        is ConversationSheet.Actions -> state.message(sheet.id)?.let { message -> MessageSheet(message, sheet.recent, { send(ConversationAction.Act(sheet.id, it)) }, close, saysWhich = true) }
        is ConversationSheet.AskDelete -> Question(Words.shellDeleteTitle(), Words.shellDeleteBody(), SheetAction(Words.shellDeleteConfirm(), danger = true) { send(ConversationAction.Delete(sheet.id)) }, onCancel = close)
        is ConversationSheet.WhoReacted -> WhoReacted(state.message(sheet.id)?.reactions.orEmpty(), sheet.emoji, close)
        is ConversationSheet.AskThrowAway -> Question(
            Words.e1EditLeftThrowYourChangeAway(), Words.e1EditLeftTheMessageStaysAsIt(), SheetAction(Words.e1EditLeftThrowAway(), danger = true) { send(ConversationAction.ThrowChangeAway(sheet.writing)) },
            SheetAction(Words.e1EditLeftKeepEditing(), onClick = close), close,
        )
        is ConversationSheet.Viewer -> state.message(sheet.id)?.let { message ->
            val place = when (val place = state.place) { is Place.Channel -> "#${isolated(place.name)}"; is Place.Thread -> "#${isolated(place.channel)}"; is Place.Dm -> null; is Place.Group -> isolated(place.title) }
            Viewer(message, sheet, place, { send(ConversationAction.Act(sheet.id, it)) }, { send(ConversationAction.View(sheet.id, it)) }, { send(ConversationAction.OpenSettings) }, close)
        }
        is ConversationSheet.Pins -> PinsSheet(state.place, sheet.pins, send)
        is ConversationSheet.PickEmoji -> EmojiPicker(sheet.state, { send(ConversationAction.OfEmoji(it)) }, close)
        is ConversationSheet.Report -> ReportSheet(sheet.report, state.row(sheet.report.id)) { send(ConversationAction.OnReport(it)) }
    }
}

/** What there is to know of the whole conversation, one at a time: why nothing shows, why nothing can be sent, why somebody does not find what they were led to, whom they blocked just now, then that this phone was away. */
@Composable
private fun AboveMessages(state: ConversationState, leadsToRemoved: Boolean, send: (ConversationAction) -> Unit) {
    val old = (state.content as? Content.WaitsForUpdate)?.old
    val blocked = state.justBlocked
    val stop = ((state.field as? FieldState.Closed)?.reason as? FieldClosed.Paused)?.stop?.takeIf { it is TrustStop.PersonChanged || it == TrustStop.NothingToCompare }
    val which = if (old != null) old else if (state.notice == Notice.CouldNotSave) NewsOfPage.Saved else if (stop != null) NewsOfPage.Stop else if (leadsToRemoved) NewsOfPage.Removed else if (blocked != null) NewsOfPage.Blocked else if (state.wasAway) NewsOfPage.Away else return
    val place = Modifier.padding(start = Sizes.marginBanner, top = Sizes.bannerMarginTop, end = Sizes.marginBanner)
    Column(Modifier.verticalScroll(rememberScrollState())) {
        key(which) {
            when (which) {
                NewsOfPage.Removed -> BannerBlock(BannerKind.News, Words.searchUnavailable(), place, second = Words.i3ItWasDeletedThisIs())
                // Only what is true of the phone: it is almost full. What it does then is not promised.
                NewsOfPage.Saved -> BannerBlock(BannerKind.Warning, Words.s47DillaCouldNotSaveThis(), place, second = Words.noticesPhoneAlmostFull(), button = Words.mYouStorage(), onButton = { send(ConversationAction.OpenStorage) })
                // A thing to check, never an accusation. The field says what still works.
                NewsOfPage.Stop -> if (stop is TrustStop.PersonChanged) BannerBlock(BannerKind.Warning, Words.privacyChangedAlert(isolated(stop.name)), place, second = Words.s46ThisIsRareItCan(), button = Words.settingsRedesignSafetyCompare(), onButton = { send(ConversationAction.Compare) })
                    else BannerBlock(BannerKind.Warning, Words.privacyChangedNoKey(), place)
                NewsOfPage.Blocked -> if (blocked != null) {
                    BannerBlock(BannerKind.News, Words.blockBlocked(isolated(blocked.name)), place, button = Words.hUnblock(), onButton = { send(ConversationAction.Unblock(blocked.id)) })
                    // It goes as a toast with a button does: after the time that the phone asks for.
                    val stay = Motion.toastStay.ms.toLong()
                    val time = LocalAccessibilityManager.current?.calculateRecommendedTimeoutMillis(stay, containsText = true, containsControls = true) ?: stay
                    LaunchedEffect(blocked) { delay(time); send(ConversationAction.CloseBlocked) }
                }
                NewsOfPage.Away -> BannerBlock(BannerKind.News, Words.s42ThisPhoneWasAwayFor(), place, second = Words.s42NobodyHasToAddIt(), button = Words.i1Ok(), onButton = { send(ConversationAction.CloseAway) })
                else -> BannerBlock(BannerKind.Warning, if (old == Outdated.App) Words.shellBannerClientTooOld() else Words.shellBannerInstanceTooOld(), place, button = Words.s43Details(), onButton = { send(ConversationAction.OpenUpdate) })
            }
        }
    }
}
private enum class NewsOfPage { Saved, Stop, Removed, Blocked, Away }

@Composable
private fun Header(state: ConversationState, isShort: Boolean, send: (ConversationAction) -> Unit, callIn: CallBar? = null) {
    val back = { send(ConversationAction.Back) }
    val call: (@Composable () -> Unit)? = callIn?.let { bar -> { HeaderCall(bar) { send(ConversationAction.OnCall(it)) } } }
    // Beside the call there is room for nothing else.
    fun List<HeaderAction>.besideCall() = if (call == null) this else emptyList()
    when (val place = state.place) {
        is Place.Channel -> PhoneHeader(
            place.name, back, sign = "# ", about = if (isShort) null else listOfNotNull(isolated(place.server), place.members?.let { Words.settingsRedesignMembersCountOther(it) }).joinToString(" · "), backName = Words.dAChannelBackToServer(place.server),
            call = call, isConversation = true, actions = listOf(
                HeaderAction(if (place.newThreads > 0) Words.fThreadsButtonThreadsNWithNew(place.newThreads) else Words.layoutHeaderThreads(), Icons.threads, isMarked = place.newThreads > 0) { send(ConversationAction.OpenThreads) },
                HeaderAction(Words.dAChannelChannelInfoAndMembers(), Icons.info) { send(ConversationAction.OpenInfo) },
            ).besideCall(),
        )
        // Of somebody who has left nobody knows how they are, and nobody can call them.
        is Place.Dm -> "@${isolated(place.person.handle)}".let { handle -> if ((state.field as? FieldState.Closed)?.reason is FieldClosed.HasLeft) PhoneHeader(
            place.person.name, back, about = if (isShort) null else handle, handle = handle.takeIf { !isShort }, person = place.person.copy(presence = Presence.Unknown), backName = Words.dEABackToMessages(), actions = callAndInfo(place.person.name, send).drop(1), isConversation = true,
        ) else if ((state.callBar?.place as? CallPlace.Dm)?.id == state.id) PhoneHeader(
            // In a call with them: the header says so, and offers no second way to call. Known by the conversation, never by a name, as two may share one.
            place.person.name, back, about = Words.k3DmDuringInACallWithYou().takeIf { !isShort }, handle = handle.takeIf { !isShort }, person = place.person, backName = Words.dEABackToMessages(),
            actions = callAndInfo(place.person.name, send).drop(1).besideCall(), call = call, aboutColor = Colors.liveText, isConversation = true,
        ) else PhoneHeader(place.person.name, back, about = place.about.takeIf { !isShort }, handle = handle.takeIf { !isShort }, person = place.person, backName = Words.dEABackToMessages(), actions = callAndInfo(place.person.name, send).besideCall(), call = call, isConversation = true) }
        // The way back leads to the message that started it, and so does what says where one is.
        is Place.Thread -> PhoneHeader(
            Words.threadTitle(), back, about = if (isShort) null else "# ${isolated(place.channel)} · ${isolated(place.server)}", saidAbout = "${isolated(place.channel)} · ${isolated(place.server)}",
            backName = Words.dAChannelBackToServer("#${isolated(place.channel)}"), onTitle = back, call = call,
        )
        is Place.Group -> PhoneHeader(place.title, back, about = if (isShort) null else Words.settingsRedesignSafetyCountOther(place.people), backName = Words.dEABackToMessages(), actions = callAndInfo(place.title, send).besideCall(), call = call, isConversation = true)
    }
}

@Composable
private fun callAndInfo(name: String, send: (ConversationAction) -> Unit) = listOf(
    HeaderAction(Words.dEACallName(name), Icons.call) { send(ConversationAction.Call) },
    HeaderAction(Words.dEAConversationInfo(), Icons.info) { send(ConversationAction.OpenInfo) },
)

@Composable
private fun Messages(state: ConversationState, once: Once<ConversationRow>, hold: Hold, send: (ConversationAction) -> Unit) = Box(Modifier.fillMaxSize().clipToBounds().semantics { isTraversalGroup = true }) {
    // Rows that were not there from the start come in softly.
    val waited = remember { state.content !is Content.Rows }
    when (val content = state.content) {
        is Content.Loading -> CentredPage { if (content.slow) Waiting(Words.s41CheckingWithTheServer(), Words.s41ThisIsTakingLongerThan()) else OlderLine() }
        Content.WaitsForConnection -> CentredPage { EmptyPage(icon = null, Words.shellLogWaiting(), if (state.field is FieldState.Closed) Words.d1MessagesShowOnceChecked() else Words.d1MessagesShowAsSoonAs()) }
        // Round 5 (R5-3): each failure in its own words, and only what can help is offered.
        is Content.Failed -> CentredPage { Failed(content, state, send) }
        is Content.WaitsForUpdate -> CentredPage { EmptyPage(icon = null, Words.s43WaitingForAnUpdate(), if (content.old == Outdated.App) Words.s43YourDirectMessagesStayReadable() else Words.s43MessagesShowOnceInstanceIs(isolated(content.instance))) }
        is Content.Rows ->
            // R5-3-waiting-to-be-let-back-in: out of the conversation, with nothing of it here yet.
            if (content.rows.isEmpty() && (state.field as? FieldState.Closed)?.reason == FieldClosed.WaitsToBeLetIn) CentredPage {
                WaitingPage(Words.s42WaitingThisPhoneIsWaitingTo(), "${Words.s42WaitingItRejoinsByItselfNobody()} ${Words.d1WaitingMessagesShowWhenItIs()}")
            }
            else if (content.rows.isEmpty() && content.joinedLater) CentredPage { EmptyPage(icon = null, Words.shellLogEmptyMade(), Words.d1MessagesSentBeforeThisDevice()) }
            // Where the first message will come.
            else if (content.rows.isEmpty()) BoxWithConstraints { Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).heightIn(min = maxHeight), Arrangement.Bottom) { Beginning(state.place, isAll = true) } }
            else MessageList(state.place, content, once, hold, hasNews = state.news != null, comesIn = waited, send)
    }
    NewsLine(state.news, send)
    ToastHost(if (hold.missed > hold.toldOf) Toast("${hold.missed}", Words.searchUnavailable()) else null, { hold.toldOf = hold.missed }, Modifier.align(Alignment.BottomCenter))
}

/** Why there are no messages, by R5-3: could not be loaded (the field stays), did not pass the check, refused. */
@Composable
private fun Failed(failed: Content.Failed, state: ConversationState, send: (ConversationAction) -> Unit) {
    val (channel, server) = (state.place as? Place.Channel)?.let { it.name to it.server } ?: ("" to "")
    val instance = isolated(state.id.instance.shown)
    when (failed.why) {
        is WhyFailed.Open -> EmptyPage(
            Icons.messages, Words.d1NotLoadedTheMessagesCouldNotBe(), Words.d1NotLoadedYouCanWriteNowIt(),
            button = Words.j1TryAgain().takeIf { failed.canRetry }, onButton = { send(ConversationAction.OpenAgain) }, kind = ButtonKind.Secondary,
        )
        WhyFailed.FeedInvalid -> EmptyPage(
            Icons.report, Words.d1NotPassedTheseMessagesDidNotPass(), Words.d1NotPassedDillaChecksWhatInstance(instance, isolated(channel)), more = Words.d1NotPassedIfItStaysLikeThis(),
            // The info page names the host (as the iPhone); a way to write to them is on the design list.
            button = Words.j1ContactTheHost(), onButton = { send(ConversationAction.OpenInfo) }, warns = true, kind = ButtonKind.Secondary,
        )
        WhyFailed.FeedRefused -> EmptyPage(Icons.refused, Words.d1RefusedInstanceRefusedTheMessages(instance), Words.d1RefusedTryingAgainDoesNotChange(isolated(server), isolated(channel)))
    }
}

/** The line comes and goes at once, and its words softly. It waits while the list moves or a finger is on it. */
@Composable
private fun TypingPart(typing: Typing?, hold: Hold) {
    var shown by remember { mutableStateOf(typing) }
    val light = remember { Animatable(if (typing == null) 0f else 1f) }
    val time = Dilla.tween<Float>(Motion.typingLine)
    LaunchedEffect(typing) {
        suspend fun isStill() = snapshotFlow { hold.isMoving }.first { !it }
        if (typing == null) { if (shown != null) light.animateTo(0f, time) } else if (shown == null) isStill()
        if (typing == null) isStill()
        shown = typing
        if (typing != null) light.animateTo(1f, time)
    }
    shown?.let { TypingLine(it, Modifier.graphicsLayer { alpha = light.value }) }
}

/** Always one line, and always as high: where a name is too long for it, the name is cut and not what it says. */
@Composable
fun TypingLine(typing: Typing, modifier: Modifier = Modifier) {
    val name = (typing as? Typing.One)?.let { isolated(it.name.cutTo(TYPING_NAME)) }
    val words = if (name == null) Words.typingMany() else Words.typingOne(name)
    val at = if (name == null) -1 else words.indexOf(name)
    val quiet = Dilla.colors.textQuiet
    Row(modifier.fillMaxWidth().height(typingHeight()).padding(start = Sizes.marginRow, end = Sizes.marginRow, bottom = Sizes.messagePaddingBottom).clearAndSetSemantics { text = AnnotatedString(plain(words)) }) {
        if (name == null || at < 0) DillaText(words, Type.extraSmall, color = quiet, shorten = Shortening.Name, maxLines = 1)
        else {
            if (at > 0) DillaText(words.take(at), Type.extraSmall, color = quiet, maxLines = 1)
            DillaText(name, Type.extraSmall, Modifier.weight(1f, fill = false), quiet, shorten = Shortening.Name, maxLines = 1)
            DillaText(words.drop(at + name.length), Type.extraSmall, color = quiet, maxLines = 1)
        }
    }
}
@Composable
private fun typingHeight(): Dp {
    val type = Type.extraSmall.at(Dilla.look.textFactor)
    return maxOf(Sizes.typingLineHeight, type.line.dp + Sizes.messagePaddingBottom)
}
/** So much of a name stands in the line: a long one would push out what it says. */
private const val TYPING_NAME = 24
private fun String.cutTo(count: Int): String = if (codePointCount(0, length) <= count) this else substring(0, offsetByCodePoints(0, count)).trimEnd() + "…"
