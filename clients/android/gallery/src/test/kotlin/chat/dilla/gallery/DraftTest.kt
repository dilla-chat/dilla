package chat.dilla.gallery

import android.os.Bundle
import android.os.Parcel
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextInputSelection
import androidx.compose.ui.text.TextRange
import androidx.test.platform.app.InstrumentationRegistry
import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationSheet
import chat.dilla.conversation.ConversationState
import chat.dilla.conversation.Place
import chat.dilla.conversation.Typing
import chat.dilla.model.CallBar
import chat.dilla.model.CallBarState
import chat.dilla.model.CallPlace
import chat.dilla.model.ConnectionLine
import chat.dilla.model.Editing
import chat.dilla.model.FieldAction
import chat.dilla.model.FieldClosed
import chat.dilla.model.FieldPlace
import chat.dilla.model.FieldState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.robolectric.RuntimeEnvironment

/** Nothing that somebody has written is lost, and none of it shows where it was not written. */
@OptIn(ExperimentalTestApi::class)
class DraftTest : OnPhone(conversation) {
    private val words = "the bridge at eight, bring rope"
    private fun with(name: String, text: String = "", id: String = name) = ConversationState(idOf(id), Place.Dm(if (name == "Mira") Cast.mira.person() else Cast.lin.person(), "online"), Content.Rows(emptyList()), FieldState.Open(text, FieldPlace.Person(name)))
    private fun ConversationState.typed(text: String) = copy(field = (field as FieldState.Open).copy(text = text, cursor = null))
    private val sent = mutableListOf<ConversationAction>()
    private fun edits() = sent.mapNotNull { ((it as? ConversationAction.Field)?.action as? FieldAction.Edit)?.text }

    private var shown by mutableStateOf(with("Mira"))
    /** An app that [keepsUp] shows what is typed at once; one that does not has it, and shows it later. */
    private fun page(start: ConversationState, keepsUp: Boolean = true, test: () -> Unit) {
        shown = start
        sent.clear()
        show({
            ConversationScreen(shown) { action ->
                sent += action
                val field = shown.field
                if (keepsUp && action is ConversationAction.Field && field is FieldState.Open) shown = shown.copy(field = fieldAfter(field, action.action))
            }
        }, test = test)
    }
    private fun change(to: ConversationState) { compose.runOnIdle { shown = to }; compose.waitForIdle() }
    private fun written() = field().fetchSemanticsNode().config[SemanticsProperties.EditableText].text
    private fun cursor() = field().fetchSemanticsNode().config[SemanticsProperties.TextSelectionRange]
    private fun isIn() = field().fetchSemanticsNode().config[SemanticsProperties.Focused]

    /** So nothing is left to be saved when the app is put aside or ended: each letter has gone out as it came. */
    @Test fun everyLetterGoesOutAsItIsTyped() = page(with("Mira"), keepsUp = false) {
        for (at in words.indices) { field().performTextInput(words[at].toString()); assertEquals(words.take(at + 1), edits().last()) }
        assertEquals(words, written())
        assertEquals(words.length, edits().size)
    }

    @Test fun twoConversationsHaveTwoDrafts() = page(with("Mira"), keepsUp = false) {
        field().performTextInput(words)
        change(with("Lin"))
        assertEquals("what was meant for Mira must not stand under Lin", "", written())
        field().performTextInput("and to you")
        change(with("Mira", words))
        assertEquals(words, written())
        change(with("Lin", "and to you"))
        assertEquals("and to you", written())
        change(with("Lin", id = "another Lin"))
        assertEquals("two people of one name", "", written())
        assertEquals("nobody but the person wrote", listOf(words, "and to you"), edits())
    }

    /** The app has the words, but has not come to show them yet. */
    @Test fun whoLeavesTheFieldFindsTheWordsThere() = page(with("Mira"), keepsUp = false) {
        field().performTextInput(words)
        compose.runOnIdle { content.findFocus()?.clearFocus() }
        compose.waitForIdle()
        assertTrue(!isIn())
        assertEquals(words, written())
        field().performClick()
        field().performTextInputSelection(TextRange(written().length))
        field().performTextInput("!")
        assertEquals("$words!", edits().last())
    }

    @Test fun whatWasNotSentComesBackBeforeWhatIsTypedSince() = page(with("Mira")) {
        field().performTextInput("since")
        change(shown.typed("$words\nsince"))
        assertEquals("$words\nsince", written())
        assertEquals("one writes on where one was", TextRange(words.length + 6), cursor())
        field().performTextInput("!")
        assertEquals("$words\nsince!", edits().last())
    }

