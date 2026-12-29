package chat.dilla.gallery

import android.hardware.input.InputManager
import android.view.InputDevice
import android.view.KeyCharacterMap
import android.view.KeyEvent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.performClick
import androidx.compose.ui.text.TextRange
import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationState
import chat.dilla.conversation.Place
import chat.dilla.model.Editing
import chat.dilla.model.FieldAction
import chat.dilla.model.FieldPlace
import chat.dilla.model.FieldState
import chat.dilla.model.ReplyLine
import chat.dilla.model.Suggestion
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf

/** What the keys of a connected keyboard do in the field, and what they leave to the text and to the phone's input method. */
class KeyboardTest : OnPhone(conversation) {
    private val mira = Cast.mira.person()
    private val open = FieldState.Open("here it is", FieldPlace.Person("Mira"))
    private val names = listOf(Suggestion.Someone(mira), Suggestion.Someone(Cast.bjorn.person()), Suggestion.Everyone)
    private val sent = mutableListOf<FieldAction>()
    private var shown by mutableStateOf(ConversationState(idOf("Mira"), Place.Dm(mira, "online"), Content.Rows(emptyList()), open))

    @Before fun devicesAreConnected() {
        val phone = shadowOf(RuntimeEnvironment.getApplication().getSystemService(InputManager::class.java))
        phone.addInputDevice(device(KEYBOARD_ID, InputDevice.KEYBOARD_TYPE_ALPHABETIC))
        phone.addInputDevice(device(READER_ID, InputDevice.KEYBOARD_TYPE_NON_ALPHABETIC))
    }
    /** The builder of the phone's own system is not open to apps. */
    private fun device(id: Int, type: Int): InputDevice {
        val builder = Class.forName("android.view.InputDevice\$Builder").getDeclaredConstructor().apply { isAccessible = true }.newInstance()
        fun set(name: String, value: Int) = builder.javaClass.getMethod(name, Int::class.javaPrimitiveType).invoke(builder, value)
        set("setId", id)
        set("setKeyboardType", type)
        builder.javaClass.getMethod("setKeyCharacterMap", KeyCharacterMap::class.java).invoke(builder, KeyCharacterMap.load(KeyCharacterMap.VIRTUAL_KEYBOARD))
        return builder.javaClass.getMethod("build").invoke(builder) as InputDevice
    }

    private var keepsUp = true
    private fun page(field: FieldState.Open = open, height: Int = 915, test: () -> Unit) {
        shown = shown.copy(field = field)
        sent.clear()
        show({
            ConversationScreen(shown) { _, action ->
                if (action !is ConversationAction.Field) return@ConversationScreen
                sent += action.action
                if (keepsUp) shown = shown.copy(field = fieldAfter(shown.field as FieldState.Open, action.action))
            }
        }, height = height) {
            field().performClick()
            compose.waitForIdle()
            sent.clear()
            test()
        }
    }
    private fun event(action: Int, key: Int, repeat: Int = 0, meta: Int = 0, device: Int = KEYBOARD_ID, flags: Int = 0) {
        // As the phone does it: first who wants it before the input method, then the method, and then the field.
        val event = KeyEvent(0, 0, action, key, repeat, meta, device, 0, flags, InputDevice.SOURCE_KEYBOARD)
        compose.runOnUiThread { if (!content.dispatchKeyEventPreIme(event) && !method(event)) content.dispatchKeyEvent(event) }
        compose.waitForIdle()
    }
    /** What the phone's input method does with a key. Whether it keeps it. */
    private var method: (KeyEvent) -> Boolean = { false }
    /** One that writes everything itself, as Google's does: no key gets to the field. */
    private fun writesAll(event: KeyEvent): Boolean {
        if (event.action == KeyEvent.ACTION_DOWN) keyboard().run { finishComposingText(); commitText(if (event.keyCode == KeyEvent.KEYCODE_ENTER) "\n" else event.unicodeChar.toChar().toString(), 1) }
        return true
    }
    private fun write(words: String) { compose.runOnUiThread { keyboard().commitText(words, 1) }; compose.waitForIdle() }
    private fun compose(word: String) { compose.runOnUiThread { keyboard().setComposingText(word, 1) }; compose.waitForIdle() }
    private fun down(key: Int, repeat: Int = 0, meta: Int = 0, device: Int = KEYBOARD_ID, flags: Int = 0) = event(KeyEvent.ACTION_DOWN, key, repeat, meta, device, flags)
    private fun press(key: Int, meta: Int = 0, device: Int = KEYBOARD_ID, flags: Int = 0) { down(key, 0, meta, device, flags); event(KeyEvent.ACTION_UP, key, 0, meta, device, flags) }
    private fun written() = field().fetchSemanticsNode().config[SemanticsProperties.EditableText].text
    private fun sends() = sent.count { it is FieldAction.Send }
    private fun picked() = sent.mapNotNull { (it as? FieldAction.Pick)?.suggestion }
    private fun marked() = stops().filter { it.config.getOrNull(SemanticsProperties.Selected) == true }.map { it.speech().first() }

