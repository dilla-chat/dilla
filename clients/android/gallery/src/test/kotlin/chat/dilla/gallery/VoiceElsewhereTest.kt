package chat.dilla.gallery

import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationScreen
import chat.dilla.home.HomeAction
import chat.dilla.home.HomeScreen
import chat.dilla.model.CallBarAction
import chat.dilla.model.CallBarState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.robolectric.RuntimeEnvironment

/** The call that goes on while the person is elsewhere in the app: Home, a channel, writing, a lost call, and the share kept small. */
class VoiceElsewhereTest : OnPhone(voice) {
    private fun speech() = stops().map { it.speech().joinToString(" · ") }
    private fun says(words: String) = speech().any { words in it }
    private fun stop(starts: String): SemanticsNode = stops().first { it.speech().joinToString(" · ").startsWith(starts) }
    private fun drawn(text: String) = compose.onAllNodes(hasText(text), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
    private val asked = mutableListOf<Any>()

    @Test fun homeSaysTheCallOneIsIn() = open("HomeVoice") {
        assertTrue("${speech()}", says(RETURN))
        assertTrue("the row says the person is there", drawn("4 in voice · you"))
    }

    @Test fun aLostCallSaysSoAndRejoins() = gallery("id" to "J-6.3") {
        assertTrue("${speech()}", says("You are no longer in Lounge: the connection was lost.") && !says(RETURN))
        button("Rejoin").performClick()
        compose.waitForIdle()
        assertTrue("${speech()}", says(RETURN) && !says("You are no longer in Lounge"))
    }

    /** It floats over the list, and never over the call's bar, the tabs or anything else that is pressed, at every size. */
    @Test fun theSmallPictureKeepsClearOfTheFieldAndTheCallBar() {
        for ((size, text) in listOf((412 to 915) to 1f, (360 to 640) to 1f, (412 to 915) to 2f, (915 to 412) to 1f)) open("HomePip", size.first, size.second, text) {
            val picture = stop(SMALL).boundsInRoot
            val bar = stop(RETURN).boundsInRoot
            assertTrue("$size $text: $picture above $bar", picture.bottom <= bar.top + 1 && picture.width > 0 && picture.height > 0)
            val window = compose.onRoot().fetchSemanticsNode().boundsInRoot
            assertTrue("$size $text: $picture in $window", picture.left >= window.left && picture.right <= window.right + 1)
            for (other in stops().filter { it.speech().joinToString(" · ").let { said -> said.isNotEmpty() && said != SMALL && !said.startsWith(STOP_WATCHING) } }) {
                val at = other.boundsInRoot
                val over = at.overlaps(picture)
                val isRow = at.top >= stop(HEADER).boundsInRoot.bottom - 1 && at.bottom <= bar.top + 1
                assertTrue("$size $text: ${other.speech()} under the picture", !over || isRow)
            }
        }
    }

    @Test fun theSmallPictureOpensAndStops() {
        show({ HomeScreen(homeWithSmall) { asked += it } }) {
            assertTrue(stop(SMALL).press())
            assertTrue(stop(STOP_WATCHING).press())
            assertEquals(listOf<Any>(HomeAction.OpenStage, HomeAction.StopWatching), asked)
        }
    }

    /** With the keyboard up the bar goes into the header: where the call is, and the microphone. */
    @Test fun whileWritingTheCallIsInTheHeader() = open("J-6.2") {
        assertTrue("${speech()}", says("Leave voice"))
        showKeyboard()
        assertTrue("${speech()}", says(PILL) && says("Mute") && !says("Leave voice"))
        val call = stop(PILL).boundsInRoot
        val back = stop("Back to messages").boundsInRoot
        assertTrue("$call beside $back", call.top < back.bottom && call.bottom > back.top)
    }

    @Test fun mutedReadsMutedEverywhere() {
        val muted = homeInVoice.copy(callBar = homeInVoice.callBar!!.copy(state = CallBarState.Muted))
        show({ HomeScreen(muted) { asked += it } }) {
            assertTrue(stops().first { it.speech().firstOrNull() == "Unmute" }.press())
            assertEquals(listOf<Any>(HomeAction.OnCall(CallBarAction.Unmute)), asked)
        }
        asked.clear()
        show({ ConversationScreen(writingInVoice.copy(callBar = muted.callBar)) { _, action -> asked += action } }) {
            showKeyboard()
            assertTrue("${speech()}", says("Unmute") && !says("Mute ·") && speech().none { it == "Mute" })
            assertTrue(stops().first { it.speech().firstOrNull() == "Unmute" }.press())
            assertEquals(listOf<Any>(ConversationAction.OnCall(CallBarAction.Unmute)), asked.filterIsInstance<ConversationAction.OnCall>())
        }
    }

    /** Path 5: a voice channel opened, joined, text read elsewhere, back to it, and left. */
    @Test fun pathFiveCanBeWalkedByTouch() = gallery("walk" to "5") {
        assertTrue("${speech()}", !says(RETURN))
        assertTrue(stop("Lounge").press())
        button("Join voice").performClick()
        compose.waitForIdle()
        assertTrue("${speech()}", says("Lounge · Voice connected"))
        assertTrue(stop("Back to Midgard Crew").press())
        compose.waitForIdle()
        assertTrue("${speech()}", says(RETURN))
        assertTrue(stop("general").press())
        compose.waitForIdle()
        assertTrue("${speech()}", says("raid tonight") && says(RETURN))
        assertTrue(stop(RETURN).press())
        compose.waitForIdle()
        assertTrue(stops().first { it.speech().firstOrNull() == "Leave" }.press())
        compose.waitForIdle()
        assertTrue("${speech()}", !says(RETURN) && says("Lounge"))
    }

    /** Path 7: a share watched upright, the phone turned, and left running small. */
    @Test fun pathSevenCanBeWalkedByTouch() = gallery("walk" to "7") { scenario ->
        assertTrue("${speech()}", says("Make it small and keep watching"))
        RuntimeEnvironment.setQualifiers("+land")
        scenario.recreate()
        compose.waitForIdle()
        assertTrue("${speech()}", says("Show or hide the controls on the picture"))
        RuntimeEnvironment.setQualifiers("+port")
        scenario.recreate()
        compose.waitForIdle()
        assertTrue(stop("Make it small and keep watching").press())
        compose.waitForIdle()
        assertTrue("${speech()}", says(SMALL) && says(RETURN))
        assertTrue(stop(SMALL).press())
        compose.waitForIdle()
        assertTrue("${speech()}", says("Make it small and keep watching"))
    }

    /** Only a dropped connection is said to be one, with Rejoin: any other end is neutral, and offers nothing. */
    @Test fun anotherEndIsNotALostConnection() {
        show({ HomeScreen(main.copy(callLost = chat.dilla.home.CallLost(chat.dilla.gallery.Cast.Rooms.lounge, dropped = false))) { asked += it } }) {
            assertTrue("${speech()}", says("You are no longer in Lounge.") && speech().none { "connection" in it } && speech().none { it == "Rejoin" })
        }
        show({ HomeScreen(main.copy(callLost = chat.dilla.home.CallLost(chat.dilla.gallery.Cast.Rooms.lounge, dropped = true))) { asked += it } }) {
            assertTrue("${speech()}", says("You are no longer in Lounge: the connection was lost.") && speech().any { it == "Rejoin" })
        }
    }

    /** A share is watched only while its picture is drawn: on a page without it it leaves the watched set, and comes back with Home. */
    @Test fun aShareIsWatchedOnlyWhileItIsDrawn() {
        val sets = mutableListOf<Set<chat.dilla.model.ShareFrame>>()
        var onHome by androidx.compose.runtime.mutableStateOf(true)
        show({
            androidx.compose.runtime.CompositionLocalProvider(chat.dilla.design.LocalWatchCover provides androidx.compose.runtime.remember { chat.dilla.design.WatchCover(cover = {}, watched = { sets += it }) }) {
                if (onHome) HomeScreen(homeWithSmall) {} else ConversationScreen(channelInVoice) { _, _ -> }
            }
        }) {
            assertEquals(listOf(setOf(samsScreen.picture)), sets)
            compose.runOnIdle { onHome = false }
            compose.waitForIdle()
            assertEquals(setOf<chat.dilla.model.ShareFrame>(), sets.last())
            compose.runOnIdle { onHome = true }
            compose.waitForIdle()
            assertEquals(setOf(samsScreen.picture), sets.last())
        }
    }

    /** In the background nothing is watched, and nothing streams in a pocket; the cover stays, as the system takes its picture then. Opened again, it is watched again. */
    @Test fun nothingIsWatchedInTheBackground() {
        val sets = mutableListOf<Set<chat.dilla.model.ShareFrame>>()
        val covers = mutableListOf<Boolean>()
        show({
            androidx.compose.runtime.CompositionLocalProvider(chat.dilla.design.LocalWatchCover provides androidx.compose.runtime.remember { chat.dilla.design.WatchCover(watched = { sets += it }, cover = { covers += it }) }) { HomeScreen(homeWithSmall) {} }
        }) {
            assertEquals(listOf(setOf(samsScreen.picture)), sets)
            leave(isBack = false)
            compose.waitForIdle()
            assertEquals("stopped", setOf<chat.dilla.model.ShareFrame>(), sets.last())
            assertEquals("the cover stays", listOf(true), covers)
            comeBack()
            compose.waitForIdle()
            assertEquals("started again", setOf(samsScreen.picture), sets.last())
            assertEquals(listOf(true), covers)
        }
    }

    /** A turn of the phone makes the activity again, but the share is not let go meanwhile: the others' count does not go down and up. */
    @Test fun aTurnDoesNotLetTheShareGo() = gallery("walk" to "7") { scenario ->
        fun models(): Models { var found: Models? = null; scenario.onActivity { found = androidx.lifecycle.ViewModelProvider(it)[Models::class.java] }; return checkNotNull(found) }
        compose.waitForIdle()
        assertEquals(listOf(setOf(samsScreen.picture)), models().watched)
        RuntimeEnvironment.setQualifiers("+land")
        scenario.recreate()
        compose.waitForIdle()
        assertTrue("${speech()}", says("Show or hide the controls on the picture"))
        assertEquals("never let go", listOf(setOf(samsScreen.picture)), models().watched)
    }

    /** A share first drawn while the app is in the background is watched only once the app is in sight. */
    @Test fun aShareDrawnInTheBackgroundWaitsForTheStart() {
        val sets = mutableListOf<Set<chat.dilla.model.ShareFrame>>()
        var drawn by androidx.compose.runtime.mutableStateOf(false)
        show({
            androidx.compose.runtime.CompositionLocalProvider(chat.dilla.design.LocalWatchCover provides androidx.compose.runtime.remember { chat.dilla.design.WatchCover(watched = { sets += it }, cover = {}) }) { if (drawn) HomeScreen(homeWithSmall) {} }
        }) {
            leave(isBack = false)
            compose.runOnIdle { drawn = true }
            compose.waitForIdle()
            assertTrue("$sets", sets.none { it.isNotEmpty() })
            comeBack()
            compose.waitForIdle()
            assertEquals(setOf(samsScreen.picture), sets.last())
        }
    }

    private companion object {
        const val RETURN = "Voice connected in Lounge. Return to the call"
        const val PILL = "Lounge, call. Leave is in the call."
        const val SMALL = "Sam’s screen, live. Back to the room"
        const val STOP_WATCHING = "Stop watching"
        const val HEADER = "Midgard Crew"
    }
}
