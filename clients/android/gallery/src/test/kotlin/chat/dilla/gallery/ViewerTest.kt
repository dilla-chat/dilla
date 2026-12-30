package chat.dilla.gallery

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.TouchInjectionScope
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pinch
import androidx.compose.ui.test.swipe
import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationRow
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationSheet
import chat.dilla.conversation.ConversationState
import chat.dilla.conversation.SaveResult
import chat.dilla.conversation.Viewer
import chat.dilla.gallery.Written.message
import chat.dilla.gallery.Written.text
import chat.dilla.model.FileCard
import chat.dilla.model.FileState
import chat.dilla.model.Media
import chat.dilla.model.MediaKind
import chat.dilla.model.MediaStep
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageActionKind
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageRow
import chat.dilla.model.PictureRef
import chat.dilla.model.PictureState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** A picture on a page of its own, and what plays in its place. */
class ViewerTest : OnPhone(conversation) {
    private val sent = mutableListOf<ConversationAction>()
    private var shown by mutableStateOf(channel)
    private fun picture(id: String, state: PictureState = PictureState.Ready) = FileCard.Picture(id, PictureRef(id), state)
    private fun media(kind: MediaKind, step: MediaStep, name: String = "horn.ogg") = FileCard.File("m", name, "0:42 · 310 KB", FileState.Ready, Media(kind, step))
    private fun row(vararg files: FileCard) = message("a", Cast.lin.person(), "20:21", text("four of them")).copy(files = files.toList())
    private val three = row(picture("one"), picture("two"), picture("three"))
    private fun page(message: MessageRow, file: String?, save: SaveResult? = null) =
        channel.copy(typing = null, content = Content.Rows(listOf(ConversationRow.Message(message))), sheet = file?.let { ConversationSheet.Viewer("a", it, "today 20:21", save) })
    private fun change(to: ConversationState) { compose.runOnIdle { shown = to }; compose.waitForIdle() }
    /** As the app does: what is looked at is in the state. */
    private fun on(state: ConversationState, width: Int = 412, height: Int = 915, text: Float = 1f, test: () -> Unit) {
        sent.clear()
        shown = state
        show({ ConversationScreen(shown) { _, action ->
            if (action !is ConversationAction.AtNewest) sent += action
            if (action is ConversationAction.View) shown = shown.copy(sheet = (shown.sheet as ConversationSheet.Viewer).copy(file = action.file))
            if (action == ConversationAction.CloseSheet) shown = shown.copy(sheet = null)
        } }, width, height, text, test = test)
    }
    private fun stop(start: String): SemanticsNode = stops().first { it.speech().joinToString().startsWith(start) }
    private fun has(start: String) = said().any { it.startsWith(start) }
    private fun SemanticsNode.actions() = config.getOrNull(SemanticsActions.CustomActions).orEmpty()
    private fun act(start: String, name: String) { compose.runOnUiThread { stop(start).actions().single { it.label == name }.action() }; compose.waitForIdle() }
    private fun finger(does: TouchInjectionScope.() -> Unit) { compose.onRoot().performTouchInput(does); compose.waitForIdle() }
    /** With the clock held: what was changed is drawn first. */
    private fun pass(ms: Long) { repeat(3) { compose.mainClock.advanceTimeByFrame(); compose.waitForIdle() }; compose.mainClock.advanceTimeBy(ms); compose.waitForIdle() }
    private fun did(action: MessageAction) = ConversationAction.Act("a", action)

    @Test fun aTapOpensThePicture() = on(page(three, file = null)) {
        act("Lin, 20:21", "picture, 2 of 3")
        assertEquals(listOf<ConversationAction>(did(MessageAction.OpenPicture("two"))), sent)
        change(page(three, "two"))
        assertEquals(listOf("Close", "Picture 2 of 3, from Lin · today 20:21 · #general", "Save", "Share", "Report"), said())
    }

    /** Each button is for the picture in sight, and Report for its message. */
    @Test fun itsButtonsAreForThePictureInSight() = on(page(three, "two")) {
        for (word in listOf("Save", "Share", "Report", "Close")) stop(word).press()
        assertEquals(listOf(did(MessageAction.SaveFile("two")), did(MessageAction.ShareFile("two")), did(MessageAction.Do(MessageActionKind.Report)), ConversationAction.CloseSheet), sent)
    }
    @Test fun nobodyReportsTheirOwn() = on(page(three.copy(actions = listOf(MessageActionKind.Delete)), "two")) { assertEquals(listOf("Close", "Picture 2 of 3, from Lin · today 20:21 · #general", "Save", "Share"), said()) }