    @Test fun enterSends() {
        for (key in listOf(KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER)) page {
            press(key)
            assertEquals(1, sends())
            assertEquals("", written())
            press(key)
            assertEquals("there is nothing to send, and no new line either", 1 to "", sends() to written())
        }
    }

    @Test fun onlyARealKeyboardSends() {
        page { press(KeyEvent.KEYCODE_ENTER, flags = KeyEvent.FLAG_SOFT_KEYBOARD); assertEquals("the one on the screen", 0, sends()) }
        page { press(KeyEvent.KEYCODE_ENTER, device = KeyCharacterMap.VIRTUAL_KEYBOARD); assertEquals("a key that no device sent", 0, sends()) }
        page { press(KeyEvent.KEYCODE_ENTER, device = READER_ID); assertEquals("a barcode reader", 0, sends()) }
        page { compose.runOnUiThread { keyboard().commitText("\n", 1) }; compose.waitForIdle(); assertEquals("the phone's own keyboard writes a line", 0 to "here it is\n", sends() to written()) }
    }

    @Test fun shiftAndEnterMakeANewLine() = page {
        press(KeyEvent.KEYCODE_ENTER, meta = KeyEvent.META_SHIFT_ON or KeyEvent.META_SHIFT_LEFT_ON)
        assertEquals(0 to "here it is\n", sends() to written())
        assertEquals(TextRange("here it is\n".length), field().fetchSemanticsNode().config[SemanticsProperties.TextSelectionRange])
        assertEquals("the app has it", "here it is\n", (sent.last() as FieldAction.Edit).written.text)
        press(KeyEvent.KEYCODE_ENTER, meta = KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON)
        assertEquals("with another key it is not ours", 0, sends())
    }

    /** One press does one thing, with its first event. */
    @Test fun aHeldKeySendsOnce() {
        page {
            down(KeyEvent.KEYCODE_ENTER)
            for (repeat in 1..5) down(KeyEvent.KEYCODE_ENTER, repeat)
            assertEquals(1 to "", sends() to written())
        }
        // It went down on a button, and the field has got the cursor since.
        page {
            for (repeat in 1..5) down(KeyEvent.KEYCODE_ENTER, repeat)
            event(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_ENTER)
            assertEquals(0 to "here it is", sends() to written())
        }
    }

    @Test fun enterTakesANameAndSendsNothing() = page(open.copy(text = "ask @mi", suggestions = names)) {
        down(KeyEvent.KEYCODE_ENTER)
        assertEquals(listOf<Suggestion>(names[0]), picked())
        for (repeat in 1..5) down(KeyEvent.KEYCODE_ENTER, repeat)
        event(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_ENTER)
        assertEquals("still held down it does no more", 1 to 0, picked().size to sends())
        press(KeyEvent.KEYCODE_ENTER)
        assertEquals("the next press sends", 1, sends())
    }

