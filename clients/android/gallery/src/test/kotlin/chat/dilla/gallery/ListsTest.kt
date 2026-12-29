package chat.dilla.gallery

import androidx.compose.runtime.Composable
import androidx.compose.ui.test.hasScrollToIndexAction
import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationSheet
import chat.dilla.conversation.Pin
import chat.dilla.conversation.ThreadRow
import chat.dilla.conversation.ThreadStart
import chat.dilla.conversation.ThreadsScreen
import chat.dilla.conversation.ThreadsState
import chat.dilla.home.ActivityScreen
import chat.dilla.home.DmsScreen
import chat.dilla.home.HomeRows
import chat.dilla.home.HomeScreen
import chat.dilla.home.NewDmScreen
import chat.dilla.home.SearchScreen
import chat.dilla.home.ServersState
import chat.dilla.model.Loadable
import org.junit.Assert.assertEquals
import org.junit.Test

/** The rows come from several instances and lists, and one of them can come twice. A list would end the app at the second. */
class ListsTest : OnPhone(home) {
    /** Nobody sees or hears anything of it: not in the rows, not in what counts them. */
    private fun twiceIsOnce(screen: @Composable (twice: Boolean) -> Unit) {
        val heard = listOf(false, true).map { twice ->
            var all: Any? = null
            show({ screen(twice) }) { all = said() to compose.onAllNodes(hasScrollToIndexAction()).fetchSemanticsNodes().map { it.asAndroidAsks(compose)?.collectionInfo?.rowCount } }
            all
        }
        assertEquals(heard[0], heard[1])
    }
    /** The same two, and all of them once more at the end. */
    private fun <T> List<T>.with(twice: Boolean) = if (twice) take(1) + this + this else this

    @Test fun inHome() = twiceIsOnce { twice -> HomeScreen(main.copy(rows = HomeRows.Ready((main.rows as HomeRows.Ready).rows.with(twice)))) {} }
    @Test fun inTheListOfServers() = twiceIsOnce { twice -> HomeScreen(main.copy(servers = ServersState(servers.groups.map { it.copy(servers = it.servers.with(twice)) }.with(twice)))) {} }
    @Test fun inMessages() = twiceIsOnce { twice -> DmsScreen(dms.copy(rows = Loadable.Ready((dms.rows as Loadable.Ready).value.with(twice)))) {} }
    @Test fun inWhomToWriteTo() = twiceIsOnce { twice -> NewDmScreen(whom.copy(people = Loadable.Ready((whom.people as Loadable.Ready).value.with(twice)))) {} }

    /** What is new can stand among the earlier ones as well. */
    @Test fun inActivity() {
        val fresh = (activity.fresh as Loadable.Ready).value
        // With none of its own, not even the word over the earlier ones stands there.
        for (earlier in listOf(activity.earlier, emptyList())) twiceIsOnce { twice ->
            ActivityScreen(activity.copy(fresh = Loadable.Ready(fresh.with(twice)), earlier = (if (twice) fresh else emptyList()) + earlier.with(twice))) {}
        }
    }
    @Test fun inSearch() = twiceIsOnce { twice ->
        SearchScreen(search.copy(channels = search.channels.with(twice), people = search.people.with(twice), answer = search.answer.copy(hits = search.answer.hits.with(twice)))) {}
    }
    @Test fun inWhatIsPinned() = twiceIsOnce { twice ->
        val pins = listOf("a", "b").map { Pin(it, Cast.mira.person(), "Mon 18:02", excerptOf("text of $it")) }
        ConversationScreen(channel.copy(sheet = ConversationSheet.Pins(Loadable.Ready(pins.with(twice))))) { _, _ -> }
    }
    @Test fun inTheListOfThreads() = twiceIsOnce { twice ->
        val threads = listOf("a", "b").map { ThreadRow(it, ThreadStart.Said(Cast.mira.person(), "20:11", excerptOf("text of $it")), null, 2, "20:14") }
        ThreadsScreen(ThreadsState(idOf("room-1"), "general", "Midgard Crew", Loadable.Ready(threads.with(twice)))) {}
    }
    @Test fun inAConversation() = twiceIsOnce { twice ->
        val rows = channel.content as Content.Rows
        ConversationScreen(channel.copy(content = rows.copy(rows = rows.rows.with(twice)))) { _, _ -> }
    }
}
