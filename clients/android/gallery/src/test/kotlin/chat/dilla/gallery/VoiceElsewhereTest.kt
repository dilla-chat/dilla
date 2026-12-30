package chat.dilla.gallery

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
        assertTrue("${speech()}", says(RETURN) && says("Mute") && !says("Leave voice"))
        val call = stop(RETURN).boundsInRoot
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

    private companion object {
        const val RETURN = "Voice connected in Lounge. Return to the call"
        const val SMALL = "Sam’s screen, live. Back to the room"
        const val STOP_WATCHING = "Stop watching"
        const val HEADER = "Midgard Crew"
    }
}
