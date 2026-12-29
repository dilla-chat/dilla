package chat.dilla.gallery

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.requestFocus
import chat.dilla.home.FoundChannel
import chat.dilla.home.Hit
import chat.dilla.home.SearchAction
import chat.dilla.home.SearchScope
import chat.dilla.home.SearchScreen
import chat.dilla.home.SearchState
import chat.dilla.model.Loadable
import chat.dilla.model.matches
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SearchTest : OnPhone(home) {
    private val sent = mutableListOf<SearchAction>()
    private val hits = (search.messages as Loadable.Ready).value
    private val nothing = search.copy(channels = emptyList(), people = emptyList(), messages = Loadable.Ready(emptyList()))
    private fun search(state: SearchState, width: Int = 412, height: Int = 915, text: Float = 1f, test: () -> Unit) = show({ SearchScreen(state) { sent += it } }, width, height, text, test = test)
    private fun stop(start: String): SemanticsNode = stops().first { it.speech().joinToString(" · ").startsWith(start) }

    @Test fun whatWasFoundOpens() = search(search) {
        stop("maps · Midgard Crew").press()
        stop("Maple Syrup · @maple").press()
        stop("You · Direct message · found it").press()
        button("Cancel").performClick()
        assertEquals(listOf(SearchAction.OpenChannel(search.channels[0].id), SearchAction.OpenPerson(search.people[0].id), SearchAction.OpenMessage(hits[2].id), SearchAction.Cancel), sent)
    }

    /** Channels and people are there at once, and messages follow. */
    @Test fun aSearchOnItsWayIsNotAnEmptyOne() {
        search(nothing.copy(messages = Loadable.Loading)) {
            stop("Searching your messages")
            assertTrue("${said()}", said().none { it.startsWith("Nothing on this device") })
        }
        search(search.copy(messages = Loadable.Loading)) {
            stop("Searching your messages")
            stop("maps")
            stop("Maple Syrup")
        }
        search(nothing) { assertTrue("${said()}", "Nothing on this device matches “map”." in said()) }
    }

    @Test fun nothingIsMissedBeforeSomethingIsTyped() { for (state in listOf(nothing, nothing.copy(messages = Loadable.Loading))) search(state.copy(query = " ")) {
        assertTrue("${said()}", said().none { it.startsWith("Nothing on this device") || it.startsWith("Searching your messages") })
        stop("Searches messages held on this device")
    } }

    @Test fun aSearchThatFailedCanBeAskedForAgain() = search(search.copy(messages = Loadable.Failed)) {
        stop("Your messages could not be searched")
        stop("maps")
        button("Try again").performClick()
        assertEquals(listOf(SearchAction.TryAgain), sent)
    }

    /** Its touch reaches to the field, its word does not. */
    @Test fun cancelStandsClearOfTheFieldAndTheEdge() = search(search) {
        val word = compose.onNodeWithText("Cancel", useUnmergedTree = true).fetchSemanticsNode()
        val field = compose.onNode(hasSetTextAction()).fetchSemanticsNode()
        val edge = compose.onNode(hasScrollToIndexAction()).fetchSemanticsNode().boundsInRoot.right
        assertTrue("${word.boundsInRoot} beside ${field.boundsInRoot}", word.boundsInRoot.left - field.boundsInRoot.right >= 12 * word.density && edge - word.boundsInRoot.right >= 12 * word.density)
    }

    @Test fun oneOfThePlacesIsChosen() = search(search) {
        assertEquals(listOf("Everywhere"), stops().filter { it.config.getOrNull(SemanticsProperties.Selected) == true }.map { it.speech().first() })
        compose.onNodeWithText("In #general").performClick()
        assertEquals(listOf(SearchAction.Choose(search.scopes[1])), sent)
    }

    @Test fun aResultThatIsGoneOpensNothing() = search(search.copy(messages = Loadable.Ready(listOf(hits[0].copy(excerpt = null))))) {
        val gone = stop("Mira · general · That message is no longer available")
        assertFalse(SemanticsActions.OnClick in gone.config)
    }

    /** Words are found by how they begin, as the engine does. */
    @Test fun whatMatchedIsMarkedAsTheEngineFindsIt() {
        fun marked(text: String, query: String) = matches(text, query).map { text.substring(it) }
        assertEquals(listOf("map", "Map"), marked("maps and Maple, bitmap", "map"))
        assertEquals(listOf("björ", "Bjor"), marked("björn or Bjorn", "BJÖR"))
        assertEquals(listOf("bridge", "troll"), marked("the bridge-troll", "troll  bridge"))
        assertEquals("the longest", listOf("maple"), marked("maples", "map maple"))
        assertEquals(emptyList<String>(), marked("anything", " .,"))
        assertEquals("another script is not taken apart", emptyList<String>(), marked("한국", "하"))
        assertEquals(listOf("한"), marked("한국", "한"))
    }

    /** The field keeps the keyboard while what stands below it changes. */
    @Test fun theFieldStaysWhereItIsTypedIn() {
        var shown by mutableStateOf(nothing.copy(query = ""))
        show({ SearchScreen(shown) { if (it is SearchAction.Search) shown = nothing.copy(query = it.query) } }) {
            val field = compose.onNode(hasSetTextAction())
            field.requestFocus()
            field.performTextInput("zed")
            compose.waitForIdle()
            assertTrue("${said()}", said().any { it.startsWith("Nothing on this device matches “zed”") })
            field.assertIsFocused()
        }
    }

    /** On its side a keyboard leaves room for little: the filters and the results share it. */
    @Test fun theResultsAreInReachBesideAKeyboard() {
        for ((width, height, text) in listOf(Triple(360, 640, 1f), Triple(360, 640, 2f), Triple(640, 360, 1f), Triple(640, 360, 2f))) show({ SearchScreen(search) { sent += it } }, width, height, text, keyboard = if (height > width) KEYBOARD else 180) {
            val last = hasContentDescription("found it, sending the map", substring = true)
            compose.onNode(hasScrollToIndexAction()).performScrollToNode(last)
            sent.clear()
            compose.onNode(last).performClick()
            assertEquals("$width x $height, $text", listOf<SearchAction>(SearchAction.OpenMessage(hits[2].id)), sent)
        }
    }

    /** Of all three groups together; the labels are no rows. */
    @Test fun aLongListTellsItsCount() = search(search.copy(channels = List(5) { FoundChannel(idOf("c$it"), "map-$it", "Midgard Crew") }, messages = Loadable.Ready(List(94) { hits[0].copy(id = idOf("m$it"), time = "Nr $it") }))) {
        val list = compose.onNode(hasScrollToIndexAction())
        assertEquals(100, list.fetchSemanticsNode().asAndroidAsks(compose)?.collectionInfo?.rowCount)
        assertTrue("${stops().size} stops", stops().size < 40)
        list.performScrollToNode(hasContentDescription("Nr 93", substring = true))
        assertEquals(99, stops().first { node -> node.speech().any { "Nr 93" in it } }.asAndroidAsks(compose)?.collectionItemInfo?.rowIndex)
    }

    @Test fun whatIsSearchedForIsNeverPrinted() {
        val printed = "$search ${SearchAction.Search("map")} ${search.scopes[1]} ${hits[0]}"
        for (word in listOf("map", "Mira", "loot", "general")) assertFalse(printed, word in printed.replace(Regex("RemoteId\\(id=[^,]*"), ""))
    }
}
