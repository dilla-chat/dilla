package chat.dilla.gallery

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performTouchInput
import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationRow
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationSheet
import chat.dilla.conversation.Pin
import chat.dilla.conversation.ThreadRow
import chat.dilla.conversation.ThreadStart
import chat.dilla.conversation.ThreadsScreen
import chat.dilla.conversation.ThreadsState
import chat.dilla.gallery.Written.message
import chat.dilla.gallery.Written.text
import chat.dilla.home.ActivityPlace
import chat.dilla.home.ActivityRow
import chat.dilla.home.ActivityScreen
import chat.dilla.home.DmsScreen
import chat.dilla.home.HomeRows
import chat.dilla.home.HomeScreen
import chat.dilla.home.NewDmScreen
import chat.dilla.home.SearchScreen
import chat.dilla.home.ServersState
import chat.dilla.home.What
import chat.dilla.model.Loadable
import chat.dilla.model.ThreadChip
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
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
    /**
     * What has left the list keeps its room while a finger is there, but nothing of it can be pressed: neither by that finger as it lifts nor by another one. [words]: of the row that
     * leaves. [state]: with it, and then without it. [below]: from the lower edge of what is read, where the finger presses.
     */
    private fun <S : Any> whatHasGoneIsNotPressed(words: String, state: List<S>, below: Float = -60f, screen: @Composable (S, (Any) -> Unit) -> Unit) {
        val pressed = mutableListOf<Any>()
        var now by mutableStateOf(state[0])
        fun row() = stops().first { it.speech().any { words in it } }.boundsInRoot
        show({ screen(now) { pressed += it } }) {
            // So a finger does open it, and the place is right.
            val place = row().run { Offset(left + 120f, bottom + below) }
            compose.onRoot().performTouchInput { click(place) }
            compose.waitForIdle()
            assertEquals("$words is there to be pressed: $pressed", 1, pressed.size)
            pressed.clear()
            later()
            compose.onRoot().performTouchInput { down(0, place) }
            compose.runOnIdle { now = state[1] }
            compose.waitForIdle()
            assertTrue("${said()}", said().none { words in it })
            compose.onRoot().performTouchInput { down(1, place + Offset(10f, 0f)); advanceEventTime(50); up(1) }
            compose.waitForIdle()
            compose.onRoot().performTouchInput { up(0) }
            compose.waitForIdle()
            assertEquals(words, emptyList<Any>(), pressed)
        }
    }
    /** Whoever drags the list goes on doing it, also when the row below the finger goes, and also with a finger that comes down where it was. */
    @Test fun aDragGoesOnWhereARowHasGone() {
        val rows = (11..40).map { ThreadRow("$it", ThreadStart.Said(Cast.mira.person(), "20:11", excerptOf("thread $it")), null, 2, "20:14", unread = 0) }
        var now by mutableStateOf(rows)
        val pressed = mutableListOf<Any>()
        fun top(words: String) = stops().first { it.speech().any { said -> words in said } }.boundsInRoot
        for (another in listOf(false, true)) { now = rows; show({ ThreadsScreen(ThreadsState(idOf("room-1"), "general", "Midgard Crew", Loadable.Ready(now))) { pressed += it } }) {
            val (place, before) = top("thread 14").center to top("thread 15").top
            compose.onRoot().performTouchInput { down(0, place) }
            compose.runOnIdle { now = rows - rows[3] }
            compose.waitForIdle()
            val finger = if (another) 1 else 0
            if (another) compose.onRoot().performTouchInput { down(1, place); up(0) }
            compose.onRoot().performTouchInput { repeat(10) { advanceEventTime(20); moveBy(finger, Offset(0f, -20f)) } }
            compose.waitForIdle()
            assertTrue("another finger: $another, from $before to ${top("thread 15").top}", top("thread 15").top < before - 100)
            compose.onRoot().performTouchInput { up(finger) }
            compose.waitForIdle()
            assertEquals(emptyList<Any>(), pressed)
        } }
    }
    /** Neither a long press nor a swipe begins where a message has gone: both would be about nothing. */
    @Test fun aGoneMessageIsNeitherHeldNorAnswered() {
        val rows = listOf("the map", "the rope", "the key").map { ConversationRow.Message(message(it, Cast.mira.person(), "20:11", text(it))) }
        for (swipes in listOf(false, true)) {
            var now by mutableStateOf(rows)
            val done = mutableListOf<Any>()
            fun finger(which: Int, place: Offset) {
                compose.onRoot().performTouchInput { down(which, place); if (swipes) repeat(12) { advanceEventTime(20); moveBy(which, Offset(25f, 0f)) } else { move(1000) } }
                compose.mainClock.advanceTimeBy(1000)
                compose.onRoot().performTouchInput { up(which) }
                compose.waitForIdle()
            }
            show({ ConversationScreen(channel.copy(typing = null, content = Content.Rows(now))) { _, action -> if (action is ConversationAction.Act) done += action } }) {
                val place = stops().first { it.speech().any { "the rope" in it } }.boundsInRoot.center
                finger(0, place)
                assertEquals("it does so while it is there, swipes: $swipes", 1, done.size)
                done.clear()
                later()
                // Another finger holds the rows where they are.
                compose.onRoot().performTouchInput { down(0, Offset(place.x, 300f)) }
                compose.runOnIdle { now = rows - rows[1] }
                compose.waitForIdle()
                finger(1, place)
                assertEquals("swipes: $swipes", emptyList<Any>(), done)
                compose.onRoot().performTouchInput { up(0) }
            }
        }
    }
    @Test fun goneInMessages() {
        val rows = (dms.rows as Loadable.Ready).value
        whatHasGoneIsNotPressed("Björn", listOf(rows, rows.filter { "Björn" !in it.title }).map { dms.copy(rows = Loadable.Ready(it)) }) { state, send -> DmsScreen(state, send) }
    }
    @Test fun goneInActivity() {
        val rows = listOf("the map", "the rope", "the key").map { ActivityRow.Entry(idOf(it), Cast.mira.person(), ActivityPlace.Direct, "20:11", What.Wrote(excerptOf(it))) }
        whatHasGoneIsNotPressed("the rope", listOf(rows, rows - rows[1]).map { activity.copy(fresh = Loadable.Ready(it), earlier = emptyList()) }) { state, send -> ActivityScreen(state, send) }
    }
    @Test fun goneInSearch() = whatHasGoneIsNotPressed("Maple Syrup", listOf(search, search.copy(people = emptyList()))) { state, send -> SearchScreen(state, send) }
    @Test fun goneInTheListOfThreads() {
        val rows = listOf("the map", "the rope", "the key").map { ThreadRow(it, ThreadStart.Said(Cast.mira.person(), "20:11", excerptOf(it)), null, 2, "20:14", unread = 0) }
        whatHasGoneIsNotPressed("the rope", listOf(rows, rows - rows[1])) { threads, send -> ThreadsScreen(ThreadsState(idOf("room-1"), "general", "Midgard Crew", Loadable.Ready(threads)), send) }
    }
    @Test fun goneInAConversation() {
        val rows = listOf("the map", "the rope", "the key").map { ConversationRow.Message(message(it, Cast.mira.person(), "20:11", text(it)).copy(thread = ThreadChip(2, "20:14"))) }
        whatHasGoneIsNotPressed("the rope", listOf(rows, rows - rows[1]).map { channel.copy(typing = null, content = Content.Rows(it)) }, below = 46f) { state, send -> ConversationScreen(state) { _, action -> if (action !is ConversationAction.AtNewest) send(action) } }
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
        val threads = listOf("a", "b").map { ThreadRow(it, ThreadStart.Said(Cast.mira.person(), "20:11", excerptOf("text of $it")), null, 2, "20:14", unread = null) }
        ThreadsScreen(ThreadsState(idOf("room-1"), "general", "Midgard Crew", Loadable.Ready(threads.with(twice)))) {}
    }
    @Test fun inAConversation() = twiceIsOnce { twice ->
        val rows = channel.content as Content.Rows
        ConversationScreen(channel.copy(content = rows.copy(rows = rows.rows.with(twice)))) { _, _ -> }
    }
}
