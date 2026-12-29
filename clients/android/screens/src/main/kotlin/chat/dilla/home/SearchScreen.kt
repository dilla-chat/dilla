package chat.dilla.home

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import chat.dilla.components.BannerBlock
import chat.dilla.components.CentredPage
import chat.dilla.components.EmptyPage
import chat.dilla.components.Filters
import chat.dilla.components.FoundRow
import chat.dilla.components.GroupLabel
import chat.dilla.components.HitRow
import chat.dilla.components.SearchField
import chat.dilla.components.Spinner
import chat.dilla.components.TextButton
import chat.dilla.components.itemOfList
import chat.dilla.components.lineBelow
import chat.dilla.components.listOfItems
import chat.dilla.components.stacks
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.model.BannerKind
import chat.dilla.model.Loadable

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
            if (state.foundNothing) CentredPage {
                if (isLow) Scopes(state, send)
                EmptyPage(Icons.search, Words.searchEmpty(isolated(state.query.trim())), if (state.since == null) Words.searchNote() else Words.g5ThisPhoneHoldsMessagesSince(state.since), Modifier.semantics { liveRegion = LiveRegionMode.Polite })
            } else {
                Results(state, isLow, send)
                if (!isLow) Note()
            }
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

/** The three groups. A word on messages that are on their way, or did not come, stands where they will. */
@Composable
private fun ColumnScope.Results(state: SearchState, isLow: Boolean, send: (SearchAction) -> Unit) {
    val hits = (state.messages as? Loadable.Ready)?.value.orEmpty()
    val asked = state.query.isNotBlank()
    LazyColumn(Modifier.weight(1f).fillMaxWidth().semantics { isTraversalGroup = true }.listOfItems(if (asked) state.channels.size + state.people.size + hits.size else 0)) {
        if (isLow) item(key = "scopes", contentType = SearchAction.Choose::class) { Scopes(state, send) }
        if (asked) rows(state, hits, send)
        if (isLow) item(key = "note", contentType = SearchAction.Cancel::class) { Note() }
    }
}
private fun LazyListScope.rows(state: SearchState, hits: List<Hit>, send: (SearchAction) -> Unit) {
    val messages = state.messages
    val people = state.channels.size
    val first = people + state.people.size
    if (messages == Loadable.Loading) item(key = "loading", contentType = Loadable.Loading::class) { Searching() }
    if (messages == Loadable.Failed) item(key = "failed", contentType = Loadable.Failed::class) {
        BannerBlock(BannerKind.Error, Words.searchFailed(), Modifier.padding(start = Sizes.marginBanner, top = Sizes.bannerMarginTop, end = Sizes.marginBanner), button = Words.j1TryAgain(), onButton = { send(SearchAction.TryAgain) })
    }
    if (state.channels.isNotEmpty()) label(Group.Channels) { Words.searchGroupChannels() }
    itemsIndexed(state.channels, key = { _, it -> Pair(Group.Channels, it.id.key) }, contentType = { _, _ -> FoundChannel::class }) { at, it ->
        FoundRow(it.name, it.server, state.query, { send(SearchAction.OpenChannel(it.id)) }, Modifier.itemOfList(at), before = "# ")
    }
    if (state.people.isNotEmpty()) label(Group.People) { Words.searchGroupPeople() }
    itemsIndexed(state.people, key = { _, it -> Pair(Group.People, it.id.key) }, contentType = { _, _ -> FoundChannel::class }) { at, it ->
        FoundRow(it.name, "@${it.handle}", state.query, { send(SearchAction.OpenPerson(it.id)) }, Modifier.itemOfList(people + at))
    }
    if (hits.isNotEmpty()) label(Group.Messages) { Words.searchGroup() }
    itemsIndexed(hits, key = { _, it -> Pair(Group.Messages, it.id.key) }, contentType = { _, _ -> Hit::class }) { at, it ->
        HitRow(it, state.query, { send(SearchAction.OpenMessage(it.id)) }, Modifier.itemOfList(first + at))
    }
}
private fun LazyListScope.label(key: Group, text: @Composable () -> String) = item(key, contentType = SearchScope::class) { GroupLabel(text()) }

@Composable
private fun Searching() = Row(Modifier.fillMaxWidth().padding(horizontal = Sizes.marginRow, vertical = Sizes.rowGap).semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }, Arrangement.spacedBy(Sizes.connectionGap), Alignment.CenterVertically) {
    Spinner()
    DillaText(Words.searchLoading(), Type.interfaceLarge, color = Dilla.colors.textQuiet)
}
