package chat.dilla.conversation

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.Measurable
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Constraints
import chat.dilla.components.AboveField
import chat.dilla.components.Announced
import chat.dilla.components.AttachSheet
import chat.dilla.components.CallBarView
import chat.dilla.components.CentredPage
import chat.dilla.components.ConnectionLineView
import chat.dilla.components.EmojiPicker
import chat.dilla.components.EmptyPage
import chat.dilla.components.FieldItself
import chat.dilla.components.HeaderAction
import chat.dilla.components.MessageSheet
import chat.dilla.components.PhoneHeader
import chat.dilla.components.Question
import chat.dilla.components.SheetAction
import chat.dilla.components.SheetOver
import chat.dilla.components.Suggestions
import chat.dilla.components.Waiting
import chat.dilla.components.WhoReacted
import chat.dilla.components.isLowWindow
import chat.dilla.components.rememberWriting
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.design.safeName
import chat.dilla.design.style
import chat.dilla.model.Editing
import chat.dilla.model.FieldAction
import chat.dilla.model.FieldState
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageActionKind
import chat.dilla.model.MessageRow
import chat.dilla.model.RemoteId
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

/** What people have written, and the field to write in. [onAction] is told with each action for which conversation it is: the app may have gone on to another meanwhile. */
@Composable
fun ConversationScreen(state: ConversationState, onAction: (of: RemoteId, ConversationAction) -> Unit) = key(state.id) { Page(state) { onAction(state.id, it) } }

@Composable
private fun Page(state: ConversationState, send: (ConversationAction) -> Unit) {
    val sheet = state.sheet?.takeIf { it.stands(state) }
    // Whoever answers or changes a message writes next. What a draft held before, or what becomes of it, is no reason to open the keyboard.
    var writesNext by remember { mutableStateOf(false) }
    val act = remember(send) { { action: ConversationAction ->
        if (action is ConversationAction.Act && action.action.let { it is MessageAction.Do && (it.kind == MessageActionKind.Reply || it.kind == MessageActionKind.Edit) }) writesNext = true
        send(action)
    } }
    if (writesNext) LaunchedEffect(Unit) { delay(ANSWERED_WITHIN); writesNext = false }
    SheetOver(sheet?.let { { Sheet(it, state, act) } }) { Conversation(state, writesNext && sheet == null, { writesNext = false }, act) }
}

/** The app shows what a tap has brought long before that, in milliseconds. */
private const val ANSWERED_WITHIN = 1000L

private fun ConversationState.message(id: String): MessageRow? = (content as? Content.Rows)?.rows?.firstNotNullOfOrNull { row -> (row as? ConversationRow.Message)?.message?.takeIf { it.id == id } }
/** Whether what it is about is still there, and can still be done. */
private fun ConversationSheet.stands(state: ConversationState): Boolean = when (this) {
    is ConversationSheet.Actions -> state.message(id)?.actions?.isNotEmpty() == true
    is ConversationSheet.AskDelete -> state.message(id)?.actions?.contains(MessageActionKind.Delete) == true
    is ConversationSheet.WhoReacted -> state.message(id)?.reactions?.isNotEmpty() == true
    is ConversationSheet.PickEmoji -> state.message(id)?.actions?.contains(MessageActionKind.React) == true
    is ConversationSheet.AskThrowAway -> (state.field as? FieldState.Open)?.let { it.editing is Editing.Failed && it.writing == writing } == true
    is ConversationSheet.Attach, is ConversationSheet.TooLarge -> true
}

