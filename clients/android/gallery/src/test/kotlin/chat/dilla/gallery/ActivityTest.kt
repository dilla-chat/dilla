package chat.dilla.gallery

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeLeft
import chat.dilla.design.Colors
import chat.dilla.design.Sizes
import chat.dilla.home.ActivityAction
import chat.dilla.home.ActivityPlace
import chat.dilla.home.ActivityRow
import chat.dilla.home.ActivityScreen
import chat.dilla.home.ActivityState
import chat.dilla.home.Addressed
import chat.dilla.home.HomeTab
import chat.dilla.home.Older
import chat.dilla.home.What
import chat.dilla.model.Loadable
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ActivityTest : OnPhone(home) {
    private val sent = mutableListOf<ActivityAction>()
    private val fresh = (activity.fresh as Loadable.Ready).value
    private fun activity(state: ActivityState, test: () -> Unit) = show({ ActivityScreen(state) { sent += it } }, test = test)
    private fun stop(start: String): SemanticsNode = stops().first { it.speech().joinToString(" · ").startsWith(start) }
    private fun row(name: String) = ActivityRow.Entry(idOf(name), Cast.mira.person(), ActivityPlace.Direct, name, What.Wrote(excerptOf(name)))
    private fun timesFromTop() = stops().filter { it.config.getOrNull(SemanticsProperties.CollectionItemInfo) != null }.sortedBy { it.boundsInRoot.top }.map { it.speech().first().substringAfterLast(" · ") }

    @Test fun anEmptyActivityIsNotALoadingOne() {
        val nothing = activity.copy(fresh = Loadable.Ready(emptyList()), earlier = emptyList(), older = Older.None)
        activity(nothing) {
            stop("Nothing new")
            assertTrue("${said()}", "Loading activity…" !in said())
        }
        activity(nothing.copy(fresh = Loadable.Loading)) {
            stop("Loading activity…")
            assertTrue("${said()}", said().none { it.startsWith("Nothing new") })
        }
        activity(nothing.copy(fresh = Loadable.Failed)) {
            assertTrue("${said()}", said().none { it.startsWith("Nothing new") })
            button("Try again").performClick()
            assertEquals(listOf(ActivityAction.TryAgain), sent)
        }
    }

    @Test fun whatWasSeenStaysWhenNothingIsNew() = activity(activity.copy(fresh = Loadable.Ready(emptyList()))) {
        assertTrue("${said()}", said().none { it.startsWith("Nothing new") || it.startsWith("New ·") })
        stop("Earlier")
        stop("Björn · random · Midgard Crew · mentioned you: @Ada saw your note")
    }

    @Test fun aRowLeadsToWhatItIsAbout() = activity(activity) {
        stop("New · 3")
        val mention = stop("unread · Mira · general · Midgard Crew · mentioned you: @Ada the map from saturday")
        mention.press()
        stop("unread · Sam · Direct message · Missed call · 19:02").press()
        button("Call back").performClick()
        compose.onNodeWithText("Show older").performClick()
        compose.onNode(hasText("Home")).performClick()
        assertEquals(listOf(ActivityAction.Open(fresh[0].id), ActivityAction.Open(fresh[2].id), ActivityAction.CallBack(fresh[2].id), ActivityAction.ShowOlder, ActivityAction.Tab(HomeTab.Home)), sent)
    }

    /** Not everything in the inbox has the person's name in it. */
    @Test fun aRowSaysHowThePersonWasWrittenTo() {
        for ((how, words) in listOf(Addressed.ByName to "mentioned you:", Addressed.Reply to "replied to you:", Addressed.Everyone to "mentioned everyone:", Addressed.Unknown to "wrote to you:")) {
            activity(activity.copy(fresh = Loadable.Ready(listOf(fresh[0].let { (it as ActivityRow.Entry).copy(what = What.Mentioned(excerptOf("rope"), how)) })))) {
                stop("unread · Mira · general · Midgard Crew · $words rope · 20:11")
                compose.onNodeWithText("$words rope", useUnmergedTree = true).assertExists()
            }
        }
    }

    @Test fun whoAndWhereAreNeverLeftEmpty() {
        val entry = fresh[0] as ActivityRow.Entry
        activity(activity.copy(fresh = Loadable.Ready(listOf(entry.copy(person = null))))) { stop("unread · @unknown user · general") }
        activity(activity.copy(fresh = Loadable.Ready(listOf(entry.copy(place = ActivityPlace.Group("Sam, Lin")))))) { stop("unread · Mira · Sam, Lin · ") }
        activity(activity.copy(fresh = Loadable.Ready(listOf(ActivityRow.Gone(idOf("gone"), channel = null))))) { stop("unread · You can no longer see that channel.") }
    }

    /** The message is gone, and its row still leads to its time in the conversation. */
    @Test fun aDeletedMessageIsSaidInItsPlace() = activity(activity) {
        val gone = stop("Lin · loot · Midgard Crew · That message is no longer available · Mon")
        gone.press()
        assertEquals(listOf(ActivityAction.Open(activity.earlier[1].id)), sent)
    }

    /** While the page is open. */
    @Test fun whatIsRemovedGoesFromTheOpenActivity() {
        var shown by mutableStateOf(activity)
        show({ ActivityScreen(shown) { sent += it } }) {
            stop("unread · Mira · general · Midgard Crew · mentioned you: @Ada the map")
            compose.runOnIdle { shown = activity.copy(fresh = Loadable.Ready(fresh.map { if (it == fresh[0]) (it as ActivityRow.Entry).copy(what = What.Deleted) else it })) }
            compose.waitForIdle()
            assertTrue("${said()}", said().none { "the map" in it })
            stop("unread · Mira · general · Midgard Crew · That message is no longer available")
        }
    }

    @Test fun aChannelThatIsGoneLeadsNowhereAndCanBeTakenAway() {
        val gone = ActivityRow.Gone(idOf("gone"), "officers")
        activity(activity.copy(fresh = Loadable.Ready(listOf(gone)))) {
            val row = stop("unread · You can no longer see #officers.")
            assertFalse(SemanticsActions.OnClick in row.config)
            row.config[SemanticsActions.CustomActions].single { it.label == "Dismiss" }.action()
            assertEquals(listOf(ActivityAction.Dismiss(gone.id)), sent)
            sent.clear()
            compose.onNodeWithContentDescription("You can no longer see", substring = true).performTouchInput { swipeLeft() }
            compose.waitForIdle()
            assertEquals(listOf(ActivityAction.Dismiss(gone.id)), sent)
        }
        // The app has taken it away, and the answer was no: it is back where it was, as it was.
        var shown by mutableStateOf(activity.copy(fresh = Loadable.Ready(listOf(gone) + fresh)))
        show({ ActivityScreen(shown) { sent += it } }) {
            fun place() = stop("unread · You can no longer see #officers.").boundsInRoot
            val before = place()
            compose.onNodeWithContentDescription("You can no longer see", substring = true).performTouchInput { swipeLeft() }
            compose.runOnIdle { shown = shown.copy(fresh = Loadable.Ready(fresh)) }
            compose.waitForIdle()
            assertTrue(said().none { "officers" in it })
            compose.runOnIdle { shown = shown.copy(fresh = Loadable.Ready(listOf(gone) + fresh)) }
            compose.waitForIdle()
            assertEquals(before, place())
        }
    }

    /** What is new is told by a dot and by a word, and a missed call by its words and not by its colour alone. */
    @Test fun theDotIsThereForWhatIsNew() = activity(activity) {
        val dot = Colors.accent.toArgb()
        for ((start, isNew) in listOf("unread · Mira" to true, "Björn · random" to false)) stop(start).let { row ->
            val at = (24 * row.density).toInt() - (4 * row.density).toInt()
            val picture = painted(row)
            assertEquals(start, isNew, (row.boundsInRoot.top.toInt() until row.boundsInRoot.bottom.toInt()).any { picture.getPixel(at, it) == dot })
        }
    }

    /** The time stands at the edge, and the place has what the name leaves. A long name leaves some of it. */
    @Test fun theFirstLineIsUsedToItsEnd() {
        fun part(text: String) = compose.onNodeWithText(text, useUnmergedTree = true).fetchSemanticsNode()
        fun assertAtTheEdge(time: String) = part(time).let { assertEquals(time, compose.onNode(hasScrollToIndexAction()).fetchSemanticsNode().boundsInRoot.right - Sizes.marginRow.value * it.density, it.boundsInRoot.right, 1f) }
        activity(activity) {
            for (time in listOf("20:11", "20:14", "Tue")) assertAtTheEdge(time)
            assertFalse(part("#general · Midgard Crew").layout().isLineEllipsized(0))
        }
        val long = row("20:15").let { it.copy(what = What.Deleted, person = it.person!!.copy(name = "Mira who keeps the maps of all the roads")) }
        activity(activity.copy(fresh = Loadable.Ready(listOf(long)), earlier = emptyList())) {
            assertAtTheEdge("20:15")
            part("Direct message").let { assertTrue("${it.size}", it.size.width >= 60 * it.density) }
        }
    }

    @Test fun olderOnesAreAskedForOnce() = activity(activity.copy(older = Older.Loading)) { assertTrue(isOff("Show older")) }

    /** A row comes while the finger is down on another. */
    @Test fun nothingMovesUnderAFinger() {
        var shown by mutableStateOf(listOf("One", "Two").map(::row))
        show({ ActivityScreen(activity.copy(fresh = Loadable.Ready(shown), earlier = emptyList())) { sent += it } }) {
            compose.onNodeWithContentDescription("Two", substring = true).performTouchInput { down(center) }
            compose.runOnIdle { shown = listOf("New", "One", "Two").map(::row) }
            assertEquals(listOf("One", "Two"), timesFromTop())
            compose.onNode(hasScrollToIndexAction()).performTouchInput { up() }
            compose.waitForIdle()
            assertEquals(listOf<ActivityAction>(ActivityAction.Open(idOf("Two"))), sent)
            assertEquals(listOf("New", "One", "Two"), timesFromTop())
        }
    }

    /** The finger keeps their order and nothing else. */
    @Test fun whatIsRemovedUnderAFingerIsGoneAtOnce() {
        fun wrote(name: String, words: String) = row(name).copy(what = What.Wrote(excerptOf(words)))
        var shown by mutableStateOf(listOf(wrote("One", "the map"), wrote("Two", "the rope"), wrote("Three", "the key")))
        show({ ActivityScreen(activity.copy(fresh = Loadable.Ready(shown), earlier = emptyList())) { sent += it } }) {
            compose.onNodeWithContentDescription("Three", substring = true).performTouchInput { down(center) }
            compose.runOnIdle { shown = listOf(wrote("New", "the troll"), wrote("Two", "the rope").copy(what = What.Deleted), wrote("Three", "the key")) }
            compose.waitForIdle()
            assertTrue("${said()}", said().none { "the map" in it || "the rope" in it })
            assertEquals("the one that left keeps its room", listOf("Two", "Three"), timesFromTop())
            compose.onNode(hasScrollToIndexAction()).performTouchInput { up() }
            compose.waitForIdle()
            assertEquals(listOf("New", "Two", "Three"), timesFromTop())
            assertEquals(listOf<ActivityAction>(ActivityAction.Open(idOf("Three"))), sent)
        }
    }

    /** The labels and the button are no rows. */
    @Test fun aLongListTellsItsCount() = activity(activity.copy(fresh = Loadable.Ready(List(60) { row("Nr $it") }), earlier = List(40) { row("Old $it") })) {
        val list = compose.onNode(hasScrollToIndexAction())
        assertEquals(100, list.fetchSemanticsNode().asAndroidAsks(compose)?.collectionInfo?.rowCount)
        assertTrue("${stops().size} stops", stops().size < 40)
        list.performScrollToNode(hasContentDescription("Old 39", substring = true))
        assertEquals(99, stop("Mira · Direct message · Old 39").asAndroidAsks(compose)?.collectionItemInfo?.rowIndex)
    }
}