    @Test fun aFingerTurnsToTheNext() = on(page(three, "two")) {
        finger { swipe(centerRight - Offset(20f, 0f), centerLeft + Offset(20f, 0f), 200) }
        assertEquals(listOf<ConversationAction>(ConversationAction.View("a", "three")), sent)
        assertTrue("${said()}", has("Picture 3 of 3"))
        assertEquals("there is none after it", listOf("Previous", "Zoom in"), stop("Picture").actions().map { it.label })
        act("Picture", "Previous")
        assertTrue("${said()}", has("Picture 2 of 3"))
    }

    /** Pulled down it goes; let go before that it stays, and so does one that was pulled up. */
    @Test fun aFingerPullsItAway() = on(page(three, "two")) {
        finger { swipe(center, center + Offset(0f, 60f), 1000) }
        finger { swipe(center, center - Offset(0f, 600f), 300) }
        assertEquals(emptyList<ConversationAction>(), sent)
        finger { swipe(center, center + Offset(0f, 600f), 300) }
        assertEquals(listOf<ConversationAction>(ConversationAction.CloseSheet), sent)
        assertTrue("${said()}", has("Lin, 20:21"))
    }

    /** What is large is moved by a finger, not turned or pulled away. The next picture is as large as the page. */
    @Test fun whatIsLargeIsMoved() = on(page(three, "two")) {
        finger { pinch(center - Offset(50f, 0f), center - Offset(200f, 0f), center + Offset(50f, 0f), center + Offset(200f, 0f)) }
        assertEquals(listOf("Next", "Previous", "Zoom in", "Zoom out", "Fit"), stop("Picture").actions().map { it.label })
        finger { swipe(center, center + Offset(0f, 600f), 300) }
        finger { swipe(centerRight - Offset(20f, 0f), centerLeft + Offset(20f, 0f), 200) }
        assertEquals(emptyList<ConversationAction>(), sent)
        act("Picture", "Next")
        assertEquals(listOf("Previous", "Zoom in"), stop("Picture").actions().map { it.label })
    }
    @Test fun aReaderCanMakeItLarger() = on(page(three, "two")) {
        act("Picture", "Zoom in")
        act("Picture", "Fit")
        assertEquals(listOf("Next", "Previous", "Zoom in"), stop("Picture").actions().map { it.label })
    }

    /** What the person alone can change stays; the rest is said and goes. */
    @Test fun whatBecameOfSavingIsSaid() {
        on(page(three, "two", SaveResult.Blocked)) {
            compose.mainClock.advanceTimeBy(20_000)
            assertTrue("${said()}", has("Saving to photos is blocked."))
            stop("Settings").press()
            assertEquals(listOf<ConversationAction>(ConversationAction.OpenSettings), sent)
        }
        for ((save, words) in listOf(SaveResult.Saved to "Saved to your photos.", SaveResult.Failed to "This could not be saved.")) on(page(three, "two")) {
            compose.mainClock.autoAdvance = false
            compose.runOnIdle { shown = page(three, "two", save) }
            pass(500)
            assertTrue("${said()}", has(words))
            compose.mainClock.autoAdvance = true
            compose.mainClock.advanceTimeBy(20_000)
            compose.waitForIdle()
            assertTrue("${said()}", !has(words))
        }
    }

    @Test fun aPictureThatDidNotComeCanBeAskedForAgain() = on(page(row(picture("one"), picture("two", PictureState.Failed("E_INTERNAL"))), "two")) {
        assertEquals("one can go on from it", listOf("Previous"), stop("Picture 2 of 2, from Lin · today 20:21 · #general · could not open (E_INTERNAL)").actions().map { it.label })
        stop("Try again").press()
        assertEquals(listOf<ConversationAction>(did(MessageAction.LoadPicture("two"))), sent)
        change(page(row(picture("one"), picture("two", PictureState.Loading)), "two"))
        assertTrue("${said()}", has("Picture 2 of 2, from Lin"))
    }

    @Test fun aLargePictureComesWhenItIsAskedFor() = on(page(row(picture("one"), picture("two", PictureState.Waits("14 MB"))), "two")) {
        stop("Picture 2 of 2, from Lin · today 20:21 · #general · 14 MB · tap to load").press()
        assertEquals(listOf<ConversationAction>(did(MessageAction.LoadPicture("two"))), sent)
        act("Picture", "Previous")
        assertTrue("${said()}", has("Picture 1 of 2"))
    }

    /** With it goes the page over it, and one says why. Also where only the picture has gone. */
    @Test fun aRemovedMessageTakesTheViewerWithIt() = on(page(three, "two")) {
        compose.mainClock.autoAdvance = false
        compose.runOnIdle { shown = page(three.copy(body = MessageBody.Deleted(), files = emptyList(), actions = emptyList()), "two") }
        repeat(3) { pass(500) }
        assertTrue("${said()}", !has("Close") && has("message deleted") && has("That message is no longer available"))
        compose.mainClock.autoAdvance = true
    }

