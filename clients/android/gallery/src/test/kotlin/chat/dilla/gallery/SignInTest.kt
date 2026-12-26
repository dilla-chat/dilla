package chat.dilla.gallery

import android.content.Intent
import android.text.InputType
import android.view.View
import android.view.WindowManager
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.LocalSaveableStateRegistry
import androidx.compose.runtime.saveable.SaveableStateRegistry
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.ViewRootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextInputSelection
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.VerbatimTtsAnnotation
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.core.app.ActivityScenario
import chat.dilla.design.DillaTheme
import chat.dilla.design.LocalSecretPages
import chat.dilla.design.LookSettings
import chat.dilla.design.SecretPage
import chat.dilla.design.SecretPages
import chat.dilla.home.HomeAction
import chat.dilla.home.HomeNotice
import chat.dilla.home.HomeRow
import chat.dilla.home.HomeRows
import chat.dilla.home.HomeScreen
import chat.dilla.home.HomeState
import chat.dilla.home.HomeTab
import chat.dilla.home.LastMessage
import chat.dilla.home.ServerHead
import chat.dilla.home.TabMarks
import chat.dilla.home.VoicePerson
import chat.dilla.model.ConnectionLine
import chat.dilla.model.Excerpt
import chat.dilla.model.Mark
import chat.dilla.model.Secret
import chat.dilla.signin.AddDeviceAction
import chat.dilla.signin.AddDeviceScreen
import chat.dilla.signin.AddDeviceState
import chat.dilla.signin.AddedAction
import chat.dilla.signin.AddedScreen
import chat.dilla.signin.AddedState
import chat.dilla.signin.CodeAction
import chat.dilla.signin.CodeKind
import chat.dilla.signin.CodeProblem
import chat.dilla.signin.CodeScreen
import chat.dilla.signin.CodeState
import chat.dilla.signin.KeyHelper
import chat.dilla.signin.KeyProblem
import chat.dilla.signin.PasskeyWay
import chat.dilla.signin.Progress
import chat.dilla.signin.SecondFactor
import chat.dilla.signin.SignInAction
import chat.dilla.signin.SignInProblem
import chat.dilla.signin.SignInScreen
import chat.dilla.signin.SignInState
import chat.dilla.signin.StartAction
import chat.dilla.signin.StartScreen
import chat.dilla.signin.StartState
import java.time.Duration
import kotlin.math.roundToInt
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowSystemClock

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class SignInTest {
    @get:Rule val compose = createEmptyComposeRule()
    @Before fun aReaderRuns() = screenReaderOn(RuntimeEnvironment.getApplication())

    // Forms

    @Test fun theMainButtonIsReachableAtTheWorst() {
        for ((id, button) in listOf("SignIn" to "Continue", "SignInCode" to "Verify", "AddDevice" to "Add device")) {
            open(id, width = 360, height = 640, text = 2f) {
                val fields = compose.onAllNodes(hasSetTextAction())
                fields[fields.fetchSemanticsNodes().lastIndex].performScrollTo().performClick()
                // Only now does the keyboard come up, over the lower part of the page.
                showKeyboard()
                val field = fields.fetchSemanticsNodes().last()
                assertEquals("$id: the field has the focus", true, field.config[SemanticsProperties.Focused])
                assertWhole("$id, the field", field)
                val main = compose.onNode(hasText(button) and hasClickAction()).performScrollTo().fetchSemanticsNode()
                assertWhole("$id, the button", main)
            }
        }
    }
    /** Nothing of it is cut, and it stands between the clock and the keyboard. */
    private fun assertWhole(what: String, node: SemanticsNode) {
        val place = node.inDp().run { Rect(left, top, right, bottom) }
        assertEquals("$what is whole", node.size.height / node.density, place.height, 1f)
        assertTrue("$what at $place", place.top >= Bars.STATUS - 1 && place.bottom <= 640 - KEYBOARD + 1)
    }

    @Test fun whatWasTypedSurvivesEveryStateOfTheScreen() {
        val half = Cast.Secrets.recoveryKey.take(26)
        var state by mutableStateOf(ADD_DEVICE)
        show({ AddDeviceScreen(state) { if (it is AddDeviceAction.Edit) state = state.copy(key = it.key) } }) {
            field().performTextInput(half)
            field().performTextInputSelection(TextRange(5))
            val typed = state
            for (next in listOf(KeyProblem.WrongKey(listOf(4)), KeyProblem.WrongKey(emptyList()), KeyProblem.DamagedData, KeyProblem.TooShort, KeyProblem.BackupCodeTyped, KeyProblem.TooManyDevices).map { typed.copy(problem = it) } + typed.copy(adding = true) + typed) {
                state = next
                assertTyped("$next", half, TextRange(5))
            }
        }
        // The phone is turned, and then the app is left and opened again.
        gallery("id" to "AddDevice") { scenario ->
            field().performTextReplacement(half)
            field().performTextInputSelection(TextRange(7))
            RuntimeEnvironment.setQualifiers("+land")
            scenario.recreate()
            // Where the cursor stood in a key is not kept: a page that is made anew puts it at the end.
            assertTyped("turned", half, TextRange(26))
            field().performTextInputSelection(TextRange(7))
            scenario.moveToState(androidx.lifecycle.Lifecycle.State.CREATED)
            scenario.moveToState(androidx.lifecycle.Lifecycle.State.RESUMED)
            assertTyped("left and back", half, TextRange(7))
        }
    }
    private fun field() = compose.onNode(hasSetTextAction())
    private fun assertTyped(where: String, text: String, cursor: TextRange) {
        // It may be off while the instance is asked, and then takes no text, but it shows what was typed.
        val field = compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsProperties.EditableText)).fetchSemanticsNode().config
        assertEquals(where, text to cursor, field[SemanticsProperties.EditableText].text to field[SemanticsProperties.TextSelectionRange])
    }

    /** A view-model answers a moment later: what was typed meanwhile stays, and what it changes itself comes. */
    @Test fun aSlowAnswerTakesNoLetterAway() {
        var state by mutableStateOf(ADD_DEVICE)
        val sent = mutableListOf<String>()
        show({ AddDeviceScreen(state) { if (it is AddDeviceAction.Edit) sent += it.key.text } }) {
            for (letter in listOf("0", "1", "2")) field().performTextInput(letter)
            assertEquals(listOf("0", "01", "012"), sent)
            for (late in sent) { state = state.copy(key = Secret(late)); assertTyped("answer $late", "012", TextRange(3)) }
            state = state.copy(key = Secret("FROM THE CLIPBOARD"))
            assertTyped("pasted", "FROM THE CLIPBOARD", TextRange(18))
            state = state.copy(key = Secret(""))
            assertTyped("dropped", "", TextRange(0))
        }
    }

    /** What the phone keeps for a stopped app is written to its storage. */
    @Test fun noSecretIsKeptByThePhone() {
        val registry = SaveableStateRegistry(emptyMap()) { true }
        val (password, key) = Cast.Secrets.password to Cast.Secrets.recoveryKey
        show({
            CompositionLocalProvider(LocalSaveableStateRegistry provides registry) {
                Box { SignInScreen(SIGN_IN.copy(password = Secret(password))) {}; AddDeviceScreen(ADD_DEVICE.copy(key = Secret(key))) {}; CodeScreen(CODE) {} }
            }
        }) {
            compose.waitForIdle()
            val saved = registry.performSave()
            val kept = saved.toString()
            // The cursor stands at the end of what was typed, so its place would tell how long the password is.
            assertFalse(kept, saved.values.flatten().any { it == listOf(password.length, password.length) || it == listOf(key.length, key.length) })
            for (secret in listOf(password, key, Cast.Secrets.signInCode)) assertFalse(kept, secret in kept)
        }
    }

    /** A line of the log and the report of a crash print states and actions as they are. */
    @Test fun noSecretIsPrinted() {
        val secrets = listOf(Cast.Secrets.password, Cast.Secrets.signInCode, Cast.Secrets.recoveryKey, BACKUP_CODE, Cast.Invites.raid)
        val (password, digits, key, backup, invite) = secrets.map { Secret(it) }
        for (shown in listOf(
            START.copy(invite = invite), StartAction.EditInvite(invite), SIGN_IN.copy(password = password), SignInAction.EditPassword(password), CODE.copy(code = digits), CodeAction.Edit(digits), CODE.copy(kind = CodeKind.Backup, code = backup), ADD_DEVICE.copy(key = key), AddDeviceAction.Edit(key),
        )) {
            assertTrue("$shown", "•••" in "$shown")
            for (secret in secrets) assertFalse("$shown", secret in "$shown")
        }
    }

    /** The keyboard suggests and learns nothing where it takes a field for a password. */
    @Test fun theKeyboardLearnsNoKey() {
        fun kindOf(which: Int? = null, screen: @Composable () -> Unit): Int {
            var kind = 0
            show(screen) {
                compose.onAllNodes(hasSetTextAction()).run { get(which ?: fetchSemanticsNodes().lastIndex) }.performScrollTo().performClick()
                compose.runOnUiThread { kind = EditorInfo().also { (compose.onAllNodes(isRoot())[0].fetchSemanticsNode().root as ViewRootForTest).view.onCreateInputConnection(it) }.inputType }
            }
            return kind and (InputType.TYPE_MASK_CLASS or InputType.TYPE_MASK_VARIATION)
        }
        val secret = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
        assertEquals("the password", secret, kindOf { SignInScreen(SIGN_IN) {} })
        assertEquals("the key", secret, kindOf { AddDeviceScreen(ADD_DEVICE) {} })
        assertEquals("an invite", secret, kindOf(which = 0) { StartScreen(START) {} })
        assertEquals("an address", InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI, kindOf { StartScreen(START) {} })
        assertEquals("a backup code", secret, kindOf { CodeScreen(CODE.copy(kind = CodeKind.Backup)) {} })
        // It is still to be seen, for who types it from paper.
        show({ AddDeviceScreen(WHOLE_KEY) {} }) { assertFalse(SemanticsProperties.Password in field().fetchSemanticsNode().config) }
    }

    /** The picture of the app among the recent ones, a screenshot and a recording: none of them shows a code or a key. */
    @Test fun aPageWithASecretIsCoveredAndNoOther() {
        fun isCovered(vararg extras: Pair<String, String>): Boolean {
            var covered = false
            gallery(*extras) { scenario -> compose.waitForIdle(); scenario.onActivity { covered = it.window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0 } }
            return covered
        }
        for (id in listOf("SignInCode", "SI-1.3", "AddDevice", "B-1.2")) assertTrue(id, isCovered("id" to id))
        for (id in listOf("SignIn", "SI-2.3", "Added", "Main")) assertFalse(id, isCovered("id" to id))
        // The gallery's own secrets are invented, and somebody has to look at the page.
        assertFalse(isCovered("id" to "AddDevice", "pictures" to "on"))
        // From one page with a secret to the next, and on to one without.
        val changes = mutableListOf<Boolean>()
        var open by mutableStateOf(listOf(1))
        show({ CompositionLocalProvider(LocalSecretPages provides remember { SecretPages { changes += it } }) { for (page in open) key(page) { SecretPage() } } }) {
            for (next in listOf(listOf(1, 2), listOf(2), emptyList())) { open = next; compose.waitForIdle() }
            assertEquals(listOf(true, false), changes)
        }
    }

    /** While the instance is asked, nothing can be typed, but the person is still in the field: a wrong code is typed anew at once. */
    @Test fun theFieldKeepsTheFocusWhileTheInstanceIsAsked() {
        var code by mutableStateOf(CODE)
        val sent = mutableListOf<CodeAction>()
        show({ CodeScreen(code) { sent += it } }) {
            field().performClick()
            assertTrue(isKeyboardUp())
            code = code.copy(busy = true)
            compose.onNode(isFocused()).assert(SemanticsMatcher.keyIsDefined(SemanticsProperties.EditableText))
            // A keyboard that goes and comes again would move the page twice.
            assertTrue(isKeyboardUp())
            field().performTextReplacement("1")
            field().performImeAction()
            assertEquals(emptyList<CodeAction>(), sent)
            assertTyped("busy", Cast.Secrets.signInCode, TextRange(6))
            code = code.copy(code = Secret(""), busy = false, problem = CodeProblem.Wrong)
            compose.onNode(isFocused()).assert(hasSetTextAction())
            assertTrue(isKeyboardUp())
            // Who is not in the field has no keyboard to lose.
            code = code.copy(code = Secret("123456"), problem = null)
            compose.runOnUiThread { content.findFocus()?.clearFocus() }
            compose.waitForIdle()
            code = code.copy(busy = true)
            compose.onNode(hasSetTextAction()).assertDoesNotExist()
        }
    }
    private fun isKeyboardUp(): Boolean {
        compose.waitForIdle()
        return shadowOf(content.context.getSystemService(InputMethodManager::class.java)).isSoftInputVisible
    }

    /** What is refused cannot come back later: once the person has left the field, it shows what the view-model has. */
    @Test fun whatTheViewModelRefusesIsGoneOnceTheFieldIsLeft() {
        var state by mutableStateOf(SIGN_IN)
        show({ SignInScreen(state) { if (it is SignInAction.EditName && it.text.length <= 3) state = state.copy(name = it.text) } }) {
            val name = compose.onNode(hasSetTextAction() and hasText("Username"))
            fun shown() = name.fetchSemanticsNode().config[SemanticsProperties.EditableText].text
            name.performTextInput("ada")
            name.performTextInput("m")
            compose.onNode(hasSetTextAction() and hasText("Password")).requestFocus()
            compose.waitForIdle()
            assertEquals("ada", shown())
            // Later it is a text like any other.
            name.requestFocus()
            state = state.copy(name = "adam")
            compose.waitForIdle()
            assertEquals("adam", shown())
        }
    }

    @Test fun theKeyFieldTakesWhatAKeyCanHold() {
        var state by mutableStateOf(ADD_DEVICE)
        show({ AddDeviceScreen(state) { if (it is AddDeviceAction.Edit) state = state.copy(key = it.key) } }) {
            field().performTextReplacement("01 23-abÖ٣\nc.d")
            assertTyped("cleaned", "01 23-ab cd", TextRange(11))
            assertTrue("${said()}", said().any { "8 of 52 characters" in it })
            // One too many is wrong before the instance is asked, and in words.
            field().performTextReplacement(Cast.Secrets.recoveryKey + "0")
            assertTrue("${said()}", said().any { "A recovery key has 52 characters." in it })
        }
    }

    /** A second tap comes before the screen can show that the first was taken. */
    @Test fun aDoublePressIsOnePress() {
        var state by mutableStateOf(CODE)
        val sent = mutableListOf<CodeAction>()
        show({ CodeScreen(state) { sent += it } }) {
            val verify = compose.onNode(hasText("Verify") and hasClickAction())
            repeat(2) { verify.performClick() }
            assertEquals(1, sent.size)
            // Its state changed, so this is another press.
            state = state.copy(busy = true)
            compose.waitForIdle()
            state = state.copy(busy = false)
            verify.performClick()
            assertEquals(2, sent.size)
            // Nothing came of it. The button is not dead.
            later()
            verify.performClick()
            assertEquals(3, sent.size)
        }
    }

    /** Paste, scanned text and the password manager fill the field without an edit, and what they put there is new as well. */
    @Test fun aKeyFromAHelperIsANewKey() = open("B-1.1") {
        fun isOff() = SemanticsProperties.Disabled in compose.onNode(hasText("Add device") and hasClickAction()).fetchSemanticsNode().config
        assertTrue(isOff())
        compose.onNodeWithText("Paste").performClick()
        assertFalse(isOff())
        assertFalse("${said()}", said().any { "wrong" in it })
    }

    /** Half a key is as long as a backup code. So whether it is one is only asked once the person has stopped typing. */
    @Test fun theKeyIsLookedAtOnceTheFieldIsLeft() {
        val sent = mutableListOf<AddDeviceAction>()
        show({ AddDeviceScreen(ADD_DEVICE) { sent += it } }) {
            assertEquals(emptyList<AddDeviceAction>(), sent)
            field().requestFocus()
            field().performTextInput("0")
            assertFalse("$sent", AddDeviceAction.KeyLeft in sent)
            compose.runOnUiThread { content.findFocus()?.clearFocus() }
            compose.waitForIdle()
            assertEquals(1, sent.count { it == AddDeviceAction.KeyLeft })
        }
    }

    @Test fun anUnfinishedCodeIsNotSent() {
        var state by mutableStateOf(CODE.copy(code = Secret("")))
        val sent = mutableListOf<CodeAction>()
        show({ CodeScreen(state) { sent += it; if (it is CodeAction.Edit) state = state.copy(code = it.code) } }) {
            fun isOff() = SemanticsProperties.Disabled in compose.onNode(hasText("Verify") and hasClickAction()).fetchSemanticsNode().config
            assertTrue(isOff())
            field().performTextInput("12345")
            field().performImeAction()
            assertTrue(isOff())
            assertFalse("$sent", CodeAction.Verify in sent)
            field().performTextInput("6")
            assertFalse(isOff())
            field().performImeAction()
            assertEquals(CodeAction.Verify, sent.last())
        }
    }

    /** What a reader is told by itself is told once, also while a number in it runs down. */
    @Test fun aClockIsNotReadOutEverySecond() {
        var state by mutableStateOf(SIGN_IN.copy(problem = SignInProblem.TooManyTries(42)))
        show({ SignInScreen(state) {} }) {
            fun told() = stops().filter { SemanticsProperties.LiveRegion in it.config }.map { it.speech().joinToString() }
            assertTrue("${told()}", "42" in told().single())
            for (seconds in listOf(41, 40)) { state = state.copy(problem = SignInProblem.TooManyTries(seconds)); assertEquals(emptyList<String>(), told()) }
            assertTrue("it can still be read", said().any { "Try again in 40 s." in it })
        }
    }

    @Test fun anErrorComesInOneVoice() {
        var state by mutableStateOf(SIGN_IN)
        show({ SignInScreen(state) {} }) {
            val password = compose.onNode(hasSetTextAction() and hasText("Password"))
            password.performClick()
            state = state.copy(problem = SignInProblem.WrongPassword)
            // The line below says it by itself. The field where the person is says nothing on top of that,
            assertEquals(1, stops().count { SemanticsProperties.LiveRegion in it.config })
            assertFalse(SemanticsProperties.Error in password.fetchSemanticsNode().config)
            // but it does to who comes back to it.
            compose.onNode(hasSetTextAction() and hasText("Username")).performClick()
            assertTrue(SemanticsProperties.Error in password.fetchSemanticsNode().config)
        }
    }

    @Test fun aBusyButtonSaysSo() {
        fun state(text: String) = compose.onNode(hasText(text) and hasClickAction()).fetchSemanticsNode().config.getOrNull(SemanticsProperties.StateDescription)
        show({ SignInScreen(SIGN_IN.copy(busy = true)) {} }) { assertEquals("checking with the server…", state("Continue")) }
        show({ SignInScreen(SIGN_IN) {} }) { assertEquals(null, state("Continue")) }
        // Here the words of the button say it.
        show({ AddDeviceScreen(WHOLE_KEY.copy(adding = true)) {} }) { assertEquals(null, state("Adding this device to your account…")) }
    }

    @Test fun theKeyIsReadGroupByGroup() = open("B-1.2") {
        val groups = stops().filter { it.speech().singleOrNull()?.matches(Regex("[0-9A-Z]{4}")) == true }
        assertEquals(Cast.Secrets.recoveryKey.chunked(4), groups.map { it.speech().single() })
        assertEquals(13, groups.size)
        // Letter by letter: "0123" is no number.
        for (group in groups) assertTrue(group.config[SemanticsProperties.Text].single().getTtsAnnotations(0, 4).any { it.item is VerbatimTtsAnnotation })
    }

    @Test fun aWrongGroupIsMarkedInWordsToo() {
        var state by mutableStateOf(ADD_DEVICE.copy(key = Secret(Cast.Secrets.recoveryKey), problem = KeyProblem.WrongKey(listOf(4))))
        show({ AddDeviceScreen(state) {} }) {
            fun lookAt() = said().filter { "Look at group" in it }
            fun isOff() = SemanticsProperties.Disabled in compose.onNode(hasText("Add device") and hasClickAction()).fetchSemanticsNode().config
            // The same key is wrong a second time too.
            assertTrue(isOff())
            fun marked() = SemanticsProperties.Error in field().fetchSemanticsNode().config
            assertTrue("${said()}", lookAt().single().endsWith("Look at group 4."))
            assertTrue(marked())
            state = state.copy(problem = KeyProblem.WrongKey(listOf(4, 11)))
            assertTrue("${said()}", lookAt().single().endsWith("Look at groups 4, 11."))
            state = state.copy(problem = KeyProblem.WrongKey(emptyList()))
            assertTrue(marked())
            assertEquals(emptyList<String>(), lookAt())
            assertTrue(isOff())
            state = state.copy(problem = null)
            assertFalse(marked())
            assertFalse(isOff())
        }
    }

    @Test fun theCodeFieldTakesAPastedCode() {
        var state by mutableStateOf(CODE.copy(code = Secret("")))
        val sent = mutableListOf<CodeAction>()
        show({ CodeScreen(state) { sent += it; if (it is CodeAction.Edit) state = state.copy(code = it.code) } }) {
            field().performTextReplacement("123 456")
            assertEquals(listOf<CodeAction>(CodeAction.Edit(Secret("123456"))), sent)
            assertTyped("pasted", "123456", TextRange(6))
            // A seventh digit and a letter are not taken, and nothing is said about it.
            field().performTextInput("7a")
            assertEquals(1, sent.size)
            assertTyped("full", "123456", TextRange(6))
        }
    }

    /** The lit cell is where the next digit goes, wherever the finger went. */
    @Test fun aDigitGoesIntoTheLitCell() {
        var state by mutableStateOf(CODE.copy(code = Secret("4812")))
        show({ CodeScreen(state) { if (it is CodeAction.Edit) state = state.copy(code = it.code) } }) {
            field().performClick()
            field().performTextInputSelection(TextRange(1))
            assertTyped("touched", "4812", TextRange(4))
            field().performTextInput("9")
            assertTyped("typed", "48129", TextRange(5))
        }
    }

    @Test fun everyProblemOfTheKeyHasItsWordsAndItsWayOut() {
        var state: AddDeviceState by mutableStateOf(WHOLE_KEY)
        val sent = mutableListOf<AddDeviceAction>()
        show({ AddDeviceScreen(state) { sent += it } }) {
            fun add() = compose.onNode(hasText("Add device") and hasClickAction())
            fun isOff() = SemanticsProperties.Disabled in add().fetchSemanticsNode().config
            assertFalse(isOff())
            // What would only be refused again is not sent again. A damaged backup may have been mended.
            for ((problem, words) in mapOf(
                KeyProblem.TooShort to "A recovery key has 52 characters.",
                KeyProblem.BackupCodeTyped to "That looks like a backup code",
                KeyProblem.DamagedData to "Your key is not the problem.",
                KeyProblem.TooManyDevices to "already has as many devices as $HOST allows",
            )) {
                state = WHOLE_KEY.copy(problem = problem)
                assertTrue("$problem in ${said()}", said().any { words in it })
                assertEquals("$problem", problem != KeyProblem.DamagedData, isOff())
            }
            compose.onNodeWithText("Try again").performClick()
            state = WHOLE_KEY.copy(problem = KeyProblem.ConnectionDropped)
            // "Try again" is the way on, and there is one.
            assertTrue(isOff())
            compose.onNodeWithText("Try again").performClick()
            assertEquals(AddDeviceAction.Add, sent.removeAt(1))
            assertTyped("dropped", Cast.Secrets.recoveryKey, TextRange(52))
            state = WHOLE_KEY.copy(problem = KeyProblem.TooManyDevices)
            compose.onNodeWithText("Back to instances").performClick()
            assertEquals(listOf(AddDeviceAction.Add, AddDeviceAction.BackToInstances), sent)
            // The typed key is dropped, and one way leads on.
            state = AddDeviceState.SignInRanOut(HOST, "ada")
            compose.onAllNodes(hasSetTextAction()).fetchSemanticsNodes().let { assertEquals(0, it.size) }
            compose.onNodeWithContentDescription("Back").assertDoesNotExist()
            compose.onNodeWithText("Sign in again").performClick()
            assertEquals(AddDeviceAction.SignInAgain, sent.last())
        }
    }

    @Test fun aDroppedConnectionLeavesTheDigits() {
        val sent = mutableListOf<CodeAction>()
        show({ CodeScreen(CODE.copy(problem = CodeProblem.ConnectionDropped)) { sent += it } }) {
            assertTyped("dropped", Cast.Secrets.signInCode, TextRange(6))
            assertFalse("the code is not wrong", SemanticsProperties.Error in field().fetchSemanticsNode().config)
            assertTrue(SemanticsProperties.Disabled in compose.onNode(hasText("Verify") and hasClickAction()).fetchSemanticsNode().config)
            compose.onNodeWithText("Try again").performClick()
            assertEquals(listOf<CodeAction>(CodeAction.Verify), sent)
        }
    }

    @Test fun aBackupCodeTakesTheWayOfTheSixDigits() {
        var state by mutableStateOf(CODE)
        val sent = mutableListOf<CodeAction>()
        show({ CodeScreen(state) { sent += it; if (it is CodeAction.Edit) state = state.copy(code = it.code, problem = null) } }) {
            fun isOff() = SemanticsProperties.Disabled in compose.onNode(hasText("Verify") and hasClickAction()).fetchSemanticsNode().config
            compose.onNodeWithText("Use a backup code").performClick()
            assertEquals(CodeAction.UseBackupCode, sent.last())
            state = CODE.copy(kind = CodeKind.Backup, code = Secret(""))
            // As people type it: in small letters, with what they put between the groups.
            field().performTextInput(BACKUP_CODE.lowercase().dropLast(1).replace('-', ' '))
            field().performImeAction()
            assertTrue(isOff())
            assertFalse("$sent", CodeAction.Verify in sent)
            field().performTextInput("${BACKUP_CODE.last()}")
            assertFalse(isOff())
            field().performImeAction()
            assertEquals(CodeAction.Verify, sent.last())
            // Refused, in the desktop's words. A letter may be misread, so all of it stays, also once the field is left.
            state = state.copy(problem = CodeProblem.Wrong)
            assertTrue("${said()}", said().any { "That backup code did not work." in it })
            compose.runOnUiThread { content.findFocus()?.clearFocus() }
            compose.waitForIdle()
            assertEquals(state.code.text, compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsProperties.EditableText)).fetchSemanticsNode().config[SemanticsProperties.EditableText].text)
            assertFalse(isOff())
            compose.onNodeWithText("Use your authenticator app instead").performClick()
            assertEquals(CodeAction.UseAuthenticatorApp, sent.last())
        }
    }

    /** The page stays after a wrong code, so this is where the instance has enough of them. */
    @Test fun afterTooManyCodesThePageWaits() {
        for (kind in CodeKind.entries) {
            val code = if (kind == CodeKind.Backup) BACKUP_CODE else Cast.Secrets.signInCode
            val sent = mutableListOf<CodeAction>()
            show({ CodeScreen(CODE.copy(kind = kind, code = Secret(code), problem = CodeProblem.TooManyTries(42))) { sent += it } }) {
                assertTrue("${said()}", said().any { "Try again in 42 s." in it })
                assertTrue(SemanticsProperties.Disabled in compose.onNode(hasText("Verify") and hasClickAction()).fetchSemanticsNode().config)
                field().requestFocus()
                field().performImeAction()
                assertEquals(emptyList<CodeAction>(), sent)
            }
        }
    }

    /** One stop: its name, digit by digit what is there, and how much that is. */
    @Test fun theSixDigitsAreOneStop() {
        var state by mutableStateOf(CODE.copy(code = Secret("4812")))
        show({ CodeScreen(state) {} }) {
            assertTrue("${said()}", "Six-digit code, 4812, 4 of 6 digits" in said())
            assertTrue(field().fetchSemanticsNode().config[SemanticsProperties.EditableText].getTtsAnnotations(0, 4).any { it.item is VerbatimTtsAnnotation })
            state = CODE.copy(code = Secret(""))
            assertTrue("${said()}", "Six-digit code, 0 of 6 digits" in said())
        }
    }

    @Test fun gapsInTheHistoryStayUntilTheyAreClosed() {
        var state by mutableStateOf(AddedState(HOST, "ada", Cast.Devices.phone, restored = Progress(10, 10), hasGaps = true))
        show({ AddedScreen(state) { if (it == AddedAction.CloseHistory) state = state.copy(restored = null, hasGaps = false) } }) {
            // Never both: a history with gaps is not restored.
            assertFalse("${said()}", said().any { "is restored" in it })
            compose.onNodeWithContentDescription("Close").performClick()
            assertFalse("${said()}", said().any { "history" in it })
        }
    }

    @Test fun everyWayToSignInSendsItsAction() {
        var state by mutableStateOf(SIGN_IN)
        val sent = mutableListOf<SignInAction>()
        show({ SignInScreen(state) { sent += it } }) {
            fun tap(text: String): SignInAction = sent.run { clear(); later(); compose.onNodeWithText(text).performScrollTo().performClick(); single() }
            assertEquals(SignInAction.SignIn, tap("Continue"))
            assertEquals(SignInAction.UsePasskey, tap("Sign in with a passkey"))
            assertEquals(SignInAction.UseIdentityProvider, tap("Sign in with your identity provider"))
            assertEquals(SignInAction.CreateAccount, tap("Have an invite? Create an account"))
            state = SIGN_IN.copy(problem = SignInProblem.ConnectionDropped)
            assertEquals(SignInAction.SignIn, tap("Try again"))
            state = SIGN_IN.copy(passkey = PasskeyWay.Waiting)
            assertEquals(SignInAction.OpenPageAgain, tap("Open the sign-in page again"))
            assertEquals(SignInAction.CancelPasskey, tap("Cancel"))
            state = SIGN_IN.copy(atProvider = true)
            assertEquals(SignInAction.OpenPageAgain, tap("Open the sign-in page again"))
            assertEquals(SignInAction.CancelProvider, tap("Cancel"))
            assertFalse("${said()}", said().any { "passkey" in it })
            for (problem in listOf(SignInProblem.PasskeyClosed, SignInProblem.PasskeyUnknown, SignInProblem.PasskeyOfAnotherAccount)) {
                state = SIGN_IN.copy(problem = problem)
                assertEquals(SignInAction.UsePasskey, tap("Sign in with a passkey"))
                assertEquals(SignInAction.UsePassword, tap("Use username and password"))
            }
            state = SIGN_IN.copy(problem = SignInProblem.NoSecondFactor("ada"))
            assertEquals(SignInAction.AddSecondFactor(SecondFactor.AuthenticatorApp), tap("Continue"))
            compose.onNodeWithText("Passkey").performClick()
            sent.clear()
            assertEquals(SignInAction.AddSecondFactor(SecondFactor.Passkey), tap("Continue"))
            state = SIGN_IN.copy(problem = SignInProblem.NoRecoveryData("ada"))
            assertEquals(SignInAction.UseAnotherAccount, tap("Sign in with another account"))
            assertEquals(SignInAction.BackToInstances, tap("Back to instances"))
        }
    }

    // Home

    @Test fun aLongChannelNameWrapsAtTheLargestTextAndIsSpokenWhole() = open("410-1.1", width = 360, height = 640, text = 2f) {
        val (general, mark) = part(Cast.Channels.general).inDp() to part("3 new").inDp()
        assertTrue("$mark under $general", mark.top >= general.bottom)
        // Nobody is left out because the text is large.
        for (person in listOf(Cast.mira, Cast.sam, Cast.bjorn)) part(person.name)
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText(Cast.Channels.longName))
        assertTrue("${said()}", "${Cast.Channels.longName}, channel" in said())
        val name = part(Cast.Channels.longName)
        assertFalse("it is whole", name.layout().run { didOverflowHeight || didOverflowWidth || (0 until lineCount).any { isLineEllipsized(it) } })
        assertTrue("on several lines", name.layout().lineCount > 1)
    }

    /** Three lines, then "…", and the reader gets all of it. */
    @Test fun aNameOfFourLinesEndsAfterThree() {
        val name = "screenshots-and-clips-from-saturday-and-from-every-other-day-of-the-whole-week"
        show({ HomeScreen(HOME.copy(rows = HomeRows.Ready(listOf(HomeRow.Channel("long", name, null, Mark.None), HomeRow.Voice("voice", name, emptyList()))))) {} }, width = 360, height = 640, text = 2f) {
            for (row in parts().filter { node -> node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == name } == true }.also { assertEquals(2, it.size) }) {
                assertEquals(3, row.layout().lineCount)
                assertTrue(row.layout().isLineEllipsized(2))
            }
            assertTrue("${said()}", said().any { it.startsWith("$name, channel") } && said().any { it.startsWith("$name, voice channel") })
        }
    }

    /** At large text what stood at the right of a name stands under it. */
    @Test fun nothingStandsBesideANameAtLargeText() {
        fun assertUnder(name: String, other: String) {
            val (above, below) = part(name).inDp() to part(other).inDp()
            assertTrue("$other at $below, $name at $above", below.top >= above.bottom - 1 && below.left < above.left + 8)
        }
        open("AddDevice", text = 2f) { assertUnder("Recovery key", "22 of 52 characters") }
        open("Added", text = 2f) { assertUnder("Restoring your history", "3 of 10") }
        open("Main", text = 2f) { assertUnder(Cast.mira.name, "speaking"); assertUnder(Cast.sam.name, "live") }
    }

    /** What people wrote runs in its own direction, and two of them in one line do not turn each other round. */
    @Test fun aNameFromRightToLeftKeepsItsPlace() {
        val (dana, question) = "דנה" to "מי בא?"
        val rows = listOf(HomeRow.Channel("a", "שאלות?", LastMessage(dana, Excerpt.Text(question)), Mark.None), HomeRow.Channel("b", "b", LastMessage(dana, Excerpt.Text("who?")), Mark.None), HomeRow.Voice("c", "קפה", listOf(VoicePerson(Cast.mira.person()))), HomeRow.Category("d", "פשיטות", folded = true, shown = 1, total = 5))
        show({ HomeScreen(HOME.copy(rows = HomeRows.Ready(rows))) {} }) {
            fun SemanticsNode.at(text: String) = layout().run { layoutInput.text.text.indexOf(text).let { getBoundingBox(it) } }
            // The question mark of a Hebrew name stands at its left, where its line ends.
            val name = part("שאלות?")
            assertTrue(name.at("?").right <= name.at("ש").left)
            // Who wrote it stands at the left of what they wrote, and the mark still ends the question.
            val (hebrew, mixed) = part("$dana: $question") to part("$dana: who?")
            assertTrue(hebrew.at("ד").left < hebrew.at("מ").left && hebrew.at("?").right <= hebrew.at("מ").left)
            assertTrue(mixed.at("ד").left < mixed.at("w").left && mixed.at("?").left >= mixed.at("o").right)
            // A reader gets no sign that nobody typed.
            assertTrue("${said()}", said().none { said -> said.any { it in '\u2066'..'\u2069' } })
            // A folded category says what of it is shown after its name, also after a name from right to left.
            val folded = parts().first { node -> node.config.getOrNull(SemanticsProperties.Text)?.any { "1 of 5" in it.text } == true }
            assertTrue(folded.at("פ").left < folded.at("1 OF 5").left)
            // A name begins where the others begin.
            val coffee = part("קפה")
            assertTrue(coffee.layout().getLineLeft(0) < 1f)
        }
    }

    @Test fun aLongServerNameShrinksBeforeItIsCut() {
        fun size(name: String, width: Int = 412): Pair<Float, Boolean> {
            lateinit var found: Pair<Float, Boolean>
            show({ HomeScreen(HOME.copy(server = HOME.server?.copy(name = name))) {} }, width = width) {
                val input = part(name).layout()
                found = with(input.layoutInput.density) { input.layoutInput.style.fontSize.toPx() / density } to input.isLineEllipsized(0)
            }
            return found
        }
        assertEquals(32f to false, size("Midgard Crew"))
        assertEquals(24f to false, size("Midgard Crew of the North"))
        assertEquals(24f to true, size("Midgard Crew of the North and of the Whole Wide Sea"))
    }

    @Test fun twoQuickWaysBackDoNotCrashTheWalk() = gallery("walk" to "2") { scenario ->
        compose.onNode(hasText("Connect") and hasClickAction()).performScrollTo().performClick()
        compose.waitForIdle()
        scenario.onActivity { activity -> repeat(2) { activity.onBackPressedDispatcher.onBackPressed() } }
        compose.onNodeWithText("Your people.").assertExists()
    }

    @Test fun oneMentionIsNotOneMentions() {
        var state by mutableStateOf(HOME.copy(server = ServerHead("Midgard Crew", online = 4, inVoice = 3, mentionsElsewhere = 1)))
        show({ HomeScreen(state) {} }) {
            assertTrue("${said()}", "Midgard Crew. Switch server. 1 mention in other servers" in said())
            assertTrue("4 online · 3 in voice" in said())
            state = state.copy(server = state.server?.copy(mentionsElsewhere = 0))
            assertTrue("${said()}", "Midgard Crew. Switch server" in said())
        }
    }

    @Test fun theTabsStopGrowing() = open("Main", text = 2f) {
        for (label in listOf("Home", "Messages", "Activity", "You")) {
            val input = part(label).layout().layoutInput
            assertEquals(15f, with(input.density) { input.style.fontSize.toPx() / density }, 0.1f)
        }
    }

    @Test fun theTabsGoWhileThePersonTypes() {
        open("Main") { compose.onNodeWithContentDescription("Home").assertExists() }
        open("Main", keyboard = KEYBOARD) { compose.onNodeWithContentDescription("Home").assertDoesNotExist() }
    }

    @Test fun whoIsInVoiceIsNotToldWhileOffline() {
        var state by mutableStateOf(HOME)
        show({ HomeScreen(state) {} }) {
            assertTrue("${said()}", "Lounge, voice channel, 1 in voice · Mira" in said())
            for (line in listOf(ConnectionLine.Offline, ConnectionLine.Connecting(Cast.Technical.node), ConnectionLine.CatchingUp)) {
                state = HOME.copy(connection = line)
                assertTrue("Lounge, voice channel, 1 in voice" in said())
                assertFalse("$line: ${said()}", said().any { "Mira" in it })
            }
        }
    }

    @Test fun aRowSaysWhatItShows() {
        val row = HomeRow.Channel("general", "general", null, Mark.New(3))
        var state by mutableStateOf(HOME)
        fun said(shown: HomeRow): List<String> { state = HOME.copy(rows = HomeRows.Ready(listOf(shown))); return said() }
        show({ HomeScreen(state) {} }) {
            assertTrue("general, channel · 3 new" in said(row))
            assertTrue("general, channel · 1 mention" in said(row.copy(mark = Mark.Mention(1))))
            assertTrue("general, channel · muted" in said(row.copy(muted = true)))
            assertTrue("general, channel · 2 mentions · muted" in said(row.copy(mark = Mark.Mention(2), muted = true)))
            assertTrue("general, channel · slow" in said(row.copy(mark = Mark.None, isSlow = true)))
            assertTrue("general, channel · checking with the server…" in said(row.copy(checking = true)))
            assertTrue("Raids · 1 of 5 shown, collapsed" in said(HomeRow.Category("raids", "Raids", folded = true, shown = 1, total = 5)))
            assertTrue("Raids, collapsed" in said(HomeRow.Category("raids", "Raids", folded = true, shown = 0, total = 5)))
            val sam = VoicePerson(Cast.sam.person())
            for ((person, words) in listOf(sam to "", sam.copy(speaking = true) to "", sam.copy(live = true) to ", sharing a screen", sam.copy(microphoneOff = true) to ", muted", sam.copy(soundOff = true, microphoneOff = true) to ", deafened",
                sam.copy(isYou = true) to ", you", sam.copy(isYou = true, live = true, microphoneOff = true) to ", you, sharing a screen, muted"))
                said(HomeRow.Voice("lounge", "Lounge", listOf(person, VoicePerson(Cast.mira.person())))).filter { "Sam" in it || "Mira" in it }.let { assertEquals(listOf("Lounge, voice channel, 2 in voice · Sam$words · Mira"), it) }
        }
    }

    @Test fun aRowHasItsActionsForTheFingerAndForAReader() {
        val sent = mutableListOf<HomeAction>()
        show({ HomeScreen(HOME) { sent += it } }) {
            val row = compose.onNodeWithContentDescription("general, channel · 3 new")
            row.performTouchInput { longClick() }
            row.performTouchInput { down(Offset(width * 0.8f, height / 2f)); repeat(10) { moveBy(Offset(-width * 0.05f, 0f)) }; up() }
            assertEquals(listOf(HomeAction.ChannelActions("general"), HomeAction.MarkRead("general")), sent)
            sent.clear()
            val actions = row.fetchSemanticsNode().config[SemanticsActions.CustomActions]
            assertEquals(listOf("Channel actions", "Mark as read"), actions.map { it.label })
            compose.runOnUiThread { actions.forEach { it.action() } }
            assertEquals(listOf(HomeAction.ChannelActions("general"), HomeAction.MarkRead("general")), sent)
            // Half a swipe is none, and what is read has nothing to mark.
            sent.clear()
            row.performTouchInput { down(Offset(width * 0.8f, height / 2f)); repeat(3) { moveBy(Offset(-width * 0.05f, 0f)) }; up() }
            assertEquals(listOf("Channel actions"), compose.onNodeWithContentDescription("officers, channel · private").fetchSemanticsNode().config[SemanticsActions.CustomActions].map { it.label })
            compose.onNodeWithContentDescription("officers, channel · private").performTouchInput { down(Offset(width * 0.8f, height / 2f)); repeat(10) { moveBy(Offset(-width * 0.05f, 0f)) }; up() }
            assertFalse("$sent", sent.any { it is HomeAction.MarkRead })
        }
    }

    @Test fun aListThatDidNotComeCanBeAskedForAgain() {
        val sent = mutableListOf<HomeAction>()
        show({ HomeScreen(HOME.copy(rows = HomeRows.Failed, notice = HomeNotice.AppTooOld)) { sent += it } }) {
            assertTrue("${said()}", said().any { "This server needs a newer client." in it })
            compose.onNodeWithText("Try again").performClick()
            assertEquals(listOf<HomeAction>(HomeAction.TryAgain), sent)
        }
    }

    // Everything

    /** TalkBack presses through the tree of semantics, not on the glass. */
    @Test fun everyControlCanBePressedByAScreenReader() {
        for (fixture in signIn.fixtures) {
            val models = Models().of(fixture.id)
            show({ CompositionLocalProvider(LocalModels provides models) { fixture.screen() } }) {
                val model = models.model<Any?, Any?>("") { error("${fixture.id} has no model") }
                val pressed = controls().map { it.id }
                // While the address is checked everything waits for the answer, and the fields can only be read.
                assertEquals(fixture.id, fixture.id == "A-1.1", controls().none { SemanticsProperties.EditableText !in it.config })
                for (id in pressed) {
                    val control = controls().firstOrNull { it.id == id } ?: continue
                    val before = model.sent.size
                    val isThere = control.config.getOrNull(SemanticsProperties.Selected) == true
                    assertTrue("${fixture.id}: ${control.speech()} takes no press", control.press())
                    compose.waitForIdle()
                    val now = controls().firstOrNull { it.id == id }
                    if (SemanticsProperties.EditableText in control.config) {
                        assertTrue("${fixture.id}: ${control.speech()} has no cursor", now!!.config[SemanticsProperties.Focused])
                        continue
                    }
                    assertTrue("${fixture.id}: ${control.speech()} does nothing", model.sent.size > before || isThere || now?.config?.getOrNull(SemanticsProperties.Selected) == true)
                }
            }
        }
    }

    /** Every stop that the design lists for Home, and what it does. */
    @Test fun everyStopOfHomeIsAControl() {
        val wanted = listOf(
            HomeAction.OpenServers, HomeAction.Search, HomeAction.OpenVoice("lounge"), HomeAction.OpenChannel("general"), HomeAction.ToggleCategory("raids"), HomeAction.OpenChannel("loot"),
            HomeAction.OpenChannel("long"), HomeAction.OpenChannel("officers"), HomeAction.OpenVoice("harbour"), HomeAction.OpenVoice("afk"),
            HomeAction.Tab(HomeTab.Home), HomeAction.Tab(HomeTab.Messages), HomeAction.Tab(HomeTab.Activity), HomeAction.Tab(HomeTab.You),
        )
        // One of them is a text: who is there.
        val listed = Catalogue.entries.single { it.id == "Main" }.spoken.map { it.replace(" · ", ", ") } - "4 online, 3 in voice"
        val models = Models().of("Main")
        show({ CompositionLocalProvider(LocalModels provides models) { signIn.fixtures.single { it.id == "Main" }.screen() } }) {
            for (stop in listed) assertTrue(stop, controls().single { it.speech().joinToString().replace(" · ", ", ") == stop }.press())
            assertEquals(wanted, models.model<HomeState, HomeAction>("") { error("no model") }.sent)
        }
    }

    /** A name given to a whole does not silence its parts by itself: TalkBack would say both. */
    @Test fun nothingIsReadTwice() {
        for (fixture in signIn.fixtures) show({ CompositionLocalProvider(LocalModels provides Models().of(fixture.id)) { fixture.screen() } }) {
            for (stop in stops().filter { SemanticsProperties.ContentDescription in it.config }) {
                val again = stop.children.flatMap { child -> child.withAllBelow().filter { part -> !part.isHidden && !part.config.isMergingSemanticsOfDescendants && part.above().takeWhile { it.id != stop.id }.none { it.config.isMergingSemanticsOfDescendants } } }
                    .flatMap { it.config.getOrNull(SemanticsProperties.Text).orEmpty().map { text -> text.text } + it.config.getOrNull(SemanticsProperties.ContentDescription).orEmpty() }
                assertEquals("${fixture.id}: ${stop.speech()} says its parts as well", emptyList<String>(), again)
            }
        }
    }

    @Test fun pathTwoCanBeWalkedByTouch() = gallery("walk" to "2") {
        fun tap(text: String) = compose.onNode(hasText(text) and hasClickAction()).performScrollTo().performClick()
        fun isAt(title: String) = compose.onNodeWithText(title).assertExists()
        isAt("Your people.")
        tap("Connect")
        isAt("Sign in to $HOST")
        compose.onNode(hasSetTextAction() and hasText("Username")).performTextInput(Cast.ada.handle)
        compose.onNode(hasSetTextAction() and hasText("Password")).performTextInput(Cast.Secrets.password)
        tap("Continue")
        isAt("Enter your code")
        compose.onNodeWithContentDescription("Back").performClick()
        isAt("Sign in to $HOST")
        // What was typed is still there.
        compose.onNode(hasSetTextAction() and hasText(Cast.ada.handle)).assertExists()
        tap("Continue")
        field().performTextInput(Cast.Secrets.signInCode)
        tap("Verify")
        isAt("Add this device")
        tap("Paste")
        tap("Add device")
        isAt("You’re in")
        tap("Open Dilla")
        compose.onNodeWithContentDescription("Lounge, voice channel, 3 in voice · Mira · Sam, sharing a screen · Björn, muted").performClick()
        compose.onNode(SemanticsMatcher.expectValue(SemanticsProperties.Selected, true)).assertExists()
    }

    // Helpers

    private fun open(id: String, width: Int = 412, height: Int = 915, text: Float = 1f, keyboard: Int = 0, test: () -> Unit) =
        show({ CompositionLocalProvider(LocalModels provides Models().of(id)) { signIn.fixtures.single { it.id == id }.screen() } }, width, height, text, keyboard, test)

    private fun show(screen: @Composable () -> Unit, width: Int = 412, height: Int = 915, text: Float = 1f, keyboard: Int = 0, test: () -> Unit) {
        RuntimeEnvironment.setQualifiers("w${width}dp-h${height}dp-port-xhdpi")
        ActivityScenario.launch(ComponentActivity::class.java).use { scenario ->
            // A model of a fixture is made while it is shown: once, not at each recomposition.
            scenario.onActivity { activity ->
                activity.setContent { DillaTheme(LookSettings(text, contrast = false, reducedMotion = false), PlaceholderPictures) { CompositionLocalProvider(LocalSecretPages provides remember { SecretPages {} }) { Box(Modifier.fillMaxSize()) { screen() } } } }
                content = activity.findViewById(android.R.id.content)
                ViewCompat.setOnApplyWindowInsetsListener(content) { _, _ -> bars(shownKeyboard, content.resources.displayMetrics.density) }
            }
            shownKeyboard = keyboard
            tellInsets()
            test()
        }
    }
    private lateinit var content: View
    private var shownKeyboard = 0
    private fun tellInsets() {
        compose.runOnUiThread { ViewCompat.dispatchApplyWindowInsets(content, WindowInsetsCompat.CONSUMED) }
        compose.waitForIdle()
    }
    private fun showKeyboard() {
        shownKeyboard = KEYBOARD
        tellInsets()
    }
    private fun bars(keyboard: Int, density: Float): WindowInsetsCompat = WindowInsetsCompat.Builder(Bars.insets(density))
        .setInsets(WindowInsetsCompat.Type.ime(), Insets.of(0, 0, 0, (keyboard * density).roundToInt()))
        .setVisible(WindowInsetsCompat.Type.ime(), keyboard > 0).build()

    private fun gallery(vararg extras: Pair<String, String>, test: (ActivityScenario<GalleryActivity>) -> Unit) {
        RuntimeEnvironment.setQualifiers("w412dp-h915dp-port-xhdpi")
        val intent = Intent(RuntimeEnvironment.getApplication(), GalleryActivity::class.java).apply { for ((name, value) in extras) putExtra(name, value) }
        ActivityScenario.launch<GalleryActivity>(intent).use(test)
    }

    /** Later than a double tap. */
    private fun later() = ShadowSystemClock.advanceBy(Duration.ofSeconds(1))
    private fun parts() = compose.onAllNodes(isRoot(), useUnmergedTree = true).fetchSemanticsNodes().flatMap { it.withAllBelow() }
    private fun stops(): List<SemanticsNode> {
        val ids = compose.onAllNodes(isRoot()).fetchSemanticsNodes().flatMap { it.withAllBelow() }.map { it.id }.toSet()
        return parts().filter { it.id in ids && !it.isHidden }
    }
    private fun controls() = stops().filter { SemanticsActions.OnClick in it.config && SemanticsProperties.Disabled !in it.config }
    private fun said() = stops().map { it.speech().joinToString() }.filter { it.isNotEmpty() }
    private fun part(text: String) = parts().first { node -> node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == text } == true }
    private fun SemanticsNode.layout(): TextLayoutResult = mutableListOf<TextLayoutResult>().also { config[SemanticsActions.GetTextLayoutResult].action?.invoke(it) }.single()
    private val SemanticsNode.density: Float get() = layoutInfo.density.density
    private fun SemanticsNode.inDp(): Rect = boundsInRoot.run { Rect(left / density, top / density, right / density, bottom / density) }
    private fun SemanticsNode.press(): Boolean = compose.runOnUiThread { (root as ViewRootForTest).view.accessibilityNodeProvider.performAction(id, AccessibilityNodeInfo.ACTION_CLICK, null) }

    private companion object {
        /** In dp, as the brief asks: what a keyboard leaves of a small phone. */
        const val KEYBOARD = 236
        const val HOST = Cast.Hosts.midgard
        val START = StartState(invite = Secret(""), address = "", instances = emptyList(), checking = false, problem = null)
        val SIGN_IN = SignInState(HOST, name = "", password = Secret(""), passkey = PasskeyWay.Offered, problem = null, busy = false)
        val ADD_DEVICE = AddDeviceState.EnterKey(HOST, "ada", key = Secret(""), helpers = KeyHelper.entries.toSet(), problem = null, adding = false)
        val WHOLE_KEY = ADD_DEVICE.copy(key = Secret(Cast.Secrets.recoveryKey))
        val BACKUP_CODE = Cast.backupCodes.first()
        val CODE = CodeState(HOST, "ada", CodeKind.Authenticator, Secret(Cast.Secrets.signInCode), problem = null, busy = false)
        val HOME = HomeState(
            ServerHead("Midgard Crew", online = 4, inVoice = 1, mentionsElsewhere = 0), connection = null,
            HomeRows.Ready(listOf(
                HomeRow.Voice("lounge", "Lounge", listOf(VoicePerson(Cast.mira.person(), speaking = true))),
                HomeRow.Channel("general", "general", null, Mark.New(3)),
                HomeRow.Channel("officers", "officers", null, Mark.None, isPrivate = true),
            )),
            callBar = null, TabMarks(Mark.None, Mark.None), notice = null,
        )
    }
}
