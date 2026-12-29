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

    private fun page(field: FieldState.Open = open, height: Int = 915, test: () -> Unit) {
        shown = shown.copy(field = field)
        sent.clear()
        show({
            ConversationScreen(shown) { _, action ->
                if (action !is ConversationAction.Field) return@ConversationScreen
                sent += action.action
                shown = shown.copy(field = fieldAfter(shown.field as FieldState.Open, action.action))
            }
        }, height = height) {
            field().performClick()
            compose.waitForIdle()
            sent.clear()
            test()
        }
    }
    private fun event(action: Int, key: Int, repeat: Int = 0, meta: Int = 0, device: Int = KEYBOARD_ID, flags: Int = 0) {
        compose.runOnUiThread { content.dispatchKeyEvent(KeyEvent(0, 0, action, key, repeat, meta, device, 0, flags, InputDevice.SOURCE_KEYBOARD)) }
        compose.waitForIdle()
    }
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

    /** Japanese and others: Enter takes the word that the input method offers. */
    @Test fun aWordOfTheInputMethodIsNotSent() {
        // The method keeps the word open until it has taken it, and each key is tried with one.
        fun compose(word: String) { compose.runOnUiThread { keyboard().setComposingText(word, 1) }; compose.waitForIdle() }
        page {
            for (key in listOf(KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_ESCAPE)) { compose(" はし"); press(key) }
            assertEquals(0, sends())
        }
        page(open.copy(text = "ask ", suggestions = names, reply = ReplyLine.To("Mira", excerptOf("send me the map")))) {
            for (key in listOf(KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_TAB, KeyEvent.KEYCODE_ESCAPE)) { compose("@mi"); press(key) }
            assertEquals("no name and no answer goes either", emptyList<FieldAction>(), sent.filter { it !is FieldAction.Edit })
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
