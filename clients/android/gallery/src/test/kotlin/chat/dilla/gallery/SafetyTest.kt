package chat.dilla.gallery

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationScreen
import chat.dilla.home.DmsAction
import chat.dilla.home.DmsScreen
import chat.dilla.home.HomeAction
import chat.dilla.home.HomeScreen
import chat.dilla.model.OwnTrust
import chat.dilla.people.CompareAction
import chat.dilla.people.CompareScreen
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Comparing safety numbers, and what stops sending until somebody has looked. */
class SafetyTest : OnPhone(people) {
    private fun speech() = stops().map { it.speech().joinToString(" · ") }
    private fun says(words: String) = speech().any { words in it }
    /** Words that would accuse somebody. A warning is a thing to check. */
    private val accusing = listOf("attack", "hack", "intercept", "compromis", "spy", "stolen", "impostor", "fake", "suspicious")
    private fun accusesNobody() = speech().none { said -> accusing.any { it in said.lowercase() } }

    @Test fun twelveBlocksStayFourInARow() {
        for ((width, text) in listOf(412 to 1f, 360 to 1f, 360 to 2f)) show({ CompareScreen(compare) {} }, width = width, height = 915, text = text) {
            val blocks = stops().filter { stop -> stop.speech().singleOrNull() in Cast.safetyNumber }
            assertEquals("$width at $text", Cast.safetyNumber, blocks.map { it.speech().single() })
            assertEquals("$width at $text", listOf(4, 4, 4), blocks.groupBy { it.boundsInRoot.top.toInt() }.values.map { it.size })
            assertTrue("$width at $text: none leaves the page", blocks.all { it.boundsInRoot.right <= width * it.density + 1 })
        }
    }
    @Test fun verifiedNeedsTheTick() {
        var state by mutableStateOf(compare.copy(ticked = null))
        val asked = mutableListOf<CompareAction>()
        show({ CompareScreen(state) { asked += it } }) {
            assertTrue("off until ticked", isOff("Mark as verified"))
            button("Mark as verified").performClick()
            assertEquals(emptyList<CompareAction>(), asked)
            button("Yes, all 12 blocks match").performClick()
            assertEquals(listOf<CompareAction>(CompareAction.Tick(compare.key)), asked)
            compose.runOnIdle { state = compare }
            compose.waitForIdle()
            button("Mark as verified").performClick()
            assertEquals(listOf(CompareAction.Tick(compare.key), CompareAction.Verify(compare.key)), asked)
        }
    }
    /** A new key while the page is open: what was ticked was another number. */
    @Test fun aTickBelongsToItsKey() {
        var state by mutableStateOf(compare)
        show({ CompareScreen(state) {} }) {
            assertTrue(!isOff("Mark as verified"))
            compose.runOnIdle { state = compare.copy(key = "b2", blocks = Cast.safetyNumber.reversed()) }
            compose.waitForIdle()
            assertTrue("a new number is not ticked", isOff("Mark as verified"))
            assertTrue(stops().single { it.speech().firstOrNull() == "Yes, all 12 blocks match" }.config.getOrNull(androidx.compose.ui.semantics.SemanticsProperties.ToggleableState) == androidx.compose.ui.state.ToggleableState.Off)
        }
    }
    /** Where the engine gives no blocks there is nothing to compare, and nothing to tick. */
    @Test fun withoutTwelveBlocksNothingCanBeMarked() = show({ CompareScreen(compare.copy(blocks = emptyList())) {} }) {
        assertTrue(isOff("Mark as verified") && isOff("Yes, all 12 blocks match"))
    }
    /** What is pasted beside the other's number is the number, as it is drawn. */
    @Test fun theCopyIsTheBlocksAsShown() {
        val asked = mutableListOf<CompareAction>()
        show({ CompareScreen(compare) { asked += it } }) {
            button("Copy number").performClick()
            assertEquals(listOf<CompareAction>(CompareAction.Copy("40713 95518 02264 77190 38452 61037 25986 14703 80649 53271 09935 66418")), asked)
        }
    }
    /** Any other failure of the check is never called a change, and there is nothing to press. Nothing can be sent while a stop is there. */
    @Test fun aFailedCheckIsNoChange() = show({ ConversationScreen(pausedWithMira(chat.dilla.model.TrustStop.LeafFailed)) { _, _ -> } }) {
        assertTrue("${speech()}", says("A device in this conversation failed the identity check. Sending is paused here until it’s removed.") && !says("changed") && speech().none { it == "Compare" } && accusesNobody())
        assertTrue("no field to write in", parts().none { androidx.compose.ui.semantics.SemanticsProperties.EditableText in it.config } && speech().none { it == "Send" })
    }
    /** With the largest letters the banner takes half of the room at most: its button is reached, and the list is still there. */
    @Test fun theOwnAccountBannerLeavesTheListItsRoom() {
        val asked = mutableListOf<HomeAction>()
        show({ HomeScreen(main.copy(ownTrust = OwnTrust.OtherIdentity)) { asked += it } }, width = 360, height = 640, text = 2f) {
            assertTrue("${speech()}", says("A device using your account under a different identity"))
            assertTrue("${speech()}", stops().any { it.speech().firstOrNull()?.startsWith("Lounge") == true && it.boundsInRoot.height > 0 })
            button("Open devices").performScrollTo().performClick()
            assertEquals(listOf<HomeAction>(HomeAction.OpenDevices), asked)
        }
    }
    @Test fun aComparisonSaysWhatToDo() = show({ CompareScreen(compare) {} }) {
        assertTrue("${speech()}", says("Safety number · Mira · @mira") && says("Mira sees the same 12 blocks on their screen. Compare them side by side, or read them to each other on a call you trust. If one block differs, do not mark it."))
    }