    @Test fun theDraftSurvivesEveryStateOfTheScreen() = page(with("Mira")) {
        field().performClick()
        field().performTextInput(words)
        field().performTextInputSelection(TextRange(5))
        val start = shown
        val open = start.field as FieldState.Open
        val states = mapOf(
            "no connection" to start.copy(connection = ConnectionLine.Offline), "loading" to start.copy(content = Content.Loading(slow = true)), "waits" to start.copy(content = Content.WaitsForConnection), "typing" to start.copy(typing = Typing.Many),
            "slow mode" to start.copy(field = open.copy(slowFor = "0:42")), "a preview" to start.copy(field = open.copy(fetchesPreview = true)), "too long" to start.copy(field = open.copy(left = -4)), "again" to start,
        )
        for ((name, state) in states) {
            change(state)
            assertEquals(name, words, written())
            assertEquals(name, TextRange(5), cursor())
            assertTrue(name, isIn())
        }
        change(start.copy(field = FieldState.Closed(FieldClosed.TimedOut("21:30"))))
        assertTrue(compose.onAllNodes(hasSetTextAction()).fetchSemanticsNodes().isEmpty())
        change(start)
        assertEquals("once one may write again", words, written())
        assertTrue("a field that goes sends nothing", edits().all { it == words })
    }

    /** The page was ended by the system. A new app starts without the draft, and has it a moment later. */
    @Test fun aDraftThatComesLateIsShown() {
        var isThere by mutableStateOf(true)
        shown = with("Mira", words)
        show({ val kept = rememberSaveableStateHolder(); if (isThere) kept.SaveableStateProvider("page") { ConversationScreen(shown) { sent += it } } }) {
            field().performTextInputSelection(TextRange(5))
            sent.clear()
            compose.runOnIdle { isThere = false }
            compose.waitForIdle()
            compose.runOnIdle { shown = with("Mira"); isThere = true }
            compose.waitForIdle()
            assertEquals("", written())
            change(with("Mira", words))
            assertEquals(words, written())
            assertEquals("an empty field that comes up must not wipe the draft", emptyList<String>(), edits().filter { it != words })
        }
    }

    @Test fun aTurnedPhoneKeepsTheWordsAndTheCursor() = gallery("id" to "41-1.1") { scenario ->
        field().performClick()
        field().performTextInput(words)
        field().performTextInputSelection(TextRange(5))
        RuntimeEnvironment.setQualifiers("+land")
        scenario.recreate()
        compose.waitForIdle()
        assertEquals(words, written())
        assertEquals(TextRange(5), cursor())
    }

    /** What the phone's keyboard does last before a name is picked is still on its way as the name comes. */
    @Test fun afterAPickOneWritesOnBehindTheName() = page(with("Mira", "thanks @mi, you too")) {
        field().performTextInputSelection(TextRange(10))
        assertEquals("the app knows which name is being written", 10, ((sent.last() as ConversationAction.Field).action as FieldAction.Edit).cursor)
        field().performTextInputSelection(TextRange(0, 10))
        assertEquals("a piece is marked, and no name is being written", null, ((sent.last() as ConversationAction.Field).action as FieldAction.Edit).cursor)
        val open = shown.field as FieldState.Open
        change(shown.copy(field = open.copy(text = "thanks @Mira , you too", cursor = 13)))
        assertEquals(TextRange(13), cursor())
        field().performTextInput("!")
        assertEquals("thanks @Mira !, you too", edits().last())
        // An emoji is one sign for a person and two units for the phone.
        change(shown.copy(field = open.copy(text = "\uD83E\uDDCC here", cursor = 1)))
        assertEquals(TextRange(2), cursor())
    }

    @Test fun aChangeThatWasNotSavedKeepsItsWords() = page(with("Mira")) {
        val open = shown.field as FieldState.Open
        change(shown.copy(field = open.copy(text = "in. I bring the good shields", editing = Editing.Open)))
        field().performClick()
        field().performTextInputSelection(TextRange(28))
        field().performTextInput(" and rope")
        val changed = shown.field as FieldState.Open
        change(shown.copy(field = changed.copy(editing = Editing.Saving)))
        assertEquals("in. I bring the good shields and rope", written())
        assertTrue("whoever waits stays in the field", isIn())
        assertTrue("not sent twice", !(shown.field as FieldState.Open).canSend)
        assertEquals("what is on its way cannot be taken back", 0, compose.onAllNodes(hasContentDescription("Cancel")).fetchSemanticsNodes().size)
        field().performTextInput("!")
        assertEquals("nor written on", "in. I bring the good shields and rope", written())
        change(shown.copy(field = changed.copy(editing = Editing.Failed("E_NETWORK"))))
        assertEquals("in. I bring the good shields and rope", written())
        assertTrue(compose.onAllNodes(hasText("E_NETWORK", substring = true)).fetchSemanticsNodes().isNotEmpty())
        assertTrue("one can try again", (shown.field as FieldState.Open).canSend)
        // The draft from before the change comes back with its end.
        change(shown.copy(field = open.copy(text = words)))
        assertEquals(words, written())
    }

    @Test fun aSheetTakesNoWords() = page(with("Mira"), keepsUp = false) {
        field().performClick()
        field().performTextInput(words)
        for (sheet in listOf(ConversationSheet.Attach(), ConversationSheet.TooLarge("video", "troll-fight.mov", "212 MB", null))) {
            change(shown.copy(sheet = sheet))
            change(shown.copy(sheet = null))
            assertEquals(words, written())
        }
        assertTrue("${edits()}", edits().all { it == words })
    }

