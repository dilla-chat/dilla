package chat.dilla.gallery

import android.text.InputType
import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.LocalSaveableStateRegistry
import androidx.compose.runtime.saveable.SaveableStateRegistry
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.LiveRegionMode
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
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.VerbatimTtsAnnotation
import chat.dilla.design.LocalSecretPages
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
import chat.dilla.model.Mark
import chat.dilla.model.Progress
import chat.dilla.model.SecondFactor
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
import chat.dilla.signin.SignInAction
import chat.dilla.signin.SignInProblem
import chat.dilla.signin.SignInScreen
import chat.dilla.signin.SignInState
import chat.dilla.signin.StartAction
import chat.dilla.signin.StartScreen
import chat.dilla.signin.StartState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class SignInTest : OnPhone(signIn) {
    @Test fun anotherQuestionIsANewPage() = open("SignInCode", width = 360, height = 640, text = 2f) {
        compose.onNode(hasText("Use a backup code") and hasClickAction()).performScrollTo().performClick()
        compose.waitForIdle()
        val title = stops().first { SemanticsProperties.Heading in it.config }
        assertEquals(true, title.config.getOrNull(SemanticsProperties.Focused))
        assertTrue("${title.inDp()}", title.inDp().top >= Bars.STATUS)
    }

    // Forms

    @Test fun theMainButtonIsReachableAtTheWorst() {
        for ((id, button) in listOf("SignIn" to "Continue", "SignInCode" to "Verify", "AddDevice" to "Add device")) assertReachable(id, button)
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

    /** A backup code works once, and the first try of the person may be the one that used it. Nobody is told to take the next one without that. */
    @Test fun aBackupCodeThatMayHaveArrivedMayBeUsed() {
        val maybe = "The connection dropped on an earlier try, so this code may already be used."
        val refused = "That backup code did not work. Try another one."
        val code = CODE.copy(kind = CodeKind.Backup, code = Secret(BACKUP_CODE), problem = CodeProblem.Wrong)
        var state by mutableStateOf(code.copy(unanswered = code.code))
        // What is announced, each part once, with how it is said. Two announcements at once are said in the order of their haste and not of the page.
        fun announced() = parts().filter { SemanticsProperties.LiveRegion in it.config && it.speech().isNotEmpty() }.map { it.config[SemanticsProperties.LiveRegion] to it.speech() }
        show({ CodeScreen(state) {} }) {
            assertEquals(listOf(LiveRegionMode.Assertive to listOf(maybe, refused)), announced())
            state = code
            compose.waitForIdle()
            assertEquals(listOf(LiveRegionMode.Assertive to listOf(refused)), announced())
            // While nobody was refused there is nothing to explain, and a code of the app is over after half a minute anyway.
            for (other in listOf(code.copy(problem = CodeProblem.ConnectionDropped, unanswered = code.code), CODE.copy(problem = CodeProblem.Wrong, unanswered = CODE.code))) {
                state = other
                compose.waitForIdle()
                assertFalse("${said()}", said().any { maybe in it })
            }
        }
    }

    /** What is known goes with the code that was sent, and not with what the field held since. */
    @Test fun aLetterOutAndInAgainIsTheSameCode() {
        val sent = CODE.copy(kind = CodeKind.Backup, code = Secret(BACKUP_CODE), problem = CodeProblem.Wrong, unanswered = Secret(BACKUP_CODE))
        fun CodeState.edit(text: String) = copy(code = Secret(text), problem = null)
        assertTrue(sent.mayHaveArrived)
        assertFalse(sent.edit(BACKUP_CODE.dropLast(1)).mayHaveArrived)
        for (same in listOf(BACKUP_CODE, BACKUP_CODE.replace("-", ""), BACKUP_CODE.lowercase(), " " + BACKUP_CODE.replace("-", " "))) assertTrue(same, sent.edit(BACKUP_CODE.dropLast(1)).edit(same).mayHaveArrived)
        assertFalse(sent.edit(BACKUP_CODE.dropLast(1) + "R").mayHaveArrived)
        assertFalse(sent.edit("").mayHaveArrived)
        assertFalse(sent.copy(unanswered = null).mayHaveArrived)
        assertFalse(sent.copy(kind = CodeKind.Authenticator).mayHaveArrived)
    }

    /** This phone may be the one that is too many. Nobody removes another device before they know. */
    @Test fun aPhoneThatMayBeAddedIsLookedForFirst() {
        val maybe = "so this phone may already be one of your devices. Look for it in Settings before you remove another one."
        var state by mutableStateOf(WHOLE_KEY.copy(problem = KeyProblem.TooManyDevices, mayHaveArrived = true))
        show({ AddDeviceScreen(state) {} }) {
            val stop = said().single { "Remove one in Settings" in it }
            assertTrue(stop, maybe in stop && stop.indexOf(maybe) < stop.indexOf("Remove one"))
            compose.onNodeWithText("Try again").assertExists()
            state = state.copy(mayHaveArrived = false)
            compose.waitForIdle()
            assertFalse("${said()}", said().any { maybe in it })
        }
    }

    /** Red says that the field is wrong, and here the words say that the key is right. */
    @Test fun aRightKeyIsNotRed() {
        var state by mutableStateOf(WHOLE_KEY.copy(problem = KeyProblem.DamagedData))
        fun isRed() = SemanticsProperties.Error in field().fetchSemanticsNode().config
        show({ AddDeviceScreen(state) {} }) {
            assertFalse(isRed())
            state = WHOLE_KEY.copy(problem = KeyProblem.WrongKey(emptyList()))
            compose.waitForIdle()
            assertTrue(isRed())
        }
    }

    @Test fun tooManyTriesWaitWithTheKeyInTheField() {
        fun canAdd() = SemanticsProperties.Disabled !in compose.onNode(hasText("Add device") and hasClickAction()).fetchSemanticsNode().config
        open("States-SI-2:state=waiting") {
            val wait = "Too many sign-in attempts. Try again in 42 s."
            compose.onNodeWithText(wait).assertExists()
            assertFalse(canAdd())
            // Neither what is typed nor what is pasted ends it.
            field().performTextReplacement(Cast.Secrets.recoveryKey.reversed())
            compose.onNodeWithText(wait).assertExists()
            compose.onNodeWithText("Paste").performClick()
            compose.onNodeWithText(wait).assertExists()
            assertFalse(canAdd())
            assertTyped("waiting", Cast.Secrets.recoveryKey, TextRange(52))
        }
        // The instance does not always say how long.
        show({ AddDeviceScreen(WHOLE_KEY.copy(problem = KeyProblem.TooManyTries(null))) {} }) {
            compose.onNodeWithText("Too many attempts from this network. Wait a few minutes, then try again.").assertExists()
            assertTrue(canAdd())
        }
    }

    /** The words above it say the same. Over Home it is a stop: there the words are short. */
    @Test fun theBarOfTheHistoryIsNoStopOfItsOwnHere() = open("Added") {
        assertTrue("${said()}", said().any { "3 of 10" in it })
        assertFalse("${said()}", "History restored" in said())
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

    /** The list leaves "selected" to the system, so all four entries read the same there. */
    @Test fun theTabOfThePageIsTheSelectedOne() {
        for ((id, name) in listOf("home" to "Home", "dms" to "Messages", "activity" to "Activity", "you" to "You")) open("Tabs:active=$id") {
            val selected = compose.onAllNodes(SemanticsMatcher.expectValue(SemanticsProperties.Selected, true)).fetchSemanticsNodes()
            assertEquals(id, listOf(name), selected.map { it.speech().first().substringBefore(" · ") })
        }
    }

    @Test fun aLongChannelNameWrapsAtTheLargestTextAndIsSpokenWhole() = open("410-1.1", width = 360, height = 640, text = 2f) {
        val (general, mark) = part(Cast.Channels.general).inDp() to part("3 new").inDp()
        assertTrue("$mark under $general", mark.top >= general.bottom)
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText(Cast.Channels.longName))
        assertTrue("${said()}", "${Cast.Channels.longName}, channel" in said())
        val name = part(Cast.Channels.longName)
        assertFalse("it is whole", name.layout().run { didOverflowHeight || didOverflowWidth || (0 until lineCount).any { isLineEllipsized(it) } })
        assertTrue("on several lines", name.layout().lineCount > 1)
    }

    @Test fun nobodyInVoiceIsLeftOutBecauseTheTextIsLarge() = open("Main", width = 360, height = 640, text = 2f) {
        for (person in listOf(Cast.mira, Cast.sam, Cast.bjorn)) part(person.name)
    }

    /** Three lines, then "…", and the reader gets all of it. */
    @Test fun aNameOfFourLinesEndsAfterThree() {
        val name = "screenshots-and-clips-from-saturday-and-from-every-other-day-of-the-whole-week"
        show({ HomeScreen(HOME.copy(rows = HomeRows.Ready(listOf(HomeRow.Channel(idOf("long"), name, null, Mark.None), HomeRow.Voice(idOf("voice"), name, emptyList()))))) {} }, width = 360, height = 640, text = 2f) {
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
        val rows = listOf(HomeRow.Channel(idOf("a"), "שאלות?", LastMessage(dana, excerptOf(question)), Mark.None), HomeRow.Channel(idOf("b"), "b", LastMessage(dana, excerptOf("who?")), Mark.None), HomeRow.Voice(idOf("c"), "קפה", listOf(VoicePerson(Cast.mira.person()))), HomeRow.Category(idOf("d"), "פשיטות", folded = true, shown = 1, total = 5))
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
        var state by mutableStateOf(HOME.copy(server = ServerHead(Cast.midgard.at, "Midgard Crew", online = 4, inVoice = 3, mentionsElsewhere = 1)))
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
        val row = HomeRow.Channel(idOf("general"), "general", null, Mark.New(3))
        var state by mutableStateOf(HOME)
        fun said(shown: HomeRow): List<String> { state = HOME.copy(rows = HomeRows.Ready(listOf(shown))); return said() }
        show({ HomeScreen(state) {} }) {
            assertTrue("general, channel · 3 new" in said(row))
            assertTrue("general, channel · 1 mention" in said(row.copy(mark = Mark.Mention(1))))
            assertTrue("general, channel · muted" in said(row.copy(muted = true)))
            assertTrue("general, channel · 2 mentions · muted" in said(row.copy(mark = Mark.Mention(2), muted = true)))
            assertTrue("general, channel · slow" in said(row.copy(mark = Mark.None, isSlow = true)))
            assertTrue("general, channel · checking with the server…" in said(row.copy(checking = true)))
            assertTrue("Raids · 1 of 5 shown, collapsed" in said(HomeRow.Category(idOf("raids"), "Raids", folded = true, shown = 1, total = 5)))
            assertTrue("Raids, collapsed" in said(HomeRow.Category(idOf("raids"), "Raids", folded = true, shown = 0, total = 5)))
            val sam = VoicePerson(Cast.sam.person())
            for ((person, words) in listOf(sam to "", sam.copy(speaking = true) to "", sam.copy(live = true) to ", sharing a screen", sam.copy(microphoneOff = true) to ", muted", sam.copy(soundOff = true, microphoneOff = true) to ", deafened",
                sam.copy(isYou = true) to ", you", sam.copy(isYou = true, live = true, microphoneOff = true) to ", you, sharing a screen, muted"))
                said(HomeRow.Voice(idOf("lounge"), "Lounge", listOf(person, VoicePerson(Cast.mira.person())))).filter { "Sam" in it || "Mira" in it }.let { assertEquals(listOf("Lounge, voice channel, 2 in voice · Sam$words · Mira"), it) }
        }
    }

    @Test fun aRowHasItsActionsForTheFingerAndForAReader() {
        val sent = mutableListOf<HomeAction>()
        show({ HomeScreen(HOME) { sent += it } }) {
            val row = compose.onNodeWithContentDescription("general, channel · 3 new")
            row.performTouchInput { longClick() }
            row.performTouchInput { down(Offset(width * 0.8f, height / 2f)); repeat(10) { moveBy(Offset(-width * 0.05f, 0f)) }; up() }
            assertEquals(listOf(HomeAction.ChannelActions(idOf("general")), HomeAction.MarkRead(idOf("general"))), sent)
            sent.clear()
            val actions = row.fetchSemanticsNode().config[SemanticsActions.CustomActions]
            assertEquals(listOf("Channel actions", "Mark as read"), actions.map { it.label })
            compose.runOnUiThread { actions.forEach { it.action() } }
            assertEquals(listOf(HomeAction.ChannelActions(idOf("general")), HomeAction.MarkRead(idOf("general"))), sent)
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

    // While the address is checked everything waits for the answer, and the fields can only be read.
    @Test fun everyControlCanBePressedByAScreenReader() = pressEveryControl(waiting = setOf("A-1.1"))

    /** Every stop that the design lists for Home, and what it does. */
    @Test fun everyStopOfHomeIsAControl() {
        val wanted = listOf(
            HomeAction.Search, HomeAction.OpenVoice(idOf("lounge")), HomeAction.OpenChannel(idOf("general")), HomeAction.ToggleCategory(idOf("raids")), HomeAction.OpenChannel(idOf("loot")),
            HomeAction.OpenChannel(idOf("long")), HomeAction.OpenChannel(idOf("officers")), HomeAction.OpenVoice(idOf("harbour")), HomeAction.OpenVoice(idOf("afk")),
            HomeAction.Tab(HomeTab.Home), HomeAction.Tab(HomeTab.Messages), HomeAction.Tab(HomeTab.Activity), HomeAction.Tab(HomeTab.You), HomeAction.OpenServers,
        )
        // One of them is a text: who is there. The first opens a list over the others, so it comes last.
        val listed = (Catalogue.entries.single { it.id == "Main" }.spoken.map { it.replace(" · ", ", ") } - "4 online, 3 in voice").let { it.drop(1) + it.first() }
        val models = Models().of("Main")
        show({ CompositionLocalProvider(LocalModels provides models) { signIn.fixtures.single { it.id == "Main" }.screen() } }) {
            for (stop in listed) assertTrue(stop, controls().single { it.speech().joinToString().replace(" · ", ", ") == stop }.press())
            assertEquals(wanted, models.model<HomeState, HomeAction>("") { error("no model") }.sent)
        }
    }

    @Test fun nothingIsReadTwice() = assertNothingIsReadTwice()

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

    private companion object {
        const val HOST = Cast.Hosts.midgard
        val START = StartState(invite = Secret(""), address = "", instances = emptyList(), checking = false, problem = null)
        val SIGN_IN = SignInState(HOST, name = "", password = Secret(""), passkey = PasskeyWay.Offered, problem = null, busy = false)
        val ADD_DEVICE = AddDeviceState.EnterKey(HOST, "ada", key = Secret(""), helpers = KeyHelper.entries.toSet(), problem = null, adding = false)
        val WHOLE_KEY = ADD_DEVICE.copy(key = Secret(Cast.Secrets.recoveryKey))
        val BACKUP_CODE = Cast.backupCodes.first()
        val CODE = CodeState(HOST, "ada", CodeKind.Authenticator, Secret(Cast.Secrets.signInCode), problem = null, busy = false)
        val HOME = HomeState(
            ServerHead(Cast.midgard.at, "Midgard Crew", online = 4, inVoice = 1, mentionsElsewhere = 0), connection = null,
            HomeRows.Ready(listOf(
                HomeRow.Voice(idOf("lounge"), "Lounge", listOf(VoicePerson(Cast.mira.person(), speaking = true))),
                HomeRow.Channel(idOf("general"), "general", null, Mark.New(3)),
                HomeRow.Channel(idOf("officers"), "officers", null, Mark.None, isPrivate = true),
            )),
            callBar = null, TabMarks(Mark.None, Mark.None), notice = null,
        )
    }
}