/** [writesNext]: the field is to have the cursor, once it holds the answer or the change; [onWrites] is told. */
@Composable
private fun Conversation(state: ConversationState, writesNext: Boolean, onWrites: () -> Unit, send: (ConversationAction) -> Unit) {
    Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing)) {
        if (state.connection != null) ConnectionLineView(state.connection)
        val isShort = isShort()
        val onField = { action: FieldAction -> send(ConversationAction.Field(action)) }
        val suggestions = (state.field as? FieldState.Open)?.suggestions.orEmpty()
        val writing = rememberWriting(state.field, onField)
        val holds = (state.field as? FieldState.Open)?.run { reply != null || editing != null } == true
        LaunchedEffect(writesNext, holds) {
            if (!writesNext || !holds) return@LaunchedEffect
            writing?.focus?.requestFocus()
            onWrites()
        }
        // Told once for each list, and not again as it gets shorter.
        val offered = remember(suggestions.isEmpty()) { suggestions.size }
        Heard(suggestions.isEmpty(), if (offered > 0) Words.eNToPickFrom(offered) else null)
        Shared(
            Modifier.weight(1f),
            // A window that is low by itself has both in one line.
            header = { Header(state.place, isShort && !isLowWindow(), send) },
            messages = { Messages(state, send) },
            // Among the messages who is typing is a row of theirs.
            between = { Column { if ((state.content as? Content.Rows)?.rows.isNullOrEmpty()) state.seenTyping?.let { TypingLine(it) }; if (state.callBar != null) CallBarView(state.callBar, { send(ConversationAction.OnCall(it)) }) } },
            suggestions = { if (suggestions.isNotEmpty()) Suggestions(suggestions, Modifier.padding(start = Sizes.composerPadding, end = Sizes.composerPadding, bottom = Sizes.composerGap)) { writing?.pick(it) } },
            above = { AboveField(state.field, onField, Modifier.verticalScroll(rememberScrollState()), isShort) },
            field = { FieldItself(state.field, writing, onField) },
        )
    }
}

/** Whether little is left above the keyboard. It changes when that line is crossed, and not with each step of the keyboard. */
@Composable
private fun isShort(): Boolean {
    val (window, density, insets) = Triple(LocalWindowInfo.current, LocalDensity.current, WindowInsets.safeDrawing)
    val isShort by remember(window, density, insets) { derivedStateOf { with(density) { window.containerSize.height - insets.getTop(density) - insets.getBottom(density) < Sizes.lowWindow.roundToPx() } } }
    return isShort
}

/**
 * The height of the page, for all that wants some of it. The [field] comes first and is always whole. Then the first of what stands [above] it, as nobody may send without
 * seeing what they answer or change. Then the [header], which goes where not even one line of the conversation would be left, on its side with a keyboard: the phone's
 * own way back is still there. Then that line, then one of the [suggestions], then the rest above the field, which scrolls in what it gets, then more of the suggestions; the messages have the rest. What stands [between] goes while the suggestions
 * would have no room for one.
 */
@Composable
private fun Shared(
    modifier: Modifier, header: @Composable () -> Unit, messages: @Composable () -> Unit, between: @Composable () -> Unit, suggestions: @Composable () -> Unit, above: @Composable () -> Unit, field: @Composable () -> Unit,
) {
    val text = Type.body.style(Colors.text)
    Layout(listOf(header, messages, between, suggestions, above, field).map { part -> { Box(propagateMinConstraints = true) { part() } } }, modifier) { parts, room ->
        val (top, list, line, names, extra) = parts.map { it.single() }
        val wide = room.copy(minHeight = 0)
        fun Measurable.within(high: Int) = measure(wide.copy(maxHeight = high.coerceAtLeast(0)))
        val least = (text.fontSize.toPx() * text.lineHeight.value + Sizes.messagePaddingBottom.toPx() + Sizes.listPadding.toPx()).roundToInt()
        // The first of what stands over the field says what is answered or changed.
        val strip = minOf(extra.maxIntrinsicHeight(room.maxWidth), Sizes.touchTarget.roundToPx())
        // For that a field of several lines has fewer, and scrolls.
        val written = parts.last().single().within(maxOf(room.maxHeight - strip, (Sizes.largestField + Sizes.composerPadding).roundToPx()))
        val head = top.within(room.maxHeight)
        val hasHead = room.maxHeight - written.height - head.height >= least + strip
        val start = if (hasHead) head.height else 0
        val rest = (room.maxHeight - written.height - start).coerceAtLeast(0)
        val free = rest - minOf(least, (rest - strip).coerceAtLeast(0))
        val oneName = minOf(names.maxIntrinsicHeight(room.maxWidth), Sizes.touchTarget.roundToPx() * 3 / 2)
        val with = extra.within(maxOf(free - oneName, minOf(strip, free)))
        val middle = line.within(free - with.height)
        val hides = oneName > 0 && free - with.height - middle.height < oneName
        val listed = names.within(free - with.height - if (hides) 0 else middle.height)
        val fieldAt = room.maxHeight - written.height
        val withAt = fieldAt - with.height
        val listedAt = withAt - listed.height
        val end = listedAt - if (hides) 0 else middle.height
        val read = list.measure(Constraints.fixed(room.maxWidth, (end - start).coerceAtLeast(0)))
        layout(room.maxWidth, room.maxHeight) {
            if (hasHead) head.place(0, 0)
            read.place(0, start)
            if (!hides) middle.place(0, end)
            listed.place(0, listedAt)
            with.place(0, withAt)
            written.place(0, fieldAt)
        }
    }
}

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
            Words.eThrowChangeAway(), Words.eTheMessageStaysAsItWas(), SheetAction(Words.eKeepWriting(), onClick = close),
            SheetAction(Words.eThrowAway(), danger = true) { send(ConversationAction.ThrowChangeAway(sheet.writing)) }, close,
        )
        is ConversationSheet.PickEmoji -> EmojiPicker(sheet.state, { send(ConversationAction.OfEmoji(it)) }, close)
    }
}

