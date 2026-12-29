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
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.test.swipeUp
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
import chat.dilla.model.Excerpt
import chat.dilla.model.matches
import chat.dilla.model.wordsIn
import java.io.File
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SearchTest : OnPhone(home) {
    private val sent = mutableListOf<SearchAction>()
    private val hits = search.answer.hits
    private val nothing = search.copy(channels = emptyList(), people = emptyList()).with(emptyList())
    private fun SearchState.with(hits: List<Hit>, stage: SearchStage = SearchStage.Ended) = copy(answer = SearchAnswer(query, scope, hits, stage))
    private fun SearchState.at(stage: SearchStage) = with(emptyList(), stage)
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
        search(nothing.at(SearchStage.Searching)) {
            stop("Searching your messages")
            assertTrue("${said()}", said().none { it.startsWith("Nothing on this device") })
        }
        search(search.at(SearchStage.Searching)) {
            stop("Searching your messages")
            stop("maps")
            stop("Maple Syrup")
        }
        search(nothing) { assertTrue("${said()}", "Nothing on this device matches “map”." in said()) }
    }

    @Test fun nothingIsMissedBeforeSomethingIsTyped() { for (state in listOf(nothing, nothing.at(SearchStage.Searching))) search(state.copy(query = " ", answer = state.answer.copy(query = ""))) {
        assertTrue("${said()}", said().none { it.startsWith("Nothing on this device") || it.startsWith("Searching your messages") })
        stop("Searches messages held on this device")
    } }

    @Test fun aSearchThatFailedCanBeAskedForAgain() = search(search.at(SearchStage.Failed)) {
        stop("Your messages could not be searched")
        stop("maps")
        button("Try again").performClick()
        assertEquals(listOf(SearchAction.TryAgain), sent)
    }

    /** The engine gives them as it finds them, and what it had found stays when it fails. */
    @Test fun whatIsFoundShowsWhileTheSearchGoesOn() {
        search(search.with(hits.take(1), SearchStage.Searching)) {
            stop("Searching your messages")
            stop("Mira · general")
            assertTrue("${said()}", said().none { it.endsWith("results") })
        }
        search(search.with(hits.take(1), SearchStage.Failed)) {
            stop("Your messages could not be searched")
            stop("Mira · general")
        }
    }

    /** The engine stops at the newest. */
    @Test fun aSearchSaysWhereItStopped() {
        val many = List(SearchState.MOST) { hits[0].copy(id = idOf("m$it")) }
        fun saysSo(hits: List<Hit>, stage: SearchStage = SearchStage.Ended): Boolean {
            var says = false
            search(search.with(hits, stage)) {
                compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("Searches messages") or hasContentDescription("general", substring = true))
                compose.onNode(hasScrollToIndexAction()).performTouchInput { repeat(30) { swipeUp() } }
                says = said().any { it == "The newest 50 messages are shown." }
            }
            return says
        }
        assertTrue(saysSo(many))
        assertFalse(saysSo(many.drop(1)))
        assertFalse(saysSo(many, SearchStage.Searching))
    }

    /** Whoever hears the page is told once that something came, and not of each row. */
    @Test fun aReaderHearsOnceHowManyWereFound() {
        var shown by mutableStateOf(search.at(SearchStage.Searching))
        fun told() = parts().filter { it.config.getOrNull(SemanticsProperties.LiveRegion) != null }.map { it.id to it.config.getOrNull(SemanticsProperties.Text).orEmpty().joinToString() }
        show({ SearchScreen(shown) {} }) {
            fun after(next: SearchState): Pair<Int, String> { compose.runOnIdle { shown = next }; compose.waitForIdle(); return told().single() }
            val (id, first) = told().single()
            assertEquals("Searching your messages", first)
            assertEquals("while it goes on", id to first, after(search.with(hits.take(1), SearchStage.Searching)))
            assertEquals(id to "5 results", after(search.with(hits)))
            assertEquals("one goes away later", id to "5 results", after(search.with(hits.drop(1))))
            val other = search.copy(query = "maps")
            assertEquals(id to "Searching your messages", after(other.at(SearchStage.Searching)))
            assertEquals(id to "4 results", after(other.with(hits.take(2))))
            assertEquals(id to "1 result", after(nothing.copy(query = "found").with(hits.take(1))))
        }
        search(nothing) { assertTrue("${told()}", told().map { it.second }.none { "result" in it } && told().isNotEmpty()) }
    }

    /** These pages come in the place of the rows. What says it has been there before, as only that is sure to be heard. */
    @Test fun aReaderHearsThatNothingWasFoundOrAsked() {
        var shown by mutableStateOf(search.at(SearchStage.Searching))
        fun told() = parts().filter { it.config.getOrNull(SemanticsProperties.LiveRegion) != null }.map { it.id to it.config.getOrNull(SemanticsProperties.Text).orEmpty().joinToString() }
        show({ SearchScreen(shown) {} }) {
            fun after(next: SearchState): Pair<Int, String> { compose.runOnIdle { shown = next }; compose.waitForIdle(); return told().single() }
            val (id, _) = told().single()
            assertEquals(id to "Nothing on this device matches “zed”", after(nothing.copy(query = "zed").with(emptyList())).run { first to second.removeSuffix(".") })
            assertEquals(id to "This search text is too long. Use fewer words.", after(search.copy(query = "word ".repeat(9))))
            assertEquals(id to "5 results", after(search))
        }
    }

    /** What stands on the page as well is told as it comes. Whoever goes through the page after that meets it once; what stands nowhere else stays. */
    @Test fun whatThePageSaysItselfIsToldForAWhile() {
        val cases = listOf(nothing to false, search.copy(query = "word ".repeat(9)) to false, search.at(SearchStage.Failed) to false, search to true, search.at(SearchStage.Searching) to true)
        for ((state, stays) in cases) search(state) {
            fun told() = parts().filter { it.config.getOrNull(SemanticsProperties.LiveRegion) != null }.joinToString { it.config.getOrNull(SemanticsProperties.Text).orEmpty().joinToString() }
            val first = told()
            assertTrue(first.isNotEmpty())
            compose.mainClock.advanceTimeBy(5_100)
            assertEquals(if (stays) first else "", told())
            if (!stays) assertEquals(1, said().count { it == first })
        }
    }

    /** Whoever had gone down, went back to the field and typed on would see what is found from its middle. */
    @Test fun whatIsFoundForAnotherTextBeginsAtTheTop() {
        val many = search.copy(channels = List(60) { search.channels[0].copy(id = idOf("c$it"), name = "map $it") }, people = emptyList())
        var shown by mutableStateOf(many)
        show({ SearchScreen(shown) {} }) {
            fun change(to: SearchState) { compose.runOnIdle { shown = to }; compose.waitForIdle() }
            fun goDown() = compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("map 40", substring = true))
            goDown()
            change(many.with(hits.take(1)))
            assertTrue("more of the same: ${said()}", said().any { "map 40" in it } && said().none { it == "Channels" })
            change(many.copy(query = "map "))
            assertTrue("a space asks for nothing else", said().none { it == "Channels" })
            change(many.copy(query = "maps", answer = many.answer.copy(query = "maps")))
            stop("Channels")
            goDown()
            change(shown.copy(scope = shown.scopes[1], answer = shown.answer.copy(scope = shown.scopes[1])))
            stop("Channels")
        }
    }

    /** Its banner is the first row, and may be far away. It tells it only once. */
    @Test fun aSearchThatFailedIsToldWhereverOneIs() {
        val many = search.copy(channels = List(60) { search.channels[0].copy(id = idOf("c$it"), name = "map $it") }).at(SearchStage.Searching)
        var shown by mutableStateOf(many)
        fun told() = parts().filter { it.config.getOrNull(SemanticsProperties.LiveRegion) != null }.map { it.config.getOrNull(SemanticsProperties.Text).orEmpty().joinToString() }
        for (isDown in listOf(true, false)) {
            shown = many
            show({ SearchScreen(shown) {} }) {
                if (isDown) compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("map 40", substring = true))
                compose.runOnIdle { shown = many.at(SearchStage.Failed) }
                compose.waitForIdle()
                assertEquals(listOf("Your messages could not be searched"), told())
            }
        }
    }

    /** What came for "ma" is no answer to "map", nor what came from everywhere one for a channel. */
    @Test fun anAnswerToAnotherQuestionIsNotShown() {
        for (state in listOf(search.copy(query = "ma"), search.copy(scope = search.scopes[1]))) for (old in listOf(hits, emptyList())) {
            search(state.copy(answer = SearchAnswer(search.query, search.scope, old, SearchStage.Ended), channels = emptyList(), people = emptyList())) {
                stop("Searching your messages")
                assertTrue("${said()}", said().none { it.startsWith("Mira") || it.startsWith("Nothing on this device") })
            }
        }
        // Spaces around it ask for nothing else.
        search(search.copy(query = " map ")) { stop("Mira · general") }
    }

    /** The engine takes so many bytes and words, and what it was not asked it has not answered. */
    @Test fun aTextThatIsTooLongIsSaidToBeSo() {
        for (long in listOf("m".repeat(129), "ö".repeat(65), "a b c d e f g h i")) search(nothing.copy(query = long).with(emptyList())) {
            assertTrue("${said()}", said().any { it == "This search text is too long. Use fewer words." })
            assertTrue("${said()}", said().none { it.startsWith("Nothing on this device") || it.startsWith("Searching your") })
        }
        for (most in listOf("m".repeat(128), "ö".repeat(64), " a b c d e f g h ")) search(nothing.copy(query = most, answer = SearchAnswer(most.trim(), search.scope, emptyList(), SearchStage.Ended))) { assertTrue("${said()}", said().any { it.startsWith("Nothing on this device") }) }
    }

    /** Signs alone are nothing that the engine can look for. */
    @Test fun signsAloneAreNoSearch() = search(nothing.copy(query = "?!").at(SearchStage.Failed)) {
        assertTrue("${said()}", said().none { it.startsWith("Nothing on") || it.startsWith("Your messages could not") || it.startsWith("Searching your") })
        stop("Searches messages held on this device")
    }

    /** Somebody whom this phone does not know is not the person themselves. */
    @Test fun nobodyIsTakenForThePerson() = search(search.with(listOf(hits[2].copy(author = HitAuthor.Unknown), hits[2].copy(id = idOf("own"))))) {
        stop("@unknown user · Direct message · found it")
        stop("You · Direct message · found it")
    }

    @Test fun aGroupHasItsNameAndAVoiceChannelNoSign() = search(search.copy(channels = listOf(FoundChannel(idOf("map-room"), "map-room", "Midgard Crew", isVoice = true))).with(listOf(hits[1].copy(place = HitPlace.Group("Sam, Lin"))))) {
        stop("Mira · Sam, Lin · send me")
        assertTrue(parts().none { node -> node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == "# " } == true })
    }

    /** The search ends, and its line goes, while a finger is on a row. */
    @Test fun nothingMovesUnderAFinger() {
        var shown by mutableStateOf(search.with(hits, SearchStage.Searching))
        show({ SearchScreen(shown) { sent += it } }) {
            val maple = hasContentDescription("Maple Syrup", substring = true)
            val before = compose.onNode(maple).fetchSemanticsNode().boundsInRoot.top
            compose.onNode(maple).performTouchInput { down(center) }
            compose.runOnIdle { shown = search }
            compose.waitForIdle()
            assertEquals(before, compose.onNode(maple).fetchSemanticsNode().boundsInRoot.top, 0f)
            compose.onNode(maple).performTouchInput { up() }
            assertEquals(listOf<SearchAction>(SearchAction.OpenPerson(search.people[0].id)), sent)
            compose.waitForIdle()
            assertTrue(compose.onNode(maple).fetchSemanticsNode().boundsInRoot.top < before)
        }
    }

    /** The finger keeps their order and nothing else. */
    @Test fun whatIsRemovedUnderAFingerIsGoneAtOnce() {
        var shown by mutableStateOf(search)
        show({ SearchScreen(shown) { sent += it } }) {
            val words = hits[0].excerpt.let { (it as Excerpt.Text).text }
            assertTrue("${said()}", said().any { words in it })
            val maple = hasContentDescription("Maple Syrup", substring = true)
            compose.onNode(maple).performTouchInput { down(center) }
            val before = compose.onNode(maple).fetchSemanticsNode().boundsInRoot.top
            compose.runOnIdle { shown = search.copy(channels = emptyList()).with(hits.drop(1)) }
            compose.waitForIdle()
            assertTrue("${said()}", said().none { words in it })
            assertEquals("nothing moves", before, compose.onNode(maple).fetchSemanticsNode().boundsInRoot.top, 0f)
            compose.onNode(maple).performTouchInput { up() }
            compose.waitForIdle()
            assertTrue(compose.onNode(maple).fetchSemanticsNode().boundsInRoot.top < before)
        }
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

    @Test fun aResultThatIsGoneOpensNothing() = search(search.with(listOf(hits[0].copy(excerpt = null)))) {
        val gone = stop("Mira · general · That message is no longer available")
        assertFalse(SemanticsActions.OnClick in gone.config)
    }

    /** While the results are open. */
    @Test fun whatIsRemovedGoesFromTheOpenResults() {
        val one = hits[0].copy(excerpt = excerptOf("a map of the lake"))
        var shown by mutableStateOf(search.with(listOf(one)))
        show({ SearchScreen(shown) { sent += it } }) {
            assertTrue("${said()}", said().any { "of the lake" in it })
            compose.runOnIdle { shown = search.with(listOf(one.copy(excerpt = null))) }
            compose.waitForIdle()
            assertTrue("${said()}", said().none { "of the lake" in it })
            stop("Mira · general · That message is no longer available")
        }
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

    /** Counted in another way than the engine does, a short text in Hindi is too long. */
    @Test fun wordsAreCountedAsTheEngineDoes() {
        val cases = JSONObject(File("../../phone-core/cases/search-words.json").readText()).getJSONArray("cases").let { list -> List(list.length()) { list.getJSONObject(it) } }
        assertTrue(cases.size >= 15)
        for (case in cases) assertEquals("$case", case.getInt("words"), wordsIn(case.getString("text")))
        search(search.copy(query = "हिन्दी में संदेश भेजो")) { assertTrue("${said()}", said().none { "too long" in it }) }
        fun marked(text: String, query: String) = matches(text, query).map { text.substring(it) }
        assertEquals("an accent of its own sign", listOf("scho\u0308n"), marked("scho\u0308ner", "schön"))
        assertEquals(listOf("संदेश"), marked("में संदेश", "संदेश"))
        assertEquals(listOf("Việt"), marked("Việt Nam", "viet"))
    }

    /** The field keeps the keyboard while what stands below it changes. */
    @Test fun theFieldStaysWhereItIsTypedIn() {
        var shown by mutableStateOf(nothing.copy(query = ""))
        show({ SearchScreen(shown) { if (it is SearchAction.Search) shown = nothing.copy(query = it.query).with(emptyList()) } }) {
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
    @Test fun aLongListTellsItsCount() = search(search.copy(channels = List(5) { FoundChannel(idOf("c$it"), "map-$it", "Midgard Crew") }).with(List(94) { hits[0].copy(id = idOf("m$it"), time = "Nr $it") })) {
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