    /** A sheet is open as the app is ended: nothing of what was written is in what the system saves. */
    @Test fun whatIsSavedHoldsNoWordOfTheDraft() = gallery("id" to "41-1.1") { scenario ->
        field().performClick()
        field().performTextInput(words)
        val saved = Bundle()
        scenario.onActivity { InstrumentationRegistry.getInstrumentation().callActivityOnSaveInstanceState(it, saved) }
        val parcel = Parcel.obtain()
        parcel.writeBundle(saved)
        val bytes = parcel.marshall()
        parcel.recycle()
        assertTrue("there is something in it", bytes.size > 100)
        for (set in listOf(Charsets.UTF_8, Charsets.UTF_16LE)) assertTrue("$set", words.toByteArray(set).toList() !in bytes.toList().windowed(words.toByteArray(set).size))
    }

    /** The largest letters on the smallest phone, with a call and files: while a name is being written there is room for the names, and after it all is there again. */
    @Test fun theNamesHaveRoomAndTheRestComesBack() {
        val room = writingAtTheWorst.copy(
            callBar = CallBar(CallPlace.Dm(Cast.lin.name), "12:04", CallBarState.Connected),
            field = (writingAtTheWorst.field as FieldState.Open).copy(text = "$words and shields and the long ladder for us all, @mi"),
        )
        var state by mutableStateOf(room)
        show({ ConversationScreen(state) {} }, 360, 640, 2f, KEYBOARD) {
            fun isThere(text: String) = compose.onAllNodes(hasText(text, substring = true) or hasContentDescription(text, substring = true)).fetchSemanticsNodes().any { it.layoutInfo.isPlaced }
            assertWhole("the field", field().fetchSemanticsNode())
            val name = compose.onAllNodes(hasText("@mira", substring = true) and hasClickAction()).fetchSemanticsNodes().single().boundsInRoot
            assertTrue("a whole name: $name", name.height >= 48 * compose.density.density)
            assertTrue("the files make room", !isThere("map.jpg"))
            assertTrue("the call makes room", !isThere("12:04"))
            compose.runOnIdle { state = room.copy(field = (room.field as FieldState.Open).copy(suggestions = emptyList(), reply = null)) }
            compose.waitForIdle()
            assertTrue("the files are back", isThere("map.jpg") || isThere("3 files"))
            assertTrue("the call is back", isThere("12:04"))
        }
    }

    /** Path 4: a photo for Mira, with a line of text that was there before the photo. */
    @Test fun pathFourCanBeWalkedByTouch() = gallery("walk" to "4") {
        fun tap(name: String) = compose.onNode((hasText(name, substring = true) or hasContentDescription(name)) and hasClickAction()).performClick()
        field().performTextInput("here it is")
        tap("Attach a photo or file")
        compose.onNodeWithText("Attach · up to 10, 25 MB each").assertExists()
        tap("Photos")
        assertEquals("the sheet is gone", 0, compose.onAllNodes(hasText("Attach · up to 10, 25 MB each")).fetchSemanticsNodes().size)
        compose.onNodeWithText("map.jpg", substring = true).assertExists()
        assertEquals("the words are still there", "here it is", written())
        tap("Send")
        assertEquals("the field is empty", "", written())
        assertEquals("the photo has left the field", 0, compose.onAllNodes(hasContentDescription("Remove map.jpg")).fetchSemanticsNodes().size)
        compose.onAllNodes(hasText("here it is", substring = true)).fetchSemanticsNodes().let { assertTrue("it stands in the conversation", it.isNotEmpty()) }
    }

    /** 48-1.1: the smallest phone, the keyboard, an answer, names to pick from and three files, with small and with the largest letters. */
    @Test fun theFieldAndOneMessageAreVisibleAtTheWorst() {
        for (text in listOf(1f, 2f)) show({ ConversationScreen(writingAtTheWorst) { sent += it } }, 360, 640, text, KEYBOARD) {
            assertWhole("the field at $text", field().fetchSemanticsNode())
            assertWhole("Send at $text", compose.onNode(hasContentDescription("Send")).fetchSemanticsNode())
            val names = compose.onAllNodes(hasText("@mira", substring = true) and hasClickAction()).fetchSemanticsNodes().single().boundsInRoot
            assertTrue("a name can be picked at $text: $names", names.height >= 48 * compose.density.density)
            // Of the conversation a line is seen, above all that stands over the field.
            val list = compose.onNode(hasScrollToIndexAction()).fetchSemanticsNode()
            val line = compose.onAllNodes(hasText("packing list", substring = true)).fetchSemanticsNodes().first().boundsInRoot
            val seen = minOf(line.bottom, list.boundsInRoot.bottom) - maxOf(line.top, list.boundsInRoot.top)
            assertTrue("a line at $text: $seen", seen / list.layoutInfo.density.density >= 20 * text)
            assertTrue("and nothing lies over it at $text", list.boundsInRoot.bottom <= names.top)
        }
    }
}
