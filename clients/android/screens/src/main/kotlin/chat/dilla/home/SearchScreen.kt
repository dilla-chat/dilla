package chat.dilla.home

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import chat.dilla.components.BannerBlock
import chat.dilla.components.CentredPage
import chat.dilla.components.EmptyPage
import chat.dilla.components.Filters
import chat.dilla.components.FoundRow
import chat.dilla.components.GroupLabel
import chat.dilla.components.Heard
import chat.dilla.components.HitRow
import chat.dilla.components.SearchField
import chat.dilla.components.Spinner
import chat.dilla.components.TextButton
import chat.dilla.components.itemOfList
import chat.dilla.components.lineBelow
import chat.dilla.components.listOfItems
import chat.dilla.components.once
import chat.dilla.components.rememberStill
import chat.dilla.components.rows
import chat.dilla.components.stacks
import chat.dilla.components.unspoken
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.model.BannerKind
import chat.dilla.model.Person

/** Channels, people and messages that this phone holds. */
@Composable
fun SearchScreen(state: SearchState, send: (SearchAction) -> Unit) = Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing)) {
    Row(Modifier.fillMaxWidth().padding(start = Sizes.marginRow, top = Sizes.searchHeaderPadding, end = Sizes.rowPreviewGap, bottom = Sizes.searchHeaderPadding), Arrangement.spacedBy(Sizes.rowPreviewGap), Alignment.CenterVertically) {
        SearchField(Words.signalSettingsKeyboardSearch(), state.query, { send(SearchAction.Search(it)) }, Modifier.weight(1f))
        TextButton(Words.adminCancel(), { send(SearchAction.Cancel) }, beside = Sizes.fieldPadding)
    }
    BoxWithConstraints(Modifier.weight(1f)) {
        val isLow = maxHeight < Sizes.foundRow * (if (Dilla.look.stacks) LARGE_ROWS else ROWS)
        Column {
            if (!isLow) Scopes(state, send)
            val instead = when { state.isTooLong -> Words.g5ThisSearchTextIsToo(); state.foundNothing -> Words.searchEmpty(isolated(state.query.trim())); else -> null }
            Box(Modifier.weight(1f).semantics { isTraversalGroup = true }) {
                if (instead != null) CentredPage {
                    if (isLow) Scopes(state, send)
                    EmptyPage(Icons.search, instead, if (state.isTooLong || state.since == null) Words.searchNote() else Words.g5ThisPhoneHoldsMessagesSince(state.since))
                } else Results(state, isLow, send)
                // Over the page: what something else covers is not there for a reader.
                Told(state, instead)
            }
            if (instead == null && !isLow) Note()
        }
    }
}
/** So many rows high the page has to be under the field, for the filters, the foot and a few of them. Else the filters and the foot scroll with the rows. */
private const val ROWS = 6
private const val LARGE_ROWS = 9

@Composable
private fun Scopes(state: SearchState, send: (SearchAction) -> Unit) = Filters(
    state.scopes, state.scope, word = { it.word() }, { send(SearchAction.Choose(it)) },
    Modifier.fillMaxWidth().lineBelow(Dilla.colors.hairline).padding(horizontal = Sizes.marginRow, vertical = Sizes.rowPreviewGap),
)
@Composable
private fun Note() = DillaText(Words.searchNote(), Type.`interface`, Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.foundRowGap), Dilla.colors.textQuiet)

@Composable
private fun SearchScope.word(): String = when (this) {
    SearchScope.Everywhere -> Words.g5Everywhere()
    is SearchScope.Channel -> Words.g5InChannel(isolated(name))
    SearchScope.DirectMessages -> Words.g5DirectMessages()
    is SearchScope.ThisConversation -> Words.gInThisConversation()
}

private enum class Group { Channels, People, Messages }
/** What there is one of in the list. */
private enum class OnlyOne { Scopes, Searching, Failed, Most, Note }

