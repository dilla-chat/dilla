package chat.dilla.conversation

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import chat.dilla.components.CallBarView
import chat.dilla.components.CentredPage
import chat.dilla.components.ConnectionLineView
import chat.dilla.components.EmptyPage
import chat.dilla.components.HeaderAction
import chat.dilla.components.MessageField
import chat.dilla.components.PhoneHeader
import chat.dilla.components.Waiting
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated

/** What people have written, and the field to write in. */
@Composable
fun ConversationScreen(state: ConversationState, send: (ConversationAction) -> Unit) =
    Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing)) {
        if (state.connection != null) ConnectionLineView(state.connection)
        Header(state.place, send)
        Messages(state, send)
        state.seenTyping?.let { TypingLine(it) }
        if (state.callBar != null) CallBarView(state.callBar, { send(ConversationAction.OnCall(it)) })
        MessageField(state.field, { send(ConversationAction.Field(it)) })
    }

@Composable
private fun Header(place: Place, send: (ConversationAction) -> Unit) {
    val back = { send(ConversationAction.Back) }
    when (place) {
        is Place.Channel -> PhoneHeader(
            place.name, back, sign = "# ", about = listOfNotNull(place.server, place.members?.let { Words.settingsRedesignMembersCountOther(it) }).joinToString(" · "), backName = Words.dAChannelBackToServer(place.server),
            actions = listOf(
                HeaderAction(Words.layoutHeaderThreads(), Icons.threads) { send(ConversationAction.OpenThreads) },
                HeaderAction(Words.dAChannelChannelInfoAndMembers(), Icons.info) { send(ConversationAction.OpenInfo) },
            ),
        )
        is Place.Dm -> PhoneHeader(place.person.name, back, about = place.about, person = place.person, backName = Words.dEABackToMessages(), actions = callAndInfo(place.person.name, send))
        is Place.Group -> PhoneHeader(place.title, back, about = Words.settingsRedesignSafetyCountOther(place.people), backName = Words.dEABackToMessages(), actions = callAndInfo(place.title, send))
    }
}

@Composable
private fun callAndInfo(name: String, send: (ConversationAction) -> Unit) = listOf(
    HeaderAction(Words.dEACallName(name), Icons.call) { send(ConversationAction.Call) },
    HeaderAction(Words.dEAConversationInfo(), Icons.info) { send(ConversationAction.OpenInfo) },
)

@Composable
private fun ColumnScope.Messages(state: ConversationState, send: (ConversationAction) -> Unit) = Box(Modifier.weight(1f).clipToBounds().semantics { isTraversalGroup = true }) {
    // Rows that were not there from the start come in softly.
    val waited = remember { state.content !is Content.Rows }
    when (val content = state.content) {
        is Content.Loading -> CentredPage { if (content.slow) Waiting(Words.s41CheckingWithTheServer(), Words.s41ThisIsTakingLongerThan()) else Waiting(Words.shellLogLoading()) }
        Content.WaitsForConnection -> CentredPage { EmptyPage(icon = null, Words.shellLogWaiting(), Words.d1MessagesShowAsSoonAs()) }
        is Content.Rows ->
            if (content.rows.isEmpty()) CentredPage { EmptyPage(icon = null, Words.shellLogEmptyMade(), if (content.joinedLater) Words.d1MessagesSentBeforeThisDevice() else null) }
            else MessageList(state.place, content, comesIn = waited, send)
    }
    NewsLine(state.news, send)
}

@Composable
private fun TypingLine(typing: Typing) = DillaText(
    when (typing) { is Typing.One -> Words.typingOne(isolated(typing.name)); Typing.Many -> Words.typingMany() },
    Type.extraSmall, Modifier.padding(start = Sizes.marginRow, end = Sizes.marginRow, bottom = Sizes.messagePaddingBottom), Dilla.colors.textQuiet,
)
