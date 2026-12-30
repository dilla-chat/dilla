package chat.dilla.gallery

import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeRight
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationScreen
import chat.dilla.home.HomeScreen
import chat.dilla.model.Notice
import chat.dilla.notices.ExplainerAction
import chat.dilla.notices.ExplainerOver
import chat.dilla.notices.ExplainerState
import chat.dilla.notices.Need
import chat.dilla.notices.WholeScreen
import chat.dilla.notices.WholeScreenAction
import chat.dilla.notices.WholeScreenState
import chat.dilla.notices.WholeScreenView
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Explainers before the system asks, whole screens in the place of an instance or of the app, and the small notices. */
class NoticesTest : OnPhone(notices) {
    private fun speech() = stops().map { it.speech().joinToString(" · ") }
    private fun says(words: String) = speech().any { words in it }
    private fun stop(said: String): SemanticsNode = stops().first { it.speech().joinToString(" · ") == said }
    private val asked = mutableListOf<Any>()
    private fun explainer(need: Need, refused: Boolean = false, test: () -> Unit) {
        asked.clear()
        show({ ExplainerOver(ExplainerState(need, refused), { asked += it }) {} }, test = test)
    }
    private fun whole(screen: WholeScreen, ask: Boolean = false, test: () -> Unit) {
        asked.clear()
        show({ WholeScreenView(WholeScreenState(screen, ask, hostContact = true)) { asked += it } }, test = test)
    }

    /** Each says what it is for and what works without it, with a way on without it; and nothing this app does not do today. */
    @Test fun everyExplainerSaysWhatWorksWithout() {
        for ((need, words) in listOf(
            Need.Microphone("Lounge") to listOf("Talk in Lounge", "Dilla uses the microphone only while you are in a voice channel or a call. You can join and listen without it.", "Join and listen only"),
            Need.Camera to listOf("Take a photo to send", "Choosing from your photos needs no permission.", "Not now"),
            Need.SavePictures to listOf("Save to your photos", "It cannot see the others.", "Not now"),
            Need.Headset to listOf("Use your headset", "Dilla uses it for sound output only.", "Not now"),
        )) explainer(need) {
            for (word in words) assertTrue("$need: $word in ${speech()}", says(word))
            assertTrue("$need: ${speech()}", !says("never while you are muted"))
            stop(words.last()).press()
            stop("Continue").press()
            assertEquals(listOf<Any>(ExplainerAction.Without, ExplainerAction.Continue), asked)
        }
    }

    /** Refused for good, the main button's word and what it does change: to the system's settings, and the text says what still works. */
    @Test fun refusedForGoodLeadsToTheSettings() {
        for ((need, text) in listOf(
            Need.Microphone("Lounge") to "The microphone is blocked. You can listen; allow Dilla to use the microphone in the system settings to talk.",
            Need.Camera to "The camera is blocked. Allow Dilla to use the camera in the system settings, or choose from your photos.",
            Need.SavePictures to "Saving to photos is blocked. Allow it in the system settings, or share the picture to another app.",
        )) explainer(need, refused = true) {
            assertTrue("$need: ${speech()}", says(text) && speech().none { it == "Continue" })
            stop("Open Settings").press()
            assertEquals(listOf<Any>(ExplainerAction.OpenSettings), asked)
        }
    }

    /** The camera and the photos are only words in the table: they are drawn all the same. */
    @Test fun cameraAndPhotosAreDrawnToo() {
        explainer(Need.Camera) { assertTrue("${speech()}", says("Dilla uses the camera only while you take a photo or video here.")) }
        explainer(Need.SavePictures) { assertTrue("${speech()}", says("Dilla adds this picture to your photos.")) }
    }

    /** Whatever concerns one instance leaves the others one tap away. */
    @Test fun anotherInstanceIsAlwaysOneTapAway() {
        for (screen in listOf(WholeScreen.AppTooOld(Cast.Hosts.midgard, updateReady = true), WholeScreen.InstanceTooOld(Cast.Hosts.midgard), WholeScreen.SignedOut(Cast.Hosts.midgard), WholeScreen.CouldNotStart(Cast.Technical.startError, nothingWritten = true), WholeScreen.DataUnreadable(Cast.Hosts.midgard))) whole(screen) {
            stops().first { it.speech().firstOrNull() in setOf("Open another instance", "Use another instance") }.press()
            assertEquals("$screen", listOf<Any>(WholeScreenAction.OpenAnother), asked)
        }
    }

    /** Resetting the device, or forgetting it for an instance, says what goes and asks first. */
    @Test fun resettingAsksFirst() {
        for ((screen, button) in listOf(WholeScreen.DataUnreadable(Cast.Hosts.midgard) to "Reset this device", WholeScreen.SignedOut(Cast.Hosts.midgard) to "Forget this device")) {
            whole(screen) {
                stop(button).press()
                assertEquals(listOf<Any>(WholeScreenAction.Clear), asked)
            }
            whole(screen, ask = true) {
                assertTrue("${speech()}", button("Cancel").fetchSemanticsNode().press())
                button(button).fetchSemanticsNode().press()
                assertEquals(listOf<Any>(WholeScreenAction.CloseQuestion, WholeScreenAction.ClearForGood), asked)
            }
        }
    }