@Composable
private fun Header(place: Place, isShort: Boolean, send: (ConversationAction) -> Unit) {
    val back = { send(ConversationAction.Back) }
    when (place) {
        is Place.Channel -> PhoneHeader(
            place.name, back, sign = "# ", about = if (isShort) null else listOfNotNull(isolated(place.server), place.members?.let { Words.settingsRedesignMembersCountOther(it) }).joinToString(" · "), backName = Words.dAChannelBackToServer(place.server),
            actions = listOf(
                HeaderAction(Words.layoutHeaderThreads(), Icons.threads) { send(ConversationAction.OpenThreads) },
                HeaderAction(Words.dAChannelChannelInfoAndMembers(), Icons.info) { send(ConversationAction.OpenInfo) },
            ),
        )
        is Place.Dm -> PhoneHeader(place.person.name, back, about = place.about.takeIf { !isShort }, person = place.person, backName = Words.dEABackToMessages(), actions = callAndInfo(place.person.name, send))
        is Place.Group -> PhoneHeader(place.title, back, about = if (isShort) null else Words.settingsRedesignSafetyCountOther(place.people), backName = Words.dEABackToMessages(), actions = callAndInfo(place.title, send))
    }
}

@Composable
private fun callAndInfo(name: String, send: (ConversationAction) -> Unit) = listOf(
    HeaderAction(Words.dEACallName(name), Icons.call) { send(ConversationAction.Call) },
    HeaderAction(Words.dEAConversationInfo(), Icons.info) { send(ConversationAction.OpenInfo) },
)

@Composable
private fun Messages(state: ConversationState, send: (ConversationAction) -> Unit) = Box(Modifier.fillMaxSize().clipToBounds().semantics { isTraversalGroup = true }) {
    // Rows that were not there from the start come in softly.
    val waited = remember { state.content !is Content.Rows }
    when (val content = state.content) {
        is Content.Loading -> CentredPage { if (content.slow) Waiting(Words.s41CheckingWithTheServer(), Words.s41ThisIsTakingLongerThan()) else Waiting(Words.shellLogLoading()) }
        Content.WaitsForConnection -> CentredPage { EmptyPage(icon = null, Words.shellLogWaiting(), if (state.field is FieldState.Closed) Words.d1MessagesShowOnceChecked() else Words.d1MessagesShowAsSoonAs()) }
        is Content.Rows ->
            if (content.rows.isEmpty()) CentredPage { EmptyPage(icon = null, Words.shellLogEmptyMade(), if (content.joinedLater) Words.d1MessagesSentBeforeThisDevice() else null) }
            else MessageList(state.place, content, state.seenTyping, hasNews = state.news != null, comesIn = waited, send)
    }
    HeardMessages(state.content)
    // Whoever hears the page has no other way to know that it goes on.
    val slow = (state.content as? Content.Loading)?.slow == true
    val wasSlow = remember { slow }
    Announced(if (slow && !wasSlow) Words.s41CheckingWithTheServer() else null)
    NewsLine(state.news, send)
}

@Composable
fun TypingLine(typing: Typing) = DillaText(
    when (typing) { is Typing.One -> Words.typingOne(isolated(typing.name.cutTo(TYPING_NAME))); Typing.Many -> Words.typingMany() },
    Type.extraSmall, Modifier.padding(start = Sizes.marginRow, end = Sizes.marginRow, bottom = Sizes.messagePaddingBottom), Dilla.colors.textQuiet,
)
/** So much of a name stands in the line: a long one would push out what it says. */
private const val TYPING_NAME = 24
private fun String.cutTo(count: Int): String = if (codePointCount(0, length) <= count) this else substring(0, offsetByCodePoints(0, count)).trimEnd() + "…"