    /** With nothing left to show it goes, whoever still shows it. */
    @Test fun anEmptyViewerClosesItself() {
        var closed = 0
        show({ Viewer(three.copy(files = emptyList()), ConversationSheet.Viewer("a", "one", "today 20:21"), "#general", {}, {}, {}) { closed++ } }) { assertEquals(1, closed) }
    }

    /** What plays, or is about to, stops as the app is left. What stands still is not touched. */
    @Test fun nothingPlaysOnInTheBackground() {
        val of = listOf(MediaStep.Playing("0:18", 0.4f) to true, MediaStep.Loading to true, MediaStep.Paused("0:18", 0.4f) to false, MediaStep.Stopped to false)
        for (sheet in listOf(null, "m")) for ((step, stops) in of) on(page(row(media(if (sheet == null) MediaKind.Sound else MediaKind.Video, step)), sheet)) {
            leave()
            assertEquals("$step, in the viewer: ${sheet != null}", if (stops) listOf(ConversationAction.Act("a", MessageAction.Pause("m"))) else emptyList(), sent)
        }
        on(page(row(media(MediaKind.Sound, MediaStep.Playing("0:18", 0.4f))), null)) { turn(); assertEquals("turned", emptyList<Any>(), sent) }
    }

    /** Whoever blocks somebody while a picture of theirs is large sees no more of it. */
    @Test fun aBlockedPersonsPictureGoes() = on(page(three, "two")) {
        change(page(three.copy(body = MessageBody.Blocked(null)), "two"))
        assertTrue("${said()}", !has("Close") && !has("Picture") && !has("Lin"))
    }

    @Test fun theLargestTextLeavesEveryButton() {
        for ((width, height) in listOf(360 to 640, 640 to 360)) on(page(three, "two", SaveResult.Blocked), width, height, text = 2f) {
            for (word in listOf("Close", "Picture", "Save", "Share", "Report")) assertTrue("$word at $width x $height: ${said()}", has(word))
            assertTrue("the picture has room at $width x $height", stop("Picture").inDp().height >= 100)
        }
    }

    /** The name is the button, and a reader hears of which file. How far it is changes each second, and nobody is told. */
    @Test fun aSoundPlaysInItsRow() = on(page(row(media(MediaKind.Sound, MediaStep.Stopped)), file = null)) {
        val before = said()
        act("Lin, 20:21", "horn.ogg · Play")
        for (step in listOf(MediaStep.Loading, MediaStep.Playing("0:18", 0.4f))) {
            change(page(row(media(MediaKind.Sound, step)), file = null))
            assertEquals("$step", before, said())
            act("Lin, 20:21", "horn.ogg · Pause")
        }
        change(page(row(media(MediaKind.Sound, MediaStep.Paused("0:18", 0.4f))), file = null))
        act("Lin, 20:21", "horn.ogg · Play")
        assertEquals(listOf(MessageAction.Play("m"), MessageAction.Pause("m"), MessageAction.Pause("m"), MessageAction.Play("m")).map { did(it) }, sent)
        assertTrue("and it is seen", parts().any { node -> node.speech().any { "0:18 / 0:42" in it } })
    }

    /** One that this phone cannot play has no button for it. */
    @Test fun whatCannotBePlayedIsOnlySaved() = on(page(row(FileCard.File("m", "horn.ogg", "310 KB", FileState.CannotPlay)), file = null)) {
        assertEquals(listOf("horn.ogg · Save"), stop("Lin, 20:21").actions().map { it.label }.filter { "horn" in it })
    }

    @Test fun aVideoIsSeenLarge() {
        val video = media(MediaKind.Video, MediaStep.Stopped, "troll.mkv")
        on(page(row(video), file = null)) {
            act("Lin, 20:21", "Open troll.mkv")
            change(page(row(video), "m"))
            assertEquals(listOf("Close", "troll.mkv, 1 of 1 · today 20:21 · #general", "troll.mkv · Play", "Save", "Share", "Report"), said())
            stop("troll.mkv · Play").press()
            assertEquals(listOf(did(MessageAction.OpenPicture("m")), did(MessageAction.Play("m"))), sent)
        }
    }

    /** Names of files and of people are nobody's business in a log. */
    @Test fun nothingOfItIsPrinted() {
        val all = "${page(three, "two")} ${media(MediaKind.Video, MediaStep.Playing("0:18", 0.4f), "secret.mkv")} ${ConversationAction.View("a", "secret")}"
        for (word in listOf("today 20:21", "secret")) assertTrue(all, word !in all)
    }
}