    /** Starting: the mark in the middle, where the phone's own launch screen has it, and what happens under it. */
    @Test fun theLaunchScreenDoesNotFlash() = whole(WholeScreen.Starting) {
        assertTrue("${speech()}", says("Starting Dilla"))
        val mark = parts().first { SemanticsProperties.TestTag in it.config && it.config[SemanticsProperties.TestTag] == "mark" }.boundsInRoot
        val root = compose.onRoot().fetchSemanticsNode().boundsInRoot
        assertEquals(root.center.x, mark.center.x, 2f)
        assertEquals(root.center.y, mark.center.y, 2f)
    }

    /** A failed action is one line above the tabs, said once; never over the field. */
    @Test fun aFailedActionIsOneLineAboveTheTabs() = open("N-2.2") {
        val line = parts().first { it.speech().any { said -> said == "That did not work (E_STORE). Try again." } }
        assertEquals(androidx.compose.ui.semantics.LiveRegionMode.Polite, line.config.getOrNull(SemanticsProperties.LiveRegion))
        val home = stop("Home").boundsInRoot
        assertTrue("${line.boundsInRoot} above $home", line.boundsInRoot.bottom <= home.top + 1)
    }

    /** The server out of reach: the same line, above the field. */
    @Test fun theServerOutOfReachIsTheSameLine() = show({ ConversationScreen(channel.copy(notice = Notice.Unreachable)) { _, _ -> } }) {
        val line = parts().first { it.speech().any { said -> said == "Couldn’t reach the server. Try again." } }
        val field = compose.onNode(androidx.compose.ui.test.hasSetTextAction()).fetchSemanticsNode().boundsInRoot
        assertTrue("${line.boundsInRoot} above $field", line.boundsInRoot.bottom <= field.top + 1)
    }

    /** A save that failed says so, with what is true of the phone, and leads to Storage. */
    @Test fun aFailedSaveLeadsToStorage() = show({ ConversationScreen(failedSave) { _, action -> asked += action } }) {
        assertTrue("${speech()}", says("Dilla could not save this.") && says("This phone is almost full.") && !says("kept only while the app is open"))
        stop("Storage").press()
        assertEquals(listOf<Any>(ConversationAction.OpenStorage), asked.filterIsInstance<ConversationAction.OpenStorage>())
    }

    /** Too old: whether the store has an update says itself; nothing is promised of what stays readable. */
    @Test fun anAppTooOldSaysWhetherAnUpdateIsReady() {
        whole(WholeScreen.AppTooOld(Cast.Hosts.midgard, updateReady = false)) { assertTrue("${speech()}", says("Update Dilla to continue") && says("No update is ready for this app yet. Try again later.") && !says("stay readable")) }
        whole(WholeScreen.AppTooOld(Cast.Hosts.midgard, updateReady = true)) { assertTrue("${speech()}", !says("No update is ready")) ; stop("Update").press(); assertEquals(listOf<Any>(WholeScreenAction.Update), asked) }
        whole(WholeScreen.AppOlderThanData) { assertTrue("${speech()}", says("This version of Dilla is too old for the data saved on this device") && says("Update Dilla to open it.")) }
    }

    /** "Nothing was lost" only where nothing had been written. */
    @Test fun nothingWasLostOnlyWhenTrue() {
        whole(WholeScreen.CouldNotStart(Cast.Technical.startError, nothingWritten = true)) { assertTrue("${speech()}", says("Nothing was lost. Reloading usually helps.")) }
        whole(WholeScreen.CouldNotStart(Cast.Technical.startError, nothingWritten = false)) { assertTrue("${speech()}", !says("Nothing was lost") && says("Reloading usually helps.")) }
    }

    /** Where the host has given no contact, there is no way to it. */
    @Test fun noContactNoButton() {
        for (screen in listOf(WholeScreen.InstanceTooOld(Cast.Hosts.midgard), WholeScreen.SignedOut(Cast.Hosts.midgard), WholeScreen.DataUnreadable(Cast.Hosts.midgard))) {
            asked.clear()
            show({ WholeScreenView(WholeScreenState(screen, hostContact = false)) {} }) { assertTrue("$screen: ${speech()}", !says("Contact the host")) }
            show({ WholeScreenView(WholeScreenState(screen, hostContact = true)) {} }) { assertTrue("$screen: ${speech()}", says("Contact the host")) }
        }
    }

    /** The line goes with a swipe, by a reader's action, or after the time the system recommends. */
    @Test fun theLineCanBeDismissed() {
        var dismissed = 0
        show({ chat.dilla.components.NoticeLine(Notice.Unreachable, { dismissed++ }) }) {
            val line = parts().first { it.speech().any { said -> said == "Couldn’t reach the server. Try again." } }
            val actions = line.config.getOrNull(androidx.compose.ui.semantics.SemanticsActions.CustomActions).orEmpty()
            assertTrue("$actions", actions.any { it.label == "Dismiss" })
            compose.runOnIdle { actions.first { it.label == "Dismiss" }.action() }
            assertEquals(1, dismissed)
            compose.onNode(androidx.compose.ui.test.hasText("Couldn’t reach the server. Try again.")).performTouchInput { swipeRight() }
            compose.waitForIdle()
            assertEquals(2, dismissed)
            compose.mainClock.advanceTimeBy(60_000)
            compose.waitForIdle()
            assertEquals(3, dismissed)
        }
    }
}

