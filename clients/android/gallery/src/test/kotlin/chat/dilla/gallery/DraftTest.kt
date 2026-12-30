package chat.dilla.gallery

import android.os.Bundle
import android.os.Parcel
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextInputSelection
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.text.TextRange
import androidx.test.platform.app.InstrumentationRegistry
import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationRow
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationSheet
import chat.dilla.conversation.ConversationState
import chat.dilla.conversation.Place
import chat.dilla.conversation.Typing
import chat.dilla.gallery.Written.message
import chat.dilla.gallery.Written.text
import chat.dilla.model.CallBar
import chat.dilla.model.CallBarState
import chat.dilla.model.CallPlace
import chat.dilla.model.ConnectionLine
import chat.dilla.model.Editing
import chat.dilla.model.Emoji
import chat.dilla.model.FieldAction
import chat.dilla.model.FieldClosed
import chat.dilla.model.FieldPlace
import chat.dilla.model.FieldState
import chat.dilla.model.FileCard
import chat.dilla.model.MessageBody
import chat.dilla.model.PictureRef
import chat.dilla.model.RemoteId
import chat.dilla.model.ReplyLine
import chat.dilla.model.Returned
import chat.dilla.model.Span
import chat.dilla.model.Suggestion
import chat.dilla.model.UploadKind
import chat.dilla.model.UploadStep
import chat.dilla.model.Written
import java.time.Duration
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.robolectric.RuntimeEnvironment
import org.robolectric.shadows.ShadowSystemClock

/** Nothing that somebody has written is lost, and none of it shows where it was not written. */
@OptIn(ExperimentalTestApi::class)
class DraftTest : OnPhone(conversation) {
    private val words = "the bridge at eight, bring rope"
    private fun with(name: String, text: String = "", id: String = name) = ConversationState(idOf(id), Place.Dm(if (name == "Mira") Cast.mira.person() else Cast.lin.person(), "online"), Content.Rows(emptyList()), FieldState.Open(text, FieldPlace.Person(name)))
    private fun ConversationState.typed(text: String) = copy(field = (field as FieldState.Open).copy(text = text))
    private val sent = mutableListOf<ConversationAction>()
    /** In which conversation. */
    private val said = mutableListOf<RemoteId>()
    private fun edits() = sent.mapNotNull { ((it as? ConversationAction.Field)?.action as? FieldAction.Edit)?.written?.text }