    /** Google's does: the line that it writes is the press. */
    @Test fun enterSendsAlsoWhereTheInputMethodWouldWriteALine() {
        method = ::writesAll
        page {
            press(KeyEvent.KEYCODE_A)
            assertEquals("letters are the method's", "here it isa", written())
            press(KeyEvent.KEYCODE_ENTER)
            assertEquals(1 to "", sends() to written())
        }
        page(open.copy(text = "ask @mi", suggestions = names)) { press(KeyEvent.KEYCODE_ENTER); assertEquals(1 to 0, picked().size to sends()) }
    }

    /** Japanese and others: Enter takes the word that the input method offers, and the next one sends. */
    @Test fun aWordOfTheInputMethodIsNotSent() {
        method = { event -> if (event.action == KeyEvent.ACTION_DOWN && event.keyCode == KeyEvent.KEYCODE_ENTER) keyboard().commitText("橋", 1); true }
        page {
            compose("はし")
            down(KeyEvent.KEYCODE_ENTER)
            for (repeat in 1..3) down(KeyEvent.KEYCODE_ENTER, repeat)
            event(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_ENTER)
            assertEquals("the word is taken, once", 0 to "here it is橋", sends() to written())
            // It has no word any more.
            method = { false }
            press(KeyEvent.KEYCODE_ENTER)
            assertEquals(1, sends())
        }
        // Its Escape gives up the word, and not the answer.
        method = { true }
        page(open.copy(reply = ReplyLine.To("Mira", excerptOf("send me the map")))) { compose("はし"); press(KeyEvent.KEYCODE_ESCAPE); assertEquals(0, sent.count { it is FieldAction.Cancel }) }
    }

    /** Some show the word in their own bar only, and to the field there is none. They have the key first all the same. */
    @Test fun aWordThatTheFieldDoesNotKnowOfIsNotSent() {
        method = { event -> if (event.action == KeyEvent.ACTION_DOWN && event.keyCode == KeyEvent.KEYCODE_ENTER) keyboard().commitText("橋", 1); true }
        page { press(KeyEvent.KEYCODE_ENTER); assertEquals(0 to "here it is橋", sends() to written()) }
        // It takes the word without a letter to the field.
        method = { true }
        page { press(KeyEvent.KEYCODE_ENTER); assertEquals(0 to "here it is", sends() to written()) }
        page(open.copy(reply = ReplyLine.To("Mira", excerptOf("send me the map")))) { press(KeyEvent.KEYCODE_ESCAPE); assertEquals("its Escape neither", 0, sent.count { it is FieldAction.Cancel }) }
    }

    /** Only the one line that the method wrote for this press counts as one, and only that goes. */
    @Test fun nothingButTheLineOfThePressIsAPress() {
        fun stays(where: String, text: String) = assertEquals(where, 0 to text, sends() to written())
        page { method = { true }; press(KeyEvent.KEYCODE_ENTER); write("a pasted text\n"); stays("pasted", "here it is" + "a pasted text\n") }
        page { method = { true }; press(KeyEvent.KEYCODE_ENTER); write("\n\n"); stays("two lines", "here it is\n\n") }
        page { method = { true }; press(KeyEvent.KEYCODE_ENTER); write("橋"); write("\n"); stays("the press was for the word", "here it is橋\n") }
        page {
            method = { true }
            press(KeyEvent.KEYCODE_ENTER)
            press(KeyEvent.KEYCODE_V, meta = KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON)
            write("\n")
            stays("another key came between", "here it is\n")
        }
        page {
            method = { true }
            press(KeyEvent.KEYCODE_ENTER)
            compose.runOnUiThread { keyboard().setSelection(4, 4) }
            compose.waitForIdle()
            write("\n")
            stays("the cursor went elsewhere", "here\n it is")
        }
        // In the middle of the text the line goes from there.
        page {
            method = ::writesAll
            compose.runOnUiThread { keyboard().setSelection(4, 4) }
            compose.waitForIdle()
            press(KeyEvent.KEYCODE_ENTER)
            assertEquals("here it is", (sent.last { it is FieldAction.Send } as FieldAction.Send).written.text)
        }
    }

