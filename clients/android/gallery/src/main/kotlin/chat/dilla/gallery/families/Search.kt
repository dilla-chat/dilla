package chat.dilla.gallery

import androidx.compose.runtime.Composable
import chat.dilla.home.FoundChannel
import chat.dilla.home.Hit
import chat.dilla.home.HitAuthor
import chat.dilla.home.HitPlace
import chat.dilla.home.SearchAction
import chat.dilla.home.SearchAnswer
import chat.dilla.home.SearchScope
import chat.dilla.home.SearchScreen
import chat.dilla.home.SearchStage
import chat.dilla.home.SearchState

private val inGeneral = SearchScope.Channel(idOf(Cast.Channels.general), Cast.Channels.general)
private val hits = listOf(
    Hit(idOf("hit-loot"), HitAuthor.Named(Cast.mira.name), HitPlace.Channel(Cast.Channels.general), "20:11", excerptOf(Cast.Messages.mapInLoot)),
    Hit(idOf("hit-home"), HitAuthor.Named(Cast.mira.name), HitPlace.Direct, "20:12", excerptOf(Cast.Messages.sendTheMap)),
    Hit(idOf("hit-found"), HitAuthor.You, HitPlace.Direct, "20:16", excerptOf(Cast.Messages.foundIt)),
)
internal val search = SearchState(
    "map", listOf(SearchScope.Everywhere, inGeneral, SearchScope.DirectMessages), SearchScope.Everywhere,
    listOf(FoundChannel(idOf(Cast.Channels.maps), Cast.Channels.maps, Cast.midgard.name)), listOf(Cast.maple.person()), SearchAnswer("map", SearchScope.Everywhere, hits, SearchStage.Ended), since = null,
)
private fun SearchState.with(hits: List<Hit>, stage: SearchStage = SearchStage.Ended) = copy(answer = SearchAnswer(query, scope, hits, stage))
private val nothing = search.copy(channels = emptyList(), people = emptyList()).with(emptyList())
private val inThisOne = SearchScope.ThisConversation(idOf("dm-mira"))

private fun afterOn(state: SearchState, action: SearchAction): SearchState = when (action) {
    is SearchAction.Search -> if (action.query.isNotBlank() && search.query.startsWith(action.query.lowercase())) search.copy(query = action.query, scopes = state.scopes, scope = state.scope).with(hits) else nothing.copy(query = action.query, scopes = state.scopes, scope = state.scope).with(emptyList())
    is SearchAction.Choose -> state.copy(scope = action.scope).with(state.answer.hits)
    SearchAction.TryAgain -> state.with(hits)
    else -> state
}
/** [isTold]: what the page says is told as it comes as well, and only there after a while. */
private fun search(id: String, state: SearchState, isTold: Boolean = false) = fixture(id, state, after = if (isTold) TOLD else 0, next = ::afterOn) { shown, send -> SearchScreen(shown, send) }

private const val TOLD = 5000

internal val searchFixtures = listOf(
    search("G-3.1", search),
    search("G-3.2", nothing.copy(query = "bridge troll", scope = inGeneral, since = Cast.times[4]).with(emptyList()), isTold = true),
    search("States-G-3:state=searching", search.with(emptyList(), SearchStage.Searching)),
    search("States-G-3:state=failed", search.with(emptyList(), SearchStage.Failed), isTold = true),
    search("States-G-3:state=gone", search.with(listOf(hits[0].copy(excerpt = null)) + hits.drop(1))),
    search("States-G-3:state=toolong", nothing.copy(query = "rope, torches, snacks, shields, maps, keys, bread, beer and a troll"), isTold = true),
    search("States-G-3:state=conversation", nothing.copy(query = "", scopes = listOf(SearchScope.Everywhere, inThisOne, SearchScope.DirectMessages), scope = inThisOne)),
)

@Composable
internal fun SearchPage(onto: (SearchAction) -> Unit) = Shown("search", nothing.copy(query = ""), ::afterOn) { state, send -> SearchScreen(state) { send(it); onto(it) } }