    /** The texts of 44-4 and 44-5, and no others. */
    @Test fun aStopNeverAccuses() {
        val asked = mutableListOf<Any>()
        show({ ConversationScreen(changed) { _, action -> asked += action } }) {
            assertTrue("${speech()}", says("Mira’s safety number changed. Compare before sending. · This is rare. It can mean a device was set up afresh. Compare in person or in another way you trust.") && says("Sending is paused until you compare safety numbers with Mira. Reading still works.") && accusesNobody())
            button("Compare").performClick()
            assertEquals(listOf<Any>(ConversationAction.Compare), asked.filter { it == ConversationAction.Compare })
        }
        show({ ConversationScreen(nothingToCompare) { _, _ -> } }) {
            assertTrue("${speech()}", says("This contact’s safety number changed, but no device list shows the new key, so there is nothing to compare yet. Sending is paused where their changed device is a member until it’s removed.") && says("Sending is paused here. There is nothing for you to do yet.") && accusesNobody())
            assertTrue("nothing to press", speech().none { it == "Compare" })
        }
        for ((own, words) in listOf(OwnTrust.UnknownDevice to "A device that is not on your device list is using your account in some conversations. Sending is paused there. Remove it in Devices.", OwnTrust.OtherIdentity to "A device using your account under a different identity is in some of your conversations. Sending is paused there. Open Devices and remove any device you don’t recognise.")) {
            asked.clear()
            show({ HomeScreen(main.copy(ownTrust = own)) { asked += it } }) {
                assertTrue("${speech()}", says(words) && accusesNobody())
                button("Open devices").performClick()
                assertEquals(listOf<Any>(HomeAction.OpenDevices), asked)
            }
        }
    }
    /** "One of two banners on Home and Messages." */
    @Test fun theOwnAccountIsToldOnMessagesToo() {
        val asked = mutableListOf<DmsAction>()
        show({ DmsScreen(dms.copy(ownTrust = OwnTrust.UnknownDevice)) { asked += it } }) {
            assertTrue("${speech()}", says("A device that is not on your device list"))
            button("Open devices").performClick()
            assertEquals(listOf<DmsAction>(DmsAction.OpenDevices), asked)
        }
    }
}