    /** What cannot be told from a word that was taken is a new line, and never sends half a message. */
    @Test fun aSlowInputMethodSendsNothingIncomplete() {
        method = { true }
        page { press(KeyEvent.KEYCODE_ENTER); write("a"); write("\n"); assertEquals("a letter was still on its way", 0 to "here it isa\n", sends() to written()) }
        page {
            compose("nwo")
            press(KeyEvent.KEYCODE_ENTER)
            compose.runOnUiThread { keyboard().run { commitText("now", 1); commitText("\n", 1) } }
            compose.waitForIdle()
            assertEquals("the last word was corrected", 0 to "here it isnow\n", sends() to written())
        }
        page { repeat(2) { press(KeyEvent.KEYCODE_ENTER) }; repeat(2) { write("\n") }; assertEquals("two presses before the first line came", 1 to "", sends() to written()) }
        page(open.copy(text = "ask @mi", suggestions = names)) {
            repeat(2) { press(KeyEvent.KEYCODE_ENTER) }
            repeat(2) { write("\n") }
            assertEquals("the first took a name, the second sends", Triple(1, 1, ""), Triple(picked().size, sends(), written()))
        }
        // A change stays in the field until the app has it.
        keepsUp = false
        page(open.copy(editing = Editing.Open)) {
            repeat(2) { press(KeyEvent.KEYCODE_ENTER) }
            write("\n")
            shown = shown.copy(field = open.copy(editing = Editing.Saving))
            compose.waitForIdle()
            write("\n")
            assertEquals("a change is saved once, and keeps its text", 1 to "here it is", sends() to written())
        }
    }

    /** Many keep the last word open while one types. What they pass on, or write a line for, they did not want for the word. */
    @Test fun aWordThatIsOnlyOpenIsSentWithTheRest() {
        method = { false }
        page { compose(" now"); press(KeyEvent.KEYCODE_ENTER); assertEquals("passed on", 1 to "", sends() to written()) }
        method = ::writesAll
        page {
            compose(" now")
            press(KeyEvent.KEYCODE_ENTER)
            assertEquals("written as a line", 1 to "", sends() to written())
            assertEquals("without the line", "here it is now", (sent.last { it is FieldAction.Send } as FieldAction.Send).written.text)
        }
        page(open.copy(text = "ask ", suggestions = names)) { compose("@mi"); press(KeyEvent.KEYCODE_ENTER); assertEquals("a name goes first", 1 to 0, picked().size to sends()) }
        page { compose(" now"); press(KeyEvent.KEYCODE_ENTER, meta = KeyEvent.META_SHIFT_ON or KeyEvent.META_SHIFT_LEFT_ON); assertEquals("with Shift it stays a line", 0 to "here it is now\n", sends() to written()) }
        // Long after the key the line is one from the screen.
        page {
            method = { true }
            compose(" now")
            press(KeyEvent.KEYCODE_ENTER)
            later()
            compose.runOnUiThread { keyboard().commitText("\n", 1) }
            compose.waitForIdle()
            assertEquals(0, sends())
        }
    }

    /** The word that was closed is gone with its message. */
    @Test fun theNextMessageHasNamesAgain() = page(open.copy(text = "@mi", suggestions = names)) {
        press(KeyEvent.KEYCODE_ESCAPE)
        press(KeyEvent.KEYCODE_ENTER)
        assertEquals(1, sends())
        shown = shown.copy(field = (shown.field as FieldState.Open).copy(suggestions = names))
        compose.runOnUiThread { keyboard().commitText("@", 1) }
        compose.waitForIdle()
        assertEquals("${said()}", 1, said().count { "@bjorn" in it })
    }

