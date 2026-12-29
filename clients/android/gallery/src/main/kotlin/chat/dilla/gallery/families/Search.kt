package chat.dilla.gallery

import androidx.compose.runtime.Composable
import chat.dilla.home.FoundChannel
import chat.dilla.home.Hit
import chat.dilla.home.SearchAction
import chat.dilla.home.SearchScope
import chat.dilla.home.SearchScreen
import chat.dilla.home.SearchState
import chat.dilla.model.Loadable

private val inGeneral = SearchScope.Channel(idOf(Cast.Channels.general), Cast.Channels.general)
private val hits = listOf(
    Hit(idOf("hit-loot"), Cast.mira.name, Cast.Channels.general, "20:11", excerptOf(Cast.Messages.mapInLoot)),
    Hit(idOf("hit-home"), Cast.mira.name, channel = null, "20:12", excerptOf(Cast.Messages.sendTheMap)),
    Hit(idOf("hit-found"), author = null, channel = null, "20:16", excerptOf(Cast.Messages.foundIt)),
)
internal val search = SearchState(
    "map", listOf(SearchScope.Everywhere, inGeneral, SearchScope.DirectMessages), SearchScope.Everywhere,
    listOf(FoundChannel(idOf(Cast.Channels.maps), Cast.Channels.maps, Cast.midgard.name)), listOf(Cast.maple.person()), Loadable.Ready(hits), since = null,
)
private val nothing = search.copy(channels = emptyList(), people = emptyList(), messages = Loadable.Ready(emptyList()))
private val inThisOne = SearchScope.ThisConversation(idOf("dm-mira"))

private fun afterOn(state: SearchState, action: SearchAction): SearchState = when (action) {
    is SearchAction.Search -> if (action.query.isNotBlank() && search.query.startsWith(action.query.lowercase())) search.copy(query = action.query, scopes = state.scopes, scope = state.scope) else nothing.copy(query = action.query, scopes = state.scopes, scope = state.scope)
    is SearchAction.Choose -> state.copy(scope = action.scope)
    SearchAction.TryAgain -> state.copy(messages = search.messages)
    else -> state
}
private fun search(id: String, state: SearchState) = fixture(id, state, next = ::afterOn) { shown, send -> SearchScreen(shown, send) }

internal val searchFixtures = listOf(
    search("G-3.1", search),
    search("G-3.2", nothing.copy(query = "bridge troll", scope = inGeneral, since = Cast.times[4])),
    search("States-G-3:state=searching", search.copy(messages = Loadable.Loading)),
    search("States-G-3:state=failed", search.copy(messages = Loadable.Failed)),
    search("States-G-3:state=gone", search.copy(messages = Loadable.Ready(listOf(hits[0].copy(excerpt = null)) + hits.drop(1)))),
    search("States-G-3:state=conversation", nothing.copy(query = "", scopes = listOf(SearchScope.Everywhere, inThisOne, SearchScope.DirectMessages), scope = inThisOne)),
)

@Composable
internal fun SearchPage(onto: (SearchAction) -> Unit) = Shown("search", nothing.copy(query = ""), ::afterOn) { state, send -> SearchScreen(state) { send(it); onto(it) } }
