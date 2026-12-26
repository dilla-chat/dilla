package chat.dilla.gallery

import android.content.Intent
import android.view.View
import android.view.accessibility.AccessibilityNodeInfo
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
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
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextInputSelection
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.VerbatimTtsAnnotation
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.core.app.ActivityScenario
import chat.dilla.design.DillaTheme
import chat.dilla.design.LookSettings
import chat.dilla.home.HomeAction
import chat.dilla.home.HomeNotice
import chat.dilla.home.HomeRow
import chat.dilla.home.HomeRows
import chat.dilla.home.HomeScreen
import chat.dilla.home.HomeState
import chat.dilla.home.HomeTab
import chat.dilla.home.ServerHead
import chat.dilla.home.TabMarks
import chat.dilla.home.VoicePerson
import chat.dilla.model.ConnectionLine
import chat.dilla.model.Mark
import chat.dilla.signin.AddDeviceAction
import chat.dilla.signin.AddDeviceScreen
import chat.dilla.signin.AddDeviceState
import chat.dilla.signin.AddedAction
import chat.dilla.signin.AddedScreen
import chat.dilla.signin.AddedState
import chat.dilla.signin.Progress
import chat.dilla.signin.CodeAction
import chat.dilla.signin.CodeScreen
import chat.dilla.signin.CodeState
import chat.dilla.signin.KeyHelper
import chat.dilla.signin.KeyProblem
import chat.dilla.signin.PasskeyWay
import chat.dilla.signin.SecondFactor
import chat.dilla.signin.SignInAction
import chat.dilla.signin.SignInProblem
import chat.dilla.signin.SignInScreen
import chat.dilla.signin.SignInState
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
import org.robolectric.annotation.GraphicsMode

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
            assertTyped("turned", half, TextRange(7))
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
        show({ AddDeviceScreen(state) { if (it is AddDeviceAction.Edit) sent += it.key } }) {
            for (letter in listOf("0", "1", "2")) field().performTextInput(letter)
            assertEquals(listOf("0", "01", "012"), sent)
            for (late in sent) { state = state.copy(key = late); assertTyped("answer $late", "012", TextRange(3)) }
            state = state.copy(key = "FROM THE CLIPBOARD")
            assertTyped("pasted", "FROM THE CLIPBOARD", TextRange(18))
            state = state.copy(key = "")
            assertTyped("dropped", "", TextRange(0))
        }
    }

    /** What the phone keeps for a stopped app is written to its storage. */
    @Test fun noSecretIsKeptByThePhone() {
        val registry = SaveableStateRegistry(emptyMap()) { true }
        val (password, key) = Cast.Secrets.password to Cast.Secrets.recoveryKey
        show({
            CompositionLocalProvider(LocalSaveableStateRegistry provides registry) {
                Box { SignInScreen(SIGN_IN.copy(password = password)) {}; AddDeviceScreen(ADD_DEVICE.copy(key = key)) {}; CodeScreen(CodeState(HOST, "ada", Cast.Secrets.signInCode, wrong = false, busy = false)) {} }
            }
        }) {
            compose.waitForIdle()
            val kept = registry.performSave().toString()
            for (secret in listOf(password, key, Cast.Secrets.signInCode)) assertFalse(kept, secret in kept)
        }
    }

    @Test fun theKeyIsReadGroupByGroup() = open("B-1.2") {
        val groups = stops().filter { it.speech().singleOrNull()?.matches(Regex("[0-9A-Z]{4}")) == true }
        assertEquals(Cast.Secrets.recoveryKey.chunked(4), groups.map { it.speech().single() })
        assertEquals(13, groups.size)
        // Letter by letter: "0123" is no number.
        for (group in groups) assertTrue(group.config[SemanticsProperties.Text].single().getTtsAnnotations(0, 4).any { it.item is VerbatimTtsAnnotation })
    }

    @Test fun aWrongGroupIsMarkedInWordsToo() {
        var state by mutableStateOf(ADD_DEVICE.copy(key = Cast.Secrets.recoveryKey, problem = KeyProblem.WrongKey(listOf(4))))
        show({ AddDeviceScreen(state) {} }) {
            fun lookAt() = said().filter { "Look at group" in it }
            fun marked() = SemanticsProperties.Error in field().fetchSemanticsNode().config
            assertTrue("${said()}", lookAt().single().endsWith("Look at group 4."))
            assertTrue(marked())
            state = state.copy(problem = KeyProblem.WrongKey(listOf(4, 11)))
            assertTrue("${said()}", lookAt().single().endsWith("Look at groups 4, 11."))
            state = state.copy(problem = KeyProblem.WrongKey(emptyList()))
            assertTrue(marked())
            assertEquals(emptyList<String>(), lookAt())
            state = state.copy(problem = null)
            assertFalse(marked())
        }
    }

    @Test fun theCodeFieldTakesAPastedCode() {
        var state by mutableStateOf(CodeState(HOST, "ada", digits = "", wrong = false, busy = false))
        val sent = mutableListOf<CodeAction>()
        show({ CodeScreen(state) { sent += it; if (it is CodeAction.Edit) state = state.copy(digits = it.digits) } }) {
            field().performTextReplacement("123 456")
            assertEquals(listOf<CodeAction>(CodeAction.Edit("123456")), sent)
            assertTyped("pasted", "123456", TextRange(6))
            // A seventh digit and a letter are not taken, and nothing is said about it.
            field().performTextInput("7a")
            assertEquals(1, sent.size)
            assertTyped("full", "123456", TextRange(6))
        }
    }

    @Test fun everyProblemOfTheKeyHasItsWordsAndItsWayOut() {
        var state by mutableStateOf(ADD_DEVICE.copy(key = Cast.Secrets.recoveryKey))
        val sent = mutableListOf<AddDeviceAction>()
        show({ AddDeviceScreen(state) { sent += it } }) {
            fun add() = compose.onNode(hasText("Add device") and hasClickAction())
            fun isOff() = SemanticsProperties.Disabled in add().fetchSemanticsNode().config
            assertFalse(isOff())
            for ((problem, words) in mapOf(
                KeyProblem.TooShort to "A recovery key has 52 characters.",
                KeyProblem.BackupCodeTyped to "That looks like a backup code",
                KeyProblem.DamagedData to "Your key is not the problem.",
                KeyProblem.TooManyDevices to "already has as many devices as $HOST allows",
            )) {
                state = state.copy(problem = problem)
                assertTrue("$problem in ${said()}", said().any { words in it })
                assertEquals("$problem", problem == KeyProblem.TooManyDevices, isOff())
            }
            compose.onNodeWithText("Try again").performClick()
            state = state.copy(problem = KeyProblem.ConnectionDropped)
            assertFalse(isOff())
            compose.onNodeWithText("Try again").performClick()
            assertEquals(AddDeviceAction.Add, sent.removeAt(1))
            assertTyped("dropped", Cast.Secrets.recoveryKey, TextRange(52))
            state = state.copy(problem = KeyProblem.TooManyDevices)
            compose.onNodeWithText("Back to instances").performClick()
            assertEquals(listOf(AddDeviceAction.Add, AddDeviceAction.BackToInstances), sent)
            // The typed key is dropped, and one way leads on.
            state = state.copy(problem = KeyProblem.SignInRanOut)
            compose.onAllNodes(hasSetTextAction()).fetchSemanticsNodes().let { assertEquals(0, it.size) }
            compose.onNodeWithText("Sign in again").performClick()
            assertEquals(AddDeviceAction.SignInAgain, sent.last())
        }
    }

    @Test fun aDroppedConnectionLeavesTheDigits() {
        val sent = mutableListOf<CodeAction>()
        show({ CodeScreen(CodeState(HOST, "ada", Cast.Secrets.signInCode, wrong = false, busy = false, dropped = true)) { sent += it } }) {
            assertTyped("dropped", Cast.Secrets.signInCode, TextRange(6))
            assertFalse("the code is not wrong", SemanticsProperties.Error in field().fetchSemanticsNode().config)
            compose.onNodeWithText("Try again").performClick()
            assertEquals(listOf<CodeAction>(CodeAction.Verify), sent)
        }
    }

    @Test fun gapsInTheHistoryStayUntilTheyAreClosed() {
        var state by mutableStateOf(AddedState(HOST, "ada", Cast.Devices.phone, restored = Progress(10, 10), hasGaps = true))
        show({ AddedScreen(state) { if (it == AddedAction.CloseHistory) state = state.copy(restored = null, hasGaps = false) } }) {
            // Never both: a history with gaps is not restored.
            assertFalse("${said()}", said().any { "is restored" in it })
            compose.onNodeWithText("Close").performClick()
            assertFalse("${said()}", said().any { "history" in it })
        }
    }

    @Test fun everyWayToSignInSendsItsAction() {
        var state by mutableStateOf(SIGN_IN)
        val sent = mutableListOf<SignInAction>()
        show({ SignInScreen(state) { sent += it } }) {
            fun tap(text: String): SignInAction = sent.run { clear(); compose.onNodeWithText(text).performScrollTo().performClick(); single() }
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
            for (problem in listOf(SignInProblem.PasskeyClosed, SignInProblem.PasskeyUnknown)) {
                state = SIGN_IN.copy(problem = problem)
                assertEquals(SignInAction.UsePasskey, tap("Sign in with a passkey"))
                assertEquals(SignInAction.UsePassword, tap("Use username and password"))
            }
            state = SIGN_IN.copy(problem = SignInProblem.NoSecondFactor)
            assertEquals(SignInAction.AddSecondFactor(SecondFactor.AuthenticatorApp), tap("Continue"))
            compose.onNodeWithText("Passkey").performClick()
            sent.clear()
            assertEquals(SignInAction.AddSecondFactor(SecondFactor.Passkey), tap("Continue"))
            state = SIGN_IN.copy(problem = SignInProblem.NoRecoveryData)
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
            assertTrue("Lounge, voice channel, 1 in voice · Mira" in said())
            assertTrue("Mira, speaking" in said())
            for (line in listOf(ConnectionLine.Offline, ConnectionLine.Connecting(Cast.Technical.node), ConnectionLine.CatchingUp)) {
                state = HOME.copy(connection = line)
                assertTrue("Lounge, voice channel, 1 in voice" in said())
                assertFalse("$line: ${said()}", said().any { "Mira, speaking" in it })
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
            for ((person, words) in listOf(sam.copy(live = true) to "live", sam.copy(microphoneOff = true) to "Microphone off", sam.copy(soundOff = true, microphoneOff = true) to "Sound off.", sam.copy(isYou = true) to "You"))
                assertTrue(words, said(HomeRow.Voice("lounge", "Lounge", listOf(person))).any { it.equals("Sam, $words", ignoreCase = true) })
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
                // While the address is checked everything waits for the answer.
                assertEquals(fixture.id, fixture.id == "A-1.1", pressed.isEmpty())
                for (id in pressed) {
                    val control = controls().firstOrNull { it.id == id } ?: continue
                    val before = model.sent.size
                    val isThere = control.config.run { getOrNull(SemanticsProperties.Selected) == true || SemanticsActions.SetText in this }
                    assertTrue("${fixture.id}: ${control.speech()} takes no press", control.press())
                    compose.waitForIdle()
                    val now = controls().firstOrNull { it.id == id }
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
        val listed = Catalogue.entries.single { it.id == "Main" }.spoken.map { it.replace(" · ", ", ") }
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
        compose.onNodeWithContentDescription("Lounge, voice channel, 3 in voice · Mira, Sam, Björn").performClick()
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
                activity.setContent { DillaTheme(LookSettings(text, contrast = false, reducedMotion = false), PlaceholderPictures) { Box(Modifier.fillMaxSize()) { screen() } } }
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
        val SIGN_IN = SignInState(HOST, name = "", password = "", passkey = PasskeyWay.Offered, problem = null, busy = false)
        val ADD_DEVICE = AddDeviceState(HOST, "ada", key = "", helpers = KeyHelper.entries.toSet(), problem = null, adding = false)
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