    /** An app that is slow still has the names of a word that is done. */
    @Test fun aListThatIsLateTakesNoEnter() {
        keepsUp = false
        page(open.copy(text = "ask @mi", suggestions = names)) {
            press(KeyEvent.KEYCODE_ENTER)
            press(KeyEvent.KEYCODE_ENTER)
            assertEquals("the second one sends", 1 to 1, picked().size to sends())
        }
        page(open.copy(text = "ask @mi", suggestions = names)) {
            compose.runOnUiThread { keyboard().commitText(" ", 1) }
            compose.waitForIdle()
            press(KeyEvent.KEYCODE_ENTER)
            assertEquals("behind the word there is none to take", 0 to 1, picked().size to sends())
        }
    }

    @Test fun theArrowsGoThroughTheNames() = page(open.copy(text = "ask @mi", suggestions = names)) {
        press(KeyEvent.KEYCODE_DPAD_DOWN)
        assertEquals(listOf("Björn"), marked())
        press(KeyEvent.KEYCODE_DPAD_UP)
        press(KeyEvent.KEYCODE_DPAD_UP)
        assertEquals("and around", 1, marked().size)
        press(KeyEvent.KEYCODE_TAB)
        assertEquals(listOf<Suggestion>(Suggestion.Everyone), picked())
        assertEquals(0, sends())
    }

    @Test fun escapeClosesTheNamesFirstAndThenTheAnswer() = page(open.copy(text = "ask @mi", suggestions = names, reply = ReplyLine.To("Mira", excerptOf("send me the map")))) {
        fun offered() = said().count { "@bjorn" in it }
        assertEquals(1, offered())
        press(KeyEvent.KEYCODE_ESCAPE)
        assertEquals("the names are gone, the answer stands", 0 to 0, offered() to sent.count { it is FieldAction.Cancel })
        compose.runOnUiThread { keyboard().commitText("r", 1) }
        compose.waitForIdle()
        assertEquals("for the same word they stay away", 0, offered())
        press(KeyEvent.KEYCODE_ESCAPE)
        assertEquals(1, sent.count { it is FieldAction.Cancel })
        shown = shown.copy(field = (shown.field as FieldState.Open).copy(suggestions = names))
        compose.runOnUiThread { keyboard().commitText(" @b", 1) }
        compose.waitForIdle()
        assertEquals("another word has names again", 1, offered())
    }

    @Test fun aChangeIsSavedAndGivenUpWithTheKeys() {
        page(open.copy(editing = Editing.Open)) { press(KeyEvent.KEYCODE_ENTER); assertEquals(1, sends()) }
        page(open.copy(editing = Editing.Open)) { press(KeyEvent.KEYCODE_ESCAPE); assertEquals(1, sent.count { it is FieldAction.Cancel }) }
        page(open.copy(editing = Editing.Open)) { compose.runOnIdle { shown = shown.copy(field = open.copy(editing = Editing.Saving)) }; compose.waitForIdle(); for (key in listOf(KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_ESCAPE)) press(key); assertEquals("while it is saved nothing goes", emptyList<FieldAction>(), sent.toList()) }
        page { press(KeyEvent.KEYCODE_ESCAPE); assertEquals("there is nothing to give up", emptyList<FieldAction>(), sent.toList()) }
    }

    @Test fun theHintIsThereWithAKeyboardOnly() {
        val hint = "Enter sends · Shift + Enter makes a new line"
        page { assertTrue("${said()}", said().none { "Enter sends" in it }) }
        // As the phone says it, folded out.
        open("Open-3.10") { assertTrue("${said()}", hint in said() && said().any { it != hint && "Enter sends" in it }) }
        open("Open-3.10", height = 400) { assertTrue("a low page has no room for it", said().none { it == hint }) }
    }

    private companion object {
        const val KEYBOARD_ID = 7
        const val READER_ID = 8
    }
}
