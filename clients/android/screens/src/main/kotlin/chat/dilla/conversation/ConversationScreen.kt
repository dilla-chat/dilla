package chat.dilla.conversation

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Constraints
import chat.dilla.components.Announced
import chat.dilla.components.AttachSheet
import chat.dilla.components.CallBarView
import chat.dilla.components.CentredPage
import chat.dilla.components.ConnectionLineView
import chat.dilla.components.EmojiPicker
import chat.dilla.components.EmptyPage
import chat.dilla.components.HeaderAction
import chat.dilla.components.MessageField
import chat.dilla.components.PhoneHeader
import chat.dilla.components.Question
import chat.dilla.components.SheetAction
import chat.dilla.components.SheetOver
import chat.dilla.components.Suggestions
import chat.dilla.components.Waiting
import chat.dilla.components.isLowWindow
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
import chat.dilla.model.FieldAction
import chat.dilla.model.FieldState
import kotlin.math.roundToInt

/** What people have written, and the field to write in. */
@Composable
fun ConversationScreen(state: ConversationState, send: (ConversationAction) -> Unit) = key(state.id) { Page(state, send) }

@Composable
private fun Page(state: ConversationState, send: (ConversationAction) -> Unit) = SheetOver(state.sheet?.let { sheet -> { Sheet(sheet, send) } }) {
    Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing)) {
        if (state.connection != null) ConnectionLineView(state.connection)
        val isShort = isShort()
        // A window that is low by itself has both in one line.
        Header(state.place, isShort && !isLowWindow(), send)
        val onField = { action: FieldAction -> send(ConversationAction.Field(action)) }
        val suggestions = (state.field as? FieldState.Open)?.suggestions.orEmpty()
        Shared(
            Modifier.weight(1f),
            messages = { Messages(state, send) },
            // Among the messages who is typing is a row of theirs.
            between = { Column { if ((state.content as? Content.Rows)?.rows.isNullOrEmpty()) state.seenTyping?.let { TypingLine(it) }; if (state.callBar != null) CallBarView(state.callBar, { send(ConversationAction.OnCall(it)) }) } },
            suggestions = { if (suggestions.isNotEmpty()) Suggestions(suggestions, Modifier.padding(start = Sizes.composerPadding, end = Sizes.composerPadding, bottom = Sizes.composerGap)) { onField(FieldAction.Pick(it)) } },
            field = { MessageField(state.field, onField, isShort = isShort, suggests = false) },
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
 * The height below the header, for all that wants some of it. The field comes first, then one line of the conversation, then [suggestions] as far as there is room, and the
 * messages have the rest. What stands [between] goes while the suggestions would have no room for one row.
 */
@Composable
private fun Shared(modifier: Modifier, messages: @Composable () -> Unit, between: @Composable () -> Unit, suggestions: @Composable () -> Unit, field: @Composable () -> Unit) {
    val text = Type.body.style(Colors.text)
    Layout(listOf(messages, between, suggestions, field).map { part -> { Box(propagateMinConstraints = true) { part() } } }, modifier) { (first, second, third, last), room ->
        val wide = room.copy(minHeight = 0)
        val least = (text.fontSize.toPx() * text.lineHeight.value + Sizes.messagePaddingBottom.toPx() + Sizes.listPadding.toPx()).roundToInt()
        fun within(high: Int) = wide.copy(maxHeight = high.coerceAtLeast(0))
        val written = last.single().measure(within(room.maxHeight - least))
        val middle = second.single().measure(within(room.maxHeight - least - written.height))
        val free = room.maxHeight - least - written.height
        val row = Sizes.touchTarget.roundToPx()
        val hides = third.single().maxIntrinsicHeight(room.maxWidth) > 0 && free - middle.height < row
        val listed = third.single().measure(within(if (hides) free else free - middle.height))
        val above = room.maxHeight - written.height - listed.height - if (hides) 0 else middle.height
        val read = first.single().measure(Constraints.fixed(room.maxWidth, above.coerceAtLeast(0)))
        layout(room.maxWidth, room.maxHeight) {
            read.place(0, 0)
            if (!hides) middle.place(0, above)
            listed.place(0, room.maxHeight - written.height - listed.height)
            written.place(0, room.maxHeight - written.height)
        }
    }
}

@Composable
private fun Sheet(sheet: ConversationSheet, send: (ConversationAction) -> Unit) {
    val close = { send(ConversationAction.CloseSheet) }
    when (sheet) {
        is ConversationSheet.Attach -> AttachSheet({ send(ConversationAction.Attach(it)) }, close, if (sheet.cameraIsOpen) null else ({ send(ConversationAction.OpenSettings) }))
        is ConversationSheet.TooLarge -> {
            val name = Words.e3NameIsSize(isolated(safeName(sheet.name, Words.shellAttachmentUnnamed())), sheet.size)
            val leaves = SheetAction(Words.e3DontSendIt(), onClick = close)
            if (sheet.smaller == null) Question(name, Words.shellTrayOverLimitToast(), leaves, other = null, close)
            else Question(name, "${Words.shellTrayOverLimitToast()}. ${Words.e3ASmallerVersionLooksLess()}", SheetAction(Words.e3SendASmallerVersionAbout(sheet.smaller)) { send(ConversationAction.SendSmaller(sheet.file)) }, leaves, close)
        }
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