/** What stands in the list, from the top down. [at]: which row of all that was found. */
private sealed interface SearchLine {
    val key: Any
    data class Only(override val key: OnlyOne) : SearchLine
    data class Label(val of: Group) : SearchLine { override val key get() = of }
    data class Channel(val found: FoundChannel, val at: Int) : SearchLine { override val key get() = Group.Channels to found.id.key }
    data class Somebody(val person: Person, val at: Int) : SearchLine { override val key get() = Group.People to person.id.key }
    data class Message(val hit: Hit, val at: Int) : SearchLine { override val key get() = Group.Messages to hit.id.key }
}
private fun SearchState.lines(isLow: Boolean): List<SearchLine> = buildList {
    if (isLow) add(SearchLine.Only(OnlyOne.Scopes))
    if (asks) {
        val (channels, people, hits) = Triple(channels.once { it.id.key }.rows, people.once { it.id.key }.rows, messages.hits.once { it.id.key }.rows)
        if (messages.stage == SearchStage.Searching) add(SearchLine.Only(OnlyOne.Searching))
        if (messages.stage == SearchStage.Failed) add(SearchLine.Only(OnlyOne.Failed))
        if (channels.isNotEmpty()) add(SearchLine.Label(Group.Channels))
        channels.mapIndexedTo(this) { at, it -> SearchLine.Channel(it, at) }
        if (people.isNotEmpty()) add(SearchLine.Label(Group.People))
        people.mapIndexedTo(this) { at, it -> SearchLine.Somebody(it, channels.size + at) }
        if (hits.isNotEmpty()) add(SearchLine.Label(Group.Messages))
        hits.mapIndexedTo(this) { at, it -> SearchLine.Message(it, channels.size + people.size + at) }
        if (messages.stage == SearchStage.Ended && messages.hits.size >= SearchState.MOST) add(SearchLine.Only(OnlyOne.Most))
    }
    if (isLow) add(SearchLine.Only(OnlyOne.Note))
}

/** The three groups, under a word on messages that are on their way or did not come. That word comes and goes: not while a finger is on a row. */
@Composable
private fun Results(state: SearchState, isLow: Boolean, send: (SearchAction) -> Unit) {
    val still = rememberStill(remember(state, isLow) { state.lines(isLow).once { it.key } })
    // What is found for another text, or in another place, begins at the top.
    val question = state.query.trim() to state.scope
    val asked = remember { arrayOf<Any>(question) }
    SideEffect { if (asked[0] != question) { asked[0] = question; still.list.requestScrollToItem(0) } }
    LazyColumn(Modifier.fillMaxSize().then(still.touch).listOfItems(if (state.asks) state.found else 0), still.list) {
        // A person is drawn as a channel is.
        rows(still, type = { if (it is SearchLine.Somebody) SearchLine.Channel::class else it::class }) { _, line ->
            when (line) {
                is SearchLine.Only -> when (line.key) {
                    OnlyOne.Scopes -> Scopes(state, send)
                    OnlyOne.Searching -> Searching()
                    OnlyOne.Failed -> BannerBlock(BannerKind.Error, Words.searchFailed(), Modifier.padding(start = Sizes.marginBanner, top = Sizes.bannerMarginTop, end = Sizes.marginBanner), button = Words.j1TryAgain(), isTold = true, onButton = { send(SearchAction.TryAgain) })
                    OnlyOne.Most -> DillaText(Words.g5TheNewestNAreShown(SearchState.MOST), Type.`interface`, Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.foundRowGap), Dilla.colors.textQuiet)
                    OnlyOne.Note -> Note()
                }
                is SearchLine.Label -> GroupLabel(when (line.of) { Group.Channels -> Words.searchGroupChannels(); Group.People -> Words.searchGroupPeople(); Group.Messages -> Words.searchGroup() })
                is SearchLine.Channel -> line.found.run { FoundRow(name, server, state.query, { send(SearchAction.OpenChannel(id)) }, Modifier.itemOfList(line.at), before = if (isVoice) "" else "# ") }
                is SearchLine.Somebody -> line.person.run { FoundRow(name, "@$handle", state.query, { send(SearchAction.OpenPerson(id)) }, Modifier.itemOfList(line.at)) }
                is SearchLine.Message -> HitRow(line.hit, state.query, { send(SearchAction.OpenMessage(line.hit.id)) }, Modifier.itemOfList(line.at))
            }
        }
    }
}
/**
 * What a reader hears of the search: that it goes on, and once how much it found, or what the page says [instead]. It is one place whose words change, as only that is sure to be heard.
 * What stands on the page as well goes from here after a while, so that whoever goes through the page meets it once.
 */
@Composable
private fun Told(state: SearchState, instead: String?) {
    val stage = state.messages.stage
    val found = remember(state.query.trim(), state.scope, stage) { state.found }
    val words = instead ?: if (!state.asks) null else when (stage) { SearchStage.Searching -> Words.searchLoading(); SearchStage.Ended -> Words.settingsRedesignSearchResultsOther(found); SearchStage.Failed -> Words.searchFailed() }
    Heard(words, words, stays = instead == null && stage != SearchStage.Failed)
}

@Composable
private fun Searching() = Row(Modifier.fillMaxWidth().padding(horizontal = Sizes.marginRow, vertical = Sizes.rowGap).unspoken(), Arrangement.spacedBy(Sizes.connectionGap), Alignment.CenterVertically) {
    Spinner()
    DillaText(Words.searchLoading(), Type.interfaceLarge, Modifier.unspoken(), color = Dilla.colors.textQuiet)
}