    private var shown by mutableStateOf(with("Mira"))
    /** An app that [keepsUp] shows what is typed at once; one that does not has it, and shows it later. */
    private fun page(start: ConversationState, keepsUp: Boolean = true, test: () -> Unit) {
        shown = start
        sent.clear()
        show({
            ConversationScreen(shown) { of, action ->
                sent += action
                said += of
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
        assertEquals("the app is told for whom", idOf("Mira") to idOf("Lin"), said.first() to said.last())
        change(with("Mira", words))
        assertEquals(words, written())
        change(with("Lin", "and to you"))
        assertEquals("and to you", written())
        change(with("Lin", id = "another Lin"))
        assertEquals("two people of one name", "", written())
        assertEquals("nobody but the person wrote", listOf(words, "and to you"), edits())
    }

    /** What is begun in a thread is not sent to its channel. */
    @Test fun aThreadHasADraftOfItsOwn() {
        val channel = with("general").copy(place = Place.Channel("general", "Midgard Crew", 5))
        val thread = channel.copy(id = idOf("the first message"), place = Place.Thread("general", "Midgard Crew"), field = FieldState.Open("", FieldPlace.Thread))
        page(channel, keepsUp = false) {
            field().performTextInput(words)
            change(thread)
            assertEquals("", written())
            field().performTextInput("in here")
            assertEquals(channel.id to thread.id, said.first() to said.last())
            change(channel.typed(words))
            assertEquals(words, written())
        }
    }

    private fun ConversationState.gives(number: Int, text: String) = copy(field = (field as FieldState.Open).let { it.copy(returned = it.returned + Returned(number, text)) })
    private fun lastWritten() = ((sent.last() as ConversationAction.Field).action as FieldAction.Edit).written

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
        change(shown.gives(1, words))
        assertEquals("$words\n\nsince", written())
        assertEquals("one writes on where one was", TextRange(words.length + 7), cursor())
        field().performTextInput("!")
        assertEquals("$words\n\nsince!", edits().last())
        assertEquals("the app knows that they are there", emptyList<Returned>(), (shown.field as FieldState.Open).returned)
    }

    /** As the engine has them, and in one go. */
    @Test fun whatComesBackTogetherStandsAsItWasWritten() = page(with("Mira")) {
        field().performTextInput("since")
        val open = shown.field as FieldState.Open
        change(shown.copy(field = open.copy(returned = listOf(Returned(2, "second"), Returned(1, "first")))))
        assertEquals("first\n\nsecond\n\nsince", written())
        assertEquals(emptyList<Returned>(), (shown.field as FieldState.Open).returned)
    }

    /** What comes back would end the word, and a dictation would say it again. */
    @Test fun whatComesBackWaitsForTheEndOfAWord() = page(with("Mira")) {
        field().performClick()
        val keyboard = keyboard()
        compose.runOnUiThread { keyboard.setComposingText("bri", 1) }
        compose.waitForIdle()
        change(shown.gives(1, words))
        assertEquals("bri", written())
        compose.runOnUiThread { keyboard.setComposingText("bridge", 1) }
        compose.waitForIdle()
        assertEquals("bridge", written())
        compose.runOnUiThread { keyboard.finishComposingText() }
        compose.waitForIdle()
        assertEquals("$words\n\nbridge", written())
        assertEquals("the app knows that they are there", 1, lastWritten().returned)
    }

    private fun sends() = sent.count { (it as? ConversationAction.Field)?.action is FieldAction.Send }

    /** The words of a change stay in the field, so a second tap would send them again. */
    @Test fun aChangeIsSentOnce() {
        val open = with("Mira").field as FieldState.Open
        page(with("Mira").copy(field = open.copy(text = "older", editing = Editing.Open, writing = 1)), keepsUp = false) {
            repeat(2) { compose.onNode(hasContentDescription("Send")).performTouchInput { click() } }
            assertEquals(1, sends())
        }
    }

    /** A photo that was refused at once is there as before, and Send is no dead button. */
    @Test fun whatWasRefusedCanBeSentAgain() {
        val photo = FileCard.Upload("map", "map.jpg", PictureRef("map"), UploadStep.Ready("2 MB"), kind = UploadKind.Picture)
        page(with("Mira").let { it.copy(field = (it.field as FieldState.Open).copy(files = listOf(photo))) }, keepsUp = false) {
            repeat(2) { compose.onNode(hasContentDescription("Send")).performTouchInput { click() } }
            assertEquals(1, sends())
            ShadowSystemClock.advanceBy(Duration.ofSeconds(1))
            compose.onNode(hasContentDescription("Send")).performTouchInput { click() }
            assertEquals(2, sends())
        }
    }

    /** What the contract asks of an app, as the gallery's does it. */
    @Test fun aSendThatComesLateIsWhatItWas() {
        val draft = FieldState.Open("the draft", FieldPlace.Person("Mira"))
        val change = draft.copy(text = "older", editing = Editing.Open, writing = 1)
        fun send(text: String, writing: Int) = FieldAction.Send(Written(text, null, writing))
        assertEquals("a draft that was sent as the change began: it is sent, and the old message is as it was", change, fieldAfter(change, send("the draft", 0)))
        val late = fieldAfter(change.copy(slowFor = "0:42"), send("the draft", 0))
        assertEquals("or it is given back", listOf("the draft") to "older", late.returned.map { it.text } to late.text)
        val saving = change.copy(editing = Editing.Saving)
        assertEquals("a second send of a change", saving, fieldAfter(saving, send("older", 1)))
        val over = draft.copy(writing = 2)
        assertEquals("and one after it was saved is no new message", over, fieldAfter(over, send("older", 1)))
    }

    /** The list can be older than the words. Only the word that begins with the sign goes. */
    @Test fun aPickTakesNoOtherWord() {
        val mira = Suggestion.Someone(Cast.mira.person())
        val cases = listOf(
            Triple("hi @mira are you there", mira, "hi @mira are you there"),
            Triple("hi @mi", mira, "hi @mira "),
            Triple("(@mi", mira, "(@mira "),
            Triple("(\"@mi", mira, "(\"@mira "),
            Triple("write a@b.se and mi", mira, "write a@b.se and mi@mira "),
            Triple("one\n@mi\ntwo", mira, "one\n@mira \ntwo"),
            Triple("so :gg and more", Suggestion.OfEmoji(Emoji.Sign("\uD83D\uDC4D", "thumbs up")), "so \uD83D\uDC4D and more"),
        )
        for ((before, pick, after) in cases) {
            page(with("Mira").let { it.copy(field = (it.field as FieldState.Open).copy(suggestions = listOf(pick))) }, keepsUp = false) {
                // The list came at the word, and they have written on.
                val word = Regex("^.*?[@:]\\S*", RegexOption.DOT_MATCHES_ALL).find(before)!!.value
                field().performTextInput(word)
                if (word != before) field().performTextInput(before.removePrefix(word))
                compose.onAllNodes(hasClickAction() and (hasText("@mira", substring = true) or hasText("thumbs up", substring = true) or hasContentDescription("thumbs up", substring = true)))[0].performClick()
                assertEquals(after, written())
                assertEquals("one writes on where one was: $before", after.length, cursor().end)
            }
        }
    }

    /** The app still shows the list from before. What is there already stays: a name that was picked, and one from before a sign that is gone. */
    @Test fun aListThatIsLateTakesNoOtherName() = page(with("Mira"), keepsUp = false) {
        fun pick(handle: String) { compose.onNode(hasText("@$handle", substring = true) and hasClickAction()).performClick(); compose.waitForIdle() }
        change(shown.copy(field = (shown.field as FieldState.Open).copy(suggestions = listOf(Suggestion.Someone(Cast.mira.person()), Suggestion.Someone(Cast.lin.person())))))
        field().performTextInput("hi @li")
        pick("lin")
        assertEquals("hi @lin ", written())
        pick("mira")
        assertEquals("a second tap", "hi @lin ", written())
        field().performTextInput("and @mi")
        field().performTextInputSelection(TextRange(13))
        field().performTextReplacement("hi @lin and mi")
        pick("mira")
        assertEquals("hi @lin and mi@mira ", written())
    }

    /** The phone was turned: the page is made anew, and the list is still that from before. */
    @Test fun aListThatIsLateTakesNoNameFromADraft() = page(with("Mira", "hi @lin ").let { it.copy(field = (it.field as FieldState.Open).copy(suggestions = listOf(Suggestion.Someone(Cast.mira.person())))) }, keepsUp = false) {
        compose.onNode(hasText("@mira", substring = true) and hasClickAction()).performClick()
        compose.waitForIdle()
        assertTrue(written(), written().startsWith("hi @lin "))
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
        show({ val kept = rememberSaveableStateHolder(); if (isThere) kept.SaveableStateProvider("page") { ConversationScreen(shown) { _, action -> sent += action } } }) {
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

    /** The field puts the name in itself, at once, so that nobody can write into what it replaces. */
    @Test fun afterAPickOneWritesOnBehindTheName() = page(with("Mira", "\uD83E\uDDCC thanks @mi, you too"), keepsUp = false) {
        field().performTextInputSelection(TextRange(13))
        assertEquals("an emoji is one sign for a person and two units for the phone", 12, lastWritten().cursor)
        field().performTextInputSelection(TextRange(0, 13))
        assertEquals("a piece is marked, and no name is being written", null, lastWritten().cursor)
        field().performTextInputSelection(TextRange(13))
        change(shown.copy(field = (shown.field as FieldState.Open).copy(suggestions = listOf(Suggestion.Someone(Cast.mira.person())))))
        compose.onNode(hasText("@mira", substring = true) and hasClickAction()).performClick()
        assertEquals("\uD83E\uDDCC thanks @mira , you too", written())
        assertEquals("the app knows where it is", FieldAction.Pick(Suggestion.Someone(Cast.mira.person()), 9, Written("\uD83E\uDDCC thanks @mira , you too", 15)), (sent.last() as ConversationAction.Field).action)
        assertTrue("one is still in the field", isIn())
        field().performTextInput("!")
        assertEquals("\uD83E\uDDCC thanks @mira !, you too", written())
    }

    /** An app that takes what the field says one by one, and shows what came of it only when it [catchesUp]. */
    private inner class SlowApp {
        private val inbox = ArrayDeque<FieldAction>()
        val outbox = mutableListOf<String>()
        var state = with("Mira", id = "slow ${count++}")
        private val field get() = state.field as FieldState.Open
        fun takes(of: RemoteId, action: ConversationAction) { if (action is ConversationAction.Field && of == state.id) inbox += action.action }
        fun catchesUp() {
            while (inbox.isNotEmpty()) {
                val action = inbox.removeFirst()
                val after = fieldAfter(field, action)
                if (action is FieldAction.Send && after.returned.none { it.text == action.written.text } && action.written.text.isNotEmpty()) outbox += action.written.text
                state = state.copy(field = after)
            }
            change(state)
        }
        fun offers(vararg names: Suggestion) { state = state.copy(field = field.copy(suggestions = names.toList())); change(state) }
        /** Also while it has not taken yet what the field has said. */
        fun givesBack(text: String) { returns += 1; state = state.gives(returns, text); change(state) }
        private var returns = 100
        fun all() = (outbox + written()).joinToString("|")
    }
    private var count = 0
    /** Does the [steps] in every order in which an app can fall behind: after each step it catches up or not. All that was written is somewhere at the end, and only once. */
    private fun howeverLate(steps: List<SlowApp.() -> Unit>, end: String) {
        lateinit var app: SlowApp
        show({ ConversationScreen(shown) { of, action -> app.takes(of, action) } }) {
            for (late in 0 until (1 shl steps.size)) {
                app = SlowApp()
                change(app.state)
                steps.forEachIndexed { at, step -> app.step(); if (late shr at and 1 == 0) app.catchesUp() }
                app.catchesUp()
                assertEquals("late: ${late.toString(2)}", end, app.all())
                assertEquals("and the app has the same", written(), (app.state.field as FieldState.Open).text)
            }
        }
    }
    private fun type(text: String): SlowApp.() -> Unit = { field().performTextInput(text) }
    private val tapSend: SlowApp.() -> Unit = { compose.onNode(hasContentDescription("Send")).performClick(); compose.waitForIdle() }

    @Test fun quickLettersAfterSendingBeginTheNextMessage() =
        howeverLate(listOf({ type("see you")(); catchesUp(); tapSend() }, type("at"), type(" eight"), tapSend, type("!")), "see you|at eight|!")

    @Test fun quickLettersAfterAPickStandBehindTheName() = howeverLate(
        listOf<SlowApp.() -> Unit>({ type("hi @mi")(); catchesUp(); offers(Suggestion.Someone(Cast.mira.person())) }, type("r"), { compose.onNode(hasText("@mira", substring = true) and hasClickAction()).performClick() }, type("you"), type(" too")), "hi @mira you too",
    )

    @Test fun quickLettersAroundWordsThatComeBackAreKept() =
        howeverLate(listOf(type("one"), type(" two"), { givesBack("refused") }, type(" three"), { givesBack("again") }, type(" four")), "again\n\nrefused\n\none two three four")

    @Test fun quickLettersBeforeALateDraftAreKept() = howeverLate(listOf(type("h"), type("i"), { givesBack("the old draft") }, type("!")), "the old draft\n\nhi!")

    /** The first is refused after the second was begun. */
    @Test fun whatIsRefusedAfterSendingComesBackOnce() =
        howeverLate(listOf({ type("first")(); catchesUp(); tapSend() }, type("sec"), { catchesUp(); givesBack(outbox.removeLast()) }, type("ond")), "first\n\nsecond")

    @Test fun aChangeThatWasNotSavedKeepsItsWords() = page(with("Mira")) {
        val open = shown.field as FieldState.Open
        change(shown.copy(field = open.copy(text = "in. I bring the good shields", editing = Editing.Open, writing = 1)))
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
        change(shown.copy(field = open.copy(text = words, writing = 2)))
        assertEquals(words, written())
    }

    @Test fun aSheetTakesNoWords() = page(with("Mira"), keepsUp = false) {
        field().performClick()
        field().performTextInput(words)
        for (sheet in listOf(ConversationSheet.Attach(), ConversationSheet.TooLarge("video", "troll-fight.mov", "212 MB", null))) {
            change(shown.copy(sheet = sheet))
            assertEquals("nobody can write under it", 0, compose.onAllNodes(hasSetTextAction()).fetchSemanticsNodes().count { it.layoutInfo.isPlaced && it.config.getOrElse(SemanticsProperties.Focused) { false } })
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

    /** Dictation and the keyboard's suggestions break off when a word changes under them. */
    @Test fun anAppThatChangesATextOnItsWayBackChangesNothing() = page(with("Mira"), keepsUp = false) {
        field().performTextInput("see you ")
        field().performTextInputSelection(TextRange(3))
        for (text in listOf("see you", "see", "", "see you ")) {
            change(shown.typed(text))
            assertEquals("see you " to TextRange(3), written() to cursor())
        }
    }

    /** A letter that is typed again and again, and one state that stands for all of them. */
    @Test fun whatWasSentDoesNotComeBack() = page(with("Mira"), keepsUp = false) {
        field().performTextInput("a")
        field().performTextReplacement("")
        field().performTextInput("a")
        change(shown.typed("a"))
        compose.onNode(hasContentDescription("Send")).performClick()
        change(shown.typed(""))
        assertEquals("", written())
        field().performTextInput("b")
        assertEquals("b", edits().last())
    }

    /** It belongs to the draft, which is put aside, and not into the old message. */
    @Test fun whatComesBackDuringAnEditWaitsForTheDraft() = page(with("Mira", "draft"), keepsUp = false) {
        val open = shown.field as FieldState.Open
        val edit = open.copy(text = "old", editing = Editing.Open, writing = 1, returned = listOf(Returned(1, "refused")))
        change(shown.copy(field = edit))
        assertEquals("old", written())
        field().performTextInput("er")
        assertEquals("the app knows that it is no draft", Written("older", 5, writing = 1, returned = 0), lastWritten())
        compose.onNode(hasContentDescription("Send")).performClick()
        assertEquals("a change stays until it is saved", "older", written())
        change(shown.copy(field = edit.copy(text = "draft", editing = null, writing = 2)))
        assertEquals("refused\n\ndraft", written())
        assertEquals(Written("refused\n\ndraft", 14, writing = 2, returned = 1), lastWritten())
    }

    /** A word that the keyboard has not finished. */
    @Test fun aHalfWrittenWordStaysWithTheKeyboard() = page(with("Mira")) {
        field().performClick()
        val keyboard = keyboard()
        compose.runOnUiThread { keyboard.setComposingText("bri", 1) }
        compose.waitForIdle()
        assertEquals("bri", written())
        compose.runOnUiThread { keyboard.setComposingText("bridge", 1) }
        compose.waitForIdle()
        compose.runOnUiThread { keyboard.commitText("bridges ", 1) }
        compose.waitForIdle()
        assertEquals("bridges ", written())
        assertEquals(listOf("bri", "bridge", "bridges "), edits().distinct())
    }

    @Test fun whoHearsThePageIsToldThatThereAreNames() = page(with("Mira", "hi @mi"), keepsUp = false) {
        fun told() = compose.onAllNodes(hasText("to pick from", substring = true)).fetchSemanticsNodes().filter { SemanticsProperties.LiveRegion in it.config }.map { it.config[SemanticsProperties.Text].joinToString() }
        val field = shown.field as FieldState.Open
        assertEquals(emptyList<String>(), told())
        change(shown.copy(field = field.copy(suggestions = listOf(Suggestion.Someone(Cast.mira.person()), Suggestion.Everyone))))
        assertEquals(listOf("2 to pick from"), told())
        change(shown.copy(field = field.copy(suggestions = listOf(Suggestion.Someone(Cast.mira.person())))))
        assertEquals("once for each list, and not with each letter", listOf("2 to pick from"), told())
        change(shown.copy(field = field))
        assertEquals(emptyList<String>(), told())
    }

    /** On its side with a keyboard, and upright with the largest letters under all that can stand over the field. */
    @Test fun theFieldIsWholeWhereverThereIsLittleRoom() {
        val answers = with("Mira", "found it").let { it.copy(content = writingAtTheWorst.content, field = (it.field as FieldState.Open).copy(reply = ReplyLine.To("Mira", excerptOf("send me the map")))) }
        val full = answers.copy(field = (writingAtTheWorst.field as FieldState.Open).copy(text = "$words and shields and the ladder", suggestions = emptyList(), slowFor = "0:42", left = 12, fetchesPreview = true), connection = ConnectionLine.Offline)
        for (text in listOf(1f, 2f)) for ((name, state) in mapOf("an answer" to answers, "all" to full)) for ((width, height, keyboard) in listOf(Triple(640, 360, 180), Triple(360, 640, KEYBOARD))) {
            show({ ConversationScreen(state) { _, _ -> } }, width, height, text, keyboard) {
                val where = "$name, $width x $height at $text"
                assertWhole("the field, $where", field().fetchSemanticsNode())
                assertWhole("Send, $where", compose.onNode(hasContentDescription("Send")).fetchSemanticsNode())
                // The header is there only where a line of the conversation is as well.
                val list = compose.onAllNodes(hasScrollToIndexAction()).fetchSemanticsNodes().firstOrNull { it.layoutInfo.isPlaced }
                val back = compose.onNode(hasContentDescription("Back to messages")).fetchSemanticsNode()
                if (back.layoutInfo.isPlaced && list != null) assertTrue("$where: ${list.boundsInRoot}", list.boundsInRoot.height >= 20 * text * list.layoutInfo.density.density && back.boundsInRoot.bottom <= list.boundsInRoot.top)
                else assertTrue("$where: an answer alone leaves it there upright", state !== answers || width > height)
                // Nothing lies over them.
                val top = field().fetchSemanticsNode().boundsInRoot.top
                // Whoever answers must see it before they send.
                assertWhole("the answer, $where", compose.onNode(hasText("Replying to", substring = true)).fetchSemanticsNode())
                for (other in compose.onAllNodes(hasText("Slow mode", substring = true) or hasText("Replying to", substring = true)).fetchSemanticsNodes()) if (other.layoutInfo.isPlaced) assertTrue("$where: ${other.boundsInRoot} over $top", other.boundsInRoot.bottom <= top)
            }
        }
    }

    /** The largest letters on the smallest phone, with a call and files: while a name is being written there is room for the names, and after it all is there again. */
    @Test fun theNamesHaveRoomAndTheRestComesBack() {
        val room = writingAtTheWorst.copy(
            callBar = CallBar(CallPlace.Dm(idOf(Cast.lin.id), Cast.lin.name), "12:04", CallBarState.Connected),
            field = (writingAtTheWorst.field as FieldState.Open).copy(text = "$words and shields and the long ladder for us all, @mi"),
        )
        var state by mutableStateOf(room)
        show({ ConversationScreen(state) { _, _ -> } }, 360, 640, 2f, KEYBOARD) {
            fun isThere(text: String) = compose.onAllNodes(hasText(text, substring = true) or hasContentDescription(text, substring = true)).fetchSemanticsNodes().any { it.layoutInfo.isPlaced }
            assertWhole("the field", field().fetchSemanticsNode())
            val name = compose.onAllNodes(hasText("@mira", substring = true) and hasClickAction()).fetchSemanticsNodes().single().boundsInRoot
            assertTrue("a whole name: $name", name.height >= 48 * compose.density.density)
            assertTrue("the call is there in one line", isThere("Voice connected · ") && !isThere("12:04"))
            compose.runOnIdle { state = room.copy(field = (room.field as FieldState.Open).copy(suggestions = emptyList(), reply = null)) }
            compose.waitForIdle()
            assertTrue("the files are there", isThere("map.jpg") || isThere("3 files"))
            assertTrue("the call is there", isThere("Voice connected"))
        }
    }

    /** All at once on the smallest phone, beside the keyboard: with the largest letters too the answer, the call, what is written and the button are there. */
    @Test fun nothingThatOneWritesWithIsLostOnASmallPhone() {
        val full = writingAtTheWorst.copy(callBar = CallBar(CallPlace.Dm(idOf(Cast.lin.id), Cast.lin.name), "12:04", CallBarState.Connected), typing = Typing.One("Nameaslongasnamescangetas"))
        for (text in listOf(1f, 2f)) for (typing in listOf(null, full.typing)) show({ ConversationScreen(full.copy(typing = typing)) { _, _ -> } }, 360, 640, text, KEYBOARD) {
            fun there(words: String) = compose.onAllNodes(hasText(words, substring = true) or hasContentDescription(words, substring = true)).fetchSemanticsNodes().filter { it.layoutInfo.isPlaced && it.boundsInRoot.height > 0 }
            assertWhole("the field at $text", field().fetchSemanticsNode())
            assertWhole("Send at $text", compose.onNode(hasContentDescription("Send")).fetchSemanticsNode())
            assertWhole("the way out of the answer at $text", there("Cancel reply").first())
            assertWhole("the call at $text", there("Voice connected").first())
            val name = compose.onAllNodes(hasText("@mira", substring = true) and hasClickAction()).fetchSemanticsNodes().single()
            assertTrue("a whole name at $text", name.inDp().height >= 48)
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
        for (text in listOf(1f, 2f)) show({ ConversationScreen(writingAtTheWorst) { _, action -> sent += action } }, 360, 640, text, KEYBOARD) {
            assertWhole("the field at $text", field().fetchSemanticsNode())
            assertWhole("Send at $text", compose.onNode(hasContentDescription("Send")).fetchSemanticsNode())
            val names = compose.onAllNodes(hasText("@mira", substring = true) and hasClickAction()).fetchSemanticsNodes().single().boundsInRoot
            assertTrue("a name can be picked at $text: $names", names.height >= 48 * compose.density.density)
            // Of the conversation a line is seen, above all that stands over the field.
            val line = compose.onAllNodes(hasText("packing list", substring = true)).fetchSemanticsNodes().first { it.layoutInfo.isPlaced }
            assertTrue("a line at $text: ${line.boundsInRoot}", line.boundsInRoot.height / line.layoutInfo.density.density >= 20 * text)
            assertTrue("and nothing lies over it at $text", minOf(line.boundsInRoot.bottom, compose.onAllNodes(hasScrollToIndexAction()).fetchSemanticsNodes().firstOrNull { it.layoutInfo.isPlaced }?.boundsInRoot?.bottom ?: Float.MAX_VALUE) <= names.top)
        }
    }

    private fun file(id: String, size: String, picture: Boolean = true) = FileCard.Upload(id, id, if (picture) PictureRef(id) else null, UploadStep.Ready(size), isCleaned = true, kind = if (picture) UploadKind.Picture else UploadKind.File)

    @Test fun severalFilesAreCountedAndSaidOneByOne() {
        val two = with("Mira").let { it.copy(field = (it.field as FieldState.Open).copy(mostFiles = 10, files = listOf(file("map.jpg", "2.1 MB"), file("fight.mov", "18 MB", picture = false)))) }
        for (text in listOf(1f, 2f)) show({ ConversationScreen(two) { _, _ -> } }, text = text) {
            for (words in listOf("Attachments, 2 of 10 files", "picture, 1 of 2, 2.1 MB", "Remove map.jpg", "fight.mov, 2 of 2, 18 MB", "Remove fight.mov")) assertEquals("$words at $text: ${said()}", 1, said().count { it == words })
        }
        page(two.copy(field = (two.field as FieldState.Open).run { copy(files = files.take(1)) })) { assertTrue("one is not counted: ${said()}", said().none { "of 10" in it } && said().any { it.startsWith("map.jpg, 2.1 MB") }) }
        page(two.copy(field = (two.field as FieldState.Open).copy(mostFiles = null))) { assertTrue("nobody has said how many: ${said()}", said().none { "Attachments" in it }) }
    }

    @Test fun whatIsAddedIsToldOnce() {
        fun told() = compose.onAllNodes(hasText("added", substring = true)).fetchSemanticsNodes().map { it.config[SemanticsProperties.Text].joinToString() }
        val files = listOf(file("map.jpg", "2.1 MB"), file("sunset.jpg", "840 KB"))
        fun state(files: List<FileCard>, writing: Int = 0) = with("Mira").let { it.copy(field = (it.field as FieldState.Open).copy(files = files, writing = writing)) }
        page(state(files)) { assertEquals("they were there", emptyList<String>(), told()) }
        page(state(emptyList())) {
            change(state(files))
            assertEquals(listOf("2 files added"), told())
            compose.mainClock.advanceTimeBy(10_000)
            compose.waitForIdle()
            change(state(files.take(1)))
            assertEquals("one was taken away", emptyList<String>(), told())
            change(state(files, writing = 1))
            assertEquals("of another draft", emptyList<String>(), told())
        }
    }

    /** What gives way on a low page, and what never does. */
    @Test fun theCallAndTheAnswerAreThereWhateverTheHeight() {
        val call = CallBar(CallPlace.Room("Lounge", "Midgard Crew"), time = null, CallBarState.Connected)
        val answers = with("Mira", "in. I bring the good shields").let { it.copy(content = writingAtTheWorst.content, callBar = call, field = (it.field as FieldState.Open).copy(reply = ReplyLine.To("Björn", excerptOf("raid tonight")))) }
        fun seen(words: String) = compose.onAllNodes(hasText(words, substring = true) or hasContentDescription(words, substring = true)).fetchSemanticsNodes().filter { it.layoutInfo.isPlaced && it.boundsInRoot.height > 0 }
        for (text in listOf(1f, 2f)) for (keyboard in if (text > 1f) listOf(160, 180) else listOf(160, 180, 200)) show({ ConversationScreen(answers) { _, _ -> } }, 640, 360, text, keyboard) {
            val where = "at $text, a keyboard of $keyboard"
            val line = seen("Voice connected").single()
            assertEquals("$where, the call is one line at the top", Bars.STATUS.toFloat(), line.inDp().top, 2f)
            assertTrue("$where: ${line.speech()}", line.speech().joinToString().endsWith("microphone on"))
            assertTrue("$where, it is no button", SemanticsActions.OnClick !in line.config)
            assertWhole("$where, the answer", seen("Replying to").first(), keyboard = false, height = 360 - keyboard)
            assertWhole("$where, Send", compose.onNode(hasContentDescription("Send")).fetchSemanticsNode(), keyboard = false, height = 360 - keyboard)
            assertTrue("$where, the header is gone", seen("Back to messages").isEmpty())
        }
        show({ ConversationScreen(answers) { _, _ -> } }, 360, 640, 1f, KEYBOARD) { assertTrue("upright all of it is there", seen("Back to messages").isNotEmpty() && seen("Mute").isNotEmpty()) }
        show({ ConversationScreen(answers.copy(callBar = call.copy(state = CallBarState.Rejoining))) { _, _ -> } }, 640, 360, 1f, 180) { assertTrue(seen("Rejoining").single().speech().none { "microphone" in it }) }
        show({ ConversationScreen(answers.copy(callBar = call.copy(state = CallBarState.Muted))) { _, _ -> } }, 640, 360, 1f, 180) { assertTrue(seen("Voice connected").single().speech().joinToString().endsWith("muted")) }
    }

    /** Where the conversation has no height to be scrolled, its newest messages are one line each, and say no more than they may. */
    @Test fun aLowPageHasTheNewestMessagesInOneLineEach() {
        fun of(id: String, body: MessageBody) = ConversationRow.Message(message(id, Cast.mira.person(), "20:11", body))
        val answers = with("Mira", "yes").let { it.copy(field = (it.field as FieldState.Open).copy(reply = ReplyLine.To("Björn", excerptOf("raid tonight")))) }
        fun lines(vararg rows: ConversationRow): List<String> {
            var said = emptyList<String>()
            show({ ConversationScreen(answers.copy(content = Content.Rows(rows.toList()))) { _, _ -> } }, 640, 360, 1f, 160) {
                assertTrue("no list", compose.onAllNodes(hasScrollToIndexAction()).fetchSemanticsNodes().none { it.layoutInfo.isPlaced })
                said = said()
            }
            return said
        }
        assertEquals("the newest is the last", listOf("Mira, two", "Mira, three"), lines(of("1", text("one")), of("2", text("two")), of("3", text("three"))).take(2))
        assertEquals(listOf("Mira, Hidden text"), lines(of("1", text(Span.Spoiler("the end")))).take(1))
        val blocked = lines(of("1", MessageBody.Blocked(null)))
        assertEquals("nobody is named: $blocked", "Blocked message", blocked.first())
    }

    /** The page behind is as dark as the sheet is far up, and takes touches once both are gone. */
    @Test fun theDimmingLeavesWithTheSheet() {
        val open = with("Mira").copy(content = writingAtTheWorst.content, sheet = ConversationSheet.Attach())
        fun ground(): Int = android.graphics.Color.blue(painted(parts().first()).getPixel(content.width / 2, (Bars.STATUS + 2) * content.resources.displayMetrics.density.toInt()))
        page(open.copy(sheet = null)) {
            val light = ground()
            change(open)
            compose.mainClock.advanceTimeBy(1_000)
            val dark = ground()
            assertTrue("$dark in $light", dark < light)
            compose.mainClock.autoAdvance = false
            compose.runOnUiThread { shown = open.copy(sheet = null) }
            val steps = (0..20).map { compose.mainClock.advanceTimeByFrame(); ground() }
            compose.mainClock.autoAdvance = true
            compose.waitForIdle()
            assertEquals("$steps", steps.sorted(), steps)
            assertTrue("between the two: $steps", steps.any { it in dark + 1 until light })
            assertEquals("after 220 ms it is gone: $steps", light, steps[15])
            sent.clear()
            compose.onNode(hasContentDescription("Attach a photo or file")).performClick()
            assertEquals(1, sent.size)
        }
    }
}
