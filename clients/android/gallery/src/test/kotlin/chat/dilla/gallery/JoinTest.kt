package chat.dilla.gallery

import android.content.ClipData
import android.content.ClipboardManager
import android.text.InputType
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityManager
import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.LocalSaveableStateRegistry
import androidx.compose.runtime.saveable.SaveableStateRegistry
import androidx.compose.runtime.setValue
import androidx.compose.ui.autofill.ContentType
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.click
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.VerbatimTtsAnnotation
import chat.dilla.components.SheetOver
import chat.dilla.design.plain
import chat.dilla.home.HomeAction
import chat.dilla.home.HomeRows
import chat.dilla.home.HomeScreen
import chat.dilla.join.AccountAction
import chat.dilla.join.AccountAnswer
import chat.dilla.join.AccountFailure
import chat.dilla.join.AccountScreen
import chat.dilla.join.AccountState
import chat.dilla.join.AfterKey
import chat.dilla.join.AuthenticatorAction
import chat.dilla.join.AuthenticatorScreen
import chat.dilla.join.AuthenticatorState
import chat.dilla.join.BackupCodesScreen
import chat.dilla.join.BackupCodesState
import chat.dilla.join.InviteProblem
import chat.dilla.join.FactorAction
import chat.dilla.join.FactorScreen
import chat.dilla.join.FactorState
import chat.dilla.join.JoinAction
import chat.dilla.join.JoinScreen
import chat.dilla.join.JoinServerAction
import chat.dilla.join.JoinServerProblem
import chat.dilla.join.JoinServerSheet
import chat.dilla.join.JoinServerState
import chat.dilla.join.JoinState
import chat.dilla.join.NameProblem
import chat.dilla.join.RecoveryKeyAction
import chat.dilla.join.RecoveryKeyScreen
import chat.dilla.join.RecoveryKeyState
import chat.dilla.join.Terms
import chat.dilla.join.after
import chat.dilla.model.Host
import chat.dilla.model.Refusal
import chat.dilla.model.Progress
import chat.dilla.model.Secret
import chat.dilla.signin.InstanceRow
import chat.dilla.signin.PasskeyWay
import chat.dilla.signin.SignInAction
import chat.dilla.signin.SignInProblem
import chat.dilla.signin.SignInScreen
import chat.dilla.signin.SignInState
import chat.dilla.signin.StartAction
import chat.dilla.signin.StartScreen
import chat.dilla.signin.StartState
import chat.dilla.signin.Unfinished
import java.io.File
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf

class JoinTest : OnPhone(join) {
    // The form

    @Test fun bothFieldProblemsShowAtOnce() = open("A-5.3") {
        for (problem in listOf("That username is taken. Try another.", "Use at least 12 characters.")) compose.onNodeWithText(problem).assertExists()
        assertTrue(isOff("Create account"))
        // An edit takes away what is wrong with its own field.
        compose.onNode(hasSetTextAction() and hasText("Username")).performTextInput("m")
        compose.onNodeWithText("That username is taken. Try another.").assertDoesNotExist()
        compose.onNodeWithText("Use at least 12 characters.").assertExists()
    }

    @Test fun aDroppedConnectionKeepsEveryField() {
        val sent = mutableListOf<AccountAction>()
        show({ AccountScreen(ACCOUNT.copy(failure = AccountFailure.ConnectionDropped)) { sent += it } }) {
            compose.onNode(hasSetTextAction() and hasText(Cast.ada.handle)).assertExists()
            assertEquals(Cast.Secrets.password.length, fieldText("Password").length)
            button("Try again").performClick()
            assertEquals(listOf<AccountAction>(AccountAction.Create), sent)
        }
        open("A-6.2") {
            assertTyped("the digits", "481204", TextRange(6))
            compose.onNodeWithText("Nothing is lost. Your name, password and recovery key are kept for this sign-up.").assertExists()
        }
        show({ JoinScreen(JOIN.copy(problem = InviteProblem.Failed)) {} }) { assertEquals(Cast.Invites.raid, fieldText("Invite link")) }
    }

    @Test fun aTurnedPhoneKeepsTheForm() = gallery("id" to "Account") { scenario ->
        compose.onNode(hasSetTextAction() and hasText("Username")).performTextReplacement("adam")
        compose.onNode(hasSetTextAction() and hasText("Password")).performTextReplacement("half a pass")
        RuntimeEnvironment.setQualifiers("+land")
        scenario.recreate()
        assertEquals("adam" to "half a pass".length, fieldText("Username") to fieldText("Password").length)
    }

    /** Only the build of a store has them, and they make one step more on every page. */
    @Test fun theTermsAreShownOnlyWhenGiven() {
        fun steps(screen: @Composable () -> Unit): String { var line = ""; show(screen) { line = said().first { "step" in it } }; return line }
        assertEquals("New account · step 2 of 6", steps { AccountScreen(ACCOUNT) {} })
        assertEquals("New account · step 2 of 7", steps { AccountScreen(ACCOUNT.copy(terms = Terms(ticked = false, done = false))) {} })
        assertEquals("New account · step 3 of 7", steps { AccountScreen(ACCOUNT.copy(terms = Terms(ticked = true, done = true))) {} })
        assertEquals("New account · step 4 of 7", steps { RecoveryKeyScreen(KEY.copy(withTerms = true)) {} })
        assertEquals("New account · step 7 of 7", steps { BackupCodesScreen(CODES.copy(withTerms = true)) {} })
        show({ AccountScreen(ACCOUNT) {} }) { compose.onNodeWithText("Agree to the terms").assertDoesNotExist() }
        open("A-5.1") {
            compose.onNodeWithText("Create your account").assertDoesNotExist()
            button("I agree to both").performClick()
            assertTrue(isOff("Continue"))
            button("I agree to both").performClick()
            button("Continue").performClick()
            compose.onNodeWithText("Create your account").assertExists()
        }
    }

    /** What is wrong has words of its own, and none of it takes a field away. */
    @Test fun everyRefusalHasItsWords() {
        for ((state, words) in listOf(
            ACCOUNT.copy(nameProblem = NameProblem.AgainstTheRule) to "Use 3 to 32 characters: a–z, 0–9, dot, underscore or hyphen, with no dot at the start or end.",
            ACCOUNT.copy(failure = AccountFailure.TooManyTries(42)) to "Too many attempts from this network. Try again in 42 s.",
            ACCOUNT.copy(failure = AccountFailure.TooManyTries(null)) to "Too many attempts from this network. Wait a few minutes, then try again.",
            ACCOUNT.copy(failure = AccountFailure.DetailsRefused) to "${HOST.shown} did not accept these details. Check the username and the password.",
            ACCOUNT.copy(failure = AccountFailure.Refused("E_CLOSED")) to "The account could not be created (E_CLOSED). Try again.",
        )) show({ AccountScreen(state) {} }) {
            compose.onNodeWithText(words).assertExists()
            assertEquals(Cast.ada.handle, fieldText("Username"))
            assertEquals(words, state.nameProblem != null || state.failure == AccountFailure.TooManyTries(42), isOff("Create account"))
        }
        for ((problem, words) in listOf(
            JoinServerProblem.Expired to "This invite is expired, used up or unknown.", JoinServerProblem.NotAnInvite to "That is not an invite code.",
            JoinServerProblem.NotForAServer to "This invite is for the instance, not for a server. Ask for a server invite.", JoinServerProblem.NotAccepted to "This server does not let your account join.",
            JoinServerProblem.Failed("E_BUSY") to "Could not join (E_BUSY). Try again.",
        )) show({ SheetOver({ JoinServerSheet(JOIN_SERVER.copy(problem = problem)) {} }) {} }) {
            compose.onNodeWithText(words).assertExists()
            assertEquals(words, problem !is JoinServerProblem.Failed, isOff("Join"))
        }
        show({ SheetOver({ JoinServerSheet(JOIN_SERVER.copy(busy = true)) {} }) {} }) { compose.onNodeWithText("Joining…").assertExists() }
    }

    // Page by page

    /** The new page stands at its title, and a reader is told of it and goes there. */
    @Test fun aNewPageStartsAtItsTitle() {
        open("A-5.1", width = 360, height = 640, text = 2f) {
            button("Continue").performScrollTo().performClick()
            assertStartsAt("Create your account")
            // The focus alone brings the title into sight, but not what stands above it.
            assertTrue("the page is at its top", part(HOST.shown).inDp().height > 1)
        }
        gallery("walk" to "1") {
            assertStartsAt("Join with an invite")
            button("Connect").performScrollTo().performClick()
            assertStartsAt("Create your account")
        }
    }

    /** Whoever turns the phone is on the same page, and stays where they are. */
    @Test fun aTurnedPhoneIsNoNewPage() = gallery("id" to "Account") { scenario ->
        assertStartsAt("Create your account")
        scenario.recreate()
        compose.waitForIdle()
        assertNull(part("Create your account").config.getOrNull(SemanticsProperties.Focused)?.takeIf { it })
    }

    /** From the key on nothing leads back, by the page or by the phone. */
    @Test fun thePhonesOwnWayBackGoesWhereThePageGoes() = gallery("walk" to "1") { scenario ->
        fun leads(): Boolean { var some = false; compose.waitForIdle(); scenario.onActivity { some = it.onBackPressedDispatcher.hasEnabledCallbacks() }; return some }
        fun back() { compose.waitForIdle(); scenario.onActivity { it.onBackPressedDispatcher.onBackPressed() } }
        button("Connect").performScrollTo().performClick()
        back()
        compose.onNodeWithText("Join with an invite").assertExists()
        button("Connect").performScrollTo().performClick()
        compose.onNode(hasSetTextAction() and hasText("Username")).performTextInput(Cast.ada.handle)
        compose.onNode(hasSetTextAction() and hasText("Password")).performTextInput(Cast.Secrets.password)
        button("Create account").performScrollTo().performClick()
        assertFalse("from the key", leads())
        button("I saved my recovery key somewhere safe").performScrollTo().performClick()
        button("I saved it").performScrollTo().performClick()
        assertFalse("from the second factor", leads())
        button("Continue").performScrollTo().performClick()
        back()
        compose.onNodeWithText("Add a second factor").assertExists()
    }

    /** The account is asked for here, so everything that can come of that is said here. */
    @Test fun theAccountIsMadeAtTheKey() {
        val sent = mutableListOf<RecoveryKeyAction>()
        show({ RecoveryKeyScreen(KEY.copy(saved = true, busy = true)) { sent += it } }) {
            assertTrue(isOff("Creating account…"))
            assertTrue(isOff("I saved my recovery key somewhere safe"))
        }
        show({ RecoveryKeyScreen(KEY.copy(saved = true, failure = AccountFailure.ConnectionDropped)) { sent += it } }) {
            assertTrue(isOff("I saved it"))
            assertTrue(isOff("I saved my recovery key somewhere safe"))
            button("Try again").performClick()
            assertEquals(listOf<RecoveryKeyAction>(RecoveryKeyAction.Continue), sent)
        }
        show({ RecoveryKeyScreen(KEY.copy(saved = true, failure = AccountFailure.TooManyTries(42))) {} }) {
            compose.onNodeWithText("Too many attempts from this network. Try again in 42 s.").assertExists()
            assertTrue(isOff("I saved it"))
        }
    }

    /** An account may be there that only this key opens. So nothing says that there is none, and the key stays in sight. */
    @Test fun aLostAnswerIsNotTakenForNo() {
        val sent = mutableListOf<RecoveryKeyAction>()
        var state by mutableStateOf(ASKED.then(AccountAnswer.Lost))
        show({ RecoveryKeyScreen(state) { sent += it } }) {
            assertKeyIsKept()
            tryAgain().performClick()
            assertEquals(listOf<RecoveryKeyAction>(RecoveryKeyAction.Continue), sent)
            // It is asked for, and not made once more.
            state = state.copy(busy = true)
            compose.waitForIdle()
            assertKeyIsKept()
            compose.onNodeWithText("Creating account…").assertDoesNotExist()
            tryAgain().assertDoesNotExist()
        }
    }

    @Test fun aConnectionThatDropsAfterALostAnswerIsNoNo() = show({ RecoveryKeyScreen(ASKED.then(AccountAnswer.Lost, AccountAnswer.NotSent)) {} }) {
        assertKeyIsKept()
        compose.onNodeWithText("The connection dropped. Check it and try again.").assertExists()
        // The two banners have one button.
        tryAgain().assertExists()
    }

    @Test fun theClockThatRunsOutAfterALostAnswerIsNoNo() {
        var state by mutableStateOf(ASKED.then(AccountAnswer.Lost, AccountAnswer.TooManyTries(1)))
        val sent = mutableListOf<RecoveryKeyAction>()
        show({ RecoveryKeyScreen(state) { sent += it } }) {
            assertKeyIsKept()
            compose.onNodeWithText("Too many attempts from this network. Try again in 1 s.").assertExists()
            tryAgain().assertDoesNotExist()
            // The clock has run out.
            state = state.copy(failure = null)
            compose.waitForIdle()
            assertKeyIsKept()
            tryAgain().performClick()
            assertEquals(listOf<RecoveryKeyAction>(RecoveryKeyAction.Continue), sent)
            // An instance that does not say how long leaves it to the person.
            state = ASKED.then(AccountAnswer.Lost, AccountAnswer.TooManyTries(null))
            compose.waitForIdle()
            assertKeyIsKept()
            tryAgain().assertExists()
        }
    }

    /** The name may be taken by this very account, so the instance is asked about it at once. The person waits at the key, and presses nothing. */
    @Test fun aNameThatIsTakenIsNoNo() = show({ RecoveryKeyScreen(ASKED.then(AccountAnswer.Lost, AccountAnswer.Refused(TAKEN))) {} }) {
        assertKeyIsKept()
        tryAgain().assertDoesNotExist()
    }

    /**
     * The table is for both phones. An answer about the account ends the key only where the engine has proof, no refusal does, and a refusal while the instance is
     * asked about one does not ask once more: that would go on for ever, with nobody there to stop it.
     */
    @Test fun everyAnswerLeadsWhereTheTableSays() {
        val cases = JSONObject(File("../../phone-core/cases/after-key.json").readText()).getJSONArray("cases").let { all -> List(all.length()) { all.getJSONObject(it) } }
        val answers = cases.groupBy({ it.getString("case") }, { kindOf(it["answer"]) })
        assertEquals("every state is with every answer", emptyMap<String, Any>(), answers.filterValues { it.sorted() != listOf("lost", "made", "notMade", "notSent", "refused", "tooManyTries", "tooManyTries") })
        assertTrue(answers.size >= 6)
        val wrong = cases.mapNotNull { case ->
            val next = case.getJSONObject("next")
            val should = when (next.getString("to")) {
                "made" -> AfterKey.Made
                "keyIsVoid" -> AfterKey.KeyIsVoid
                "asks" -> AfterKey.Asks(keyState(next.getJSONObject("state")))
                "stays" -> AfterKey.Stays(keyState(next.getJSONObject("state")))
                else -> throw AssertionError("$next")
            }
            val leads = keyState(case.getJSONObject("before")).after(answerOf(case["answer"]))
            "$case\n  leads to $leads".takeIf { leads != should }
        }
        assertEquals(wrong.joinToString("\n"), 0, wrong.size)
    }

    /** Most checks end well within seconds, so the page raises no alarm meanwhile. */
    @Test fun theFirstRefusalIsCheckedWithoutAnAlarm() {
        var state by mutableStateOf(ASKED.then(AccountAnswer.Refused(TAKEN)))
        show({ RecoveryKeyScreen(state) {} }) {
            compose.onNodeWithText("Creating account…").assertExists()
            assertFalse("${said()}", said().any { "Dilla does not know" in it || "taken" in it })
            tryAgain().assertDoesNotExist()
            compose.onNodeWithText("Forget this device").assertDoesNotExist()
            // The check is lost: now both are said, first why and then what is to be done.
            state = state.then(AccountAnswer.Lost)
            compose.waitForIdle()
            assertKeyIsKept()
            val said = said().map(::plain)
            assertEquals("$said", 1, said.indexOf(UNKNOWN) - said.indexOf(NAME_TAKEN))
            tryAgain().assertExists()
        }
    }

    @Test fun aRefusalIsSaidInItsOwnWords() {
        for ((status, code, says) in listOf(
            Triple(409, "E_INVALID_REQUEST", NAME_TAKEN),
            Triple(400, "E_INVALID_REQUEST", "${Cast.Hosts.midgard} did not accept these details. Check the username and the password."),
            Triple(404, "E_INVITE_INVALID", "This invite is expired, used up or unknown. Ask for a new one."),
            Triple(403, "E_FORBIDDEN", "${Cast.Hosts.midgard} is not taking new accounts"),
            // Not the desktop's "could not be created": nobody knows that here.
            Triple(418, "E_TEAPOT", "That did not work (E_TEAPOT). Try again."),
        )) show({ RecoveryKeyScreen(ASKED.then(AccountAnswer.Refused(checkNotNull(Refusal.of(status, code))), AccountAnswer.Lost)) {} }) {
            assertKeyIsKept()
            assertTrue("$code: ${said()}", said().any { plain(it) == says })
        }
        // What went wrong last stands in its place.
        show({ RecoveryKeyScreen(ASKED.then(AccountAnswer.Refused(TAKEN), AccountAnswer.NotSent)) {} }) {
            assertKeyIsKept()
            compose.onNodeWithText("The connection dropped. Check it and try again.").assertExists()
            assertFalse(said().any { "taken" in it })
        }
    }

    /** Nobody has to end the app to get away from a key whose account nobody can tell of. */
    @Test fun thePageOfTheKeyHasAWayOut() {
        val sent = mutableListOf<RecoveryKeyAction>()
        var state by mutableStateOf(ASKED.then(AccountAnswer.Refused(TAKEN), AccountAnswer.Lost))
        show({ RecoveryKeyScreen(state) { sent += it } }) {
            button("Forget this device").performScrollTo().performClick()
            assertEquals(listOf<RecoveryKeyAction>(RecoveryKeyAction.ForgetDevice), sent)
            state = state.copy(forgetting = true)
            compose.waitForIdle()
            assertEquals(listOf("Forget this sign-up?", FORGET_SIGN_UP, "Keep", "Forget"), said())
            sent.clear()
            button("Keep").performClick()
            button("Forget").performClick()
            assertEquals(listOf(RecoveryKeyAction.KeepSignUp, RecoveryKeyAction.ForgetSignUp), sent)
        }
        // Before anything is in doubt there is nothing to forget.
        for (certain in listOf(KEY, ASKED, ASKED.then(AccountAnswer.NotSent))) show({ RecoveryKeyScreen(certain) {} }) { compose.onNodeWithText("Forget this device").assertDoesNotExist() }
    }

    /** The account is there, so the question may not say that nobody knows. */
    @Test fun aMadeAccountIsNotForgottenInPassing() {
        val sent = mutableListOf<FactorAction>()
        var state by mutableStateOf(FactorState(HOST, Cast.ada.handle, passkeyPossible = true))
        show({ FactorScreen(state) { sent += it } }) {
            button("Forget this device").performScrollTo().performClick()
            assertEquals(listOf<FactorAction>(FactorAction.ForgetDevice), sent)
            state = state.copy(forgetting = true)
            compose.waitForIdle()
            assertEquals(listOf("Forget this sign-up?", "Your account was made, but it is not finished, and only this phone can finish it. If you forget it here, nobody can sign in to that account, and its name may stay taken.", "Keep", "Forget"), said())
            sent.clear()
            button("Keep").performClick()
            button("Forget").performClick()
            assertEquals(listOf(FactorAction.KeepSignUp, FactorAction.ForgetSignUp), sent)
        }
    }

    /** Behind any other answer than the instance's own no an account may have been made, and its key would be called over. */
    @Test fun onlyTheInstanceItselfRefuses() {
        for ((status, code) in listOf(
            502 to null, 504 to null, 503 to "E_UNAVAILABLE", 500 to "E_INTERNAL", 599 to "E_INVALID_REQUEST", 403 to null, 404 to null, 409 to "", 403 to "<html>", 400 to "Bad Request", 400 to "E_", 403 to "E_FORBIDDEN\n",
            200 to null, 200 to "E_INVALID_REQUEST", 302 to "E_FORBIDDEN", 429 to null, 429 to "E_RATE_LIMITED", 0 to "E_FORBIDDEN",
        )) assertNull("$status $code", Refusal.of(status, code))
        for ((status, code) in listOf(409 to "E_INVALID_REQUEST", 400 to "E_INVALID_REQUEST", 404 to "E_INVITE_INVALID", 403 to "E_FORBIDDEN", 418 to "E_TEAPOT", 499 to "E_V2_ONLY")) assertEquals(code, Refusal.of(status, code)?.code)
    }

    private fun assertKeyIsKept() {
        assertSaysUnknown()
        assertEquals(Cast.Secrets.recoveryKey.chunked(4), stops().filter { it.isGroup }.map { it.speech().single() })
        assertTrue("the tick stays", isOff("I saved my recovery key somewhere safe"))
        assertTrue("the button", isOff("I saved it"))
    }
    private fun assertSaysUnknown() {
        assertEquals("${said()}", 1, said().count { plain(it) == UNKNOWN })
        assertFalse("${said()}", said().any { "Throw away" in it || "not made" in it || "No account" in it })
    }
    private fun tryAgain() = compose.onNode(hasText("Try again") and hasClickAction())

    @Test fun theNextStartAsksAgainOrForgets() {
        val asked = mutableListOf<StartAction>()
        var start by mutableStateOf(DOUBT)
        show({ StartScreen(start) { asked += it } }) {
            assertSaysUnknown()
            tryAgain().performClick()
            button("Forget this device").performClick()
            assertEquals(listOf(StartAction.AskAgain, StartAction.ForgetDevice), asked)
            start = start.copy(unfinished = Unfinished.Unknown(HOST, asking = true))
            compose.waitForIdle()
            assertSaysUnknown()
            tryAgain().assertDoesNotExist()
        }
        show({ StartScreen(DOUBT.copy(unfinished = Unfinished.NoAccount)) {} }) { compose.onNodeWithText("Forget this device").assertDoesNotExist() }
    }

    /** The recovery key opens nothing here, so it is not named. And the account may exist: nobody is told that none was made, there or after it. */
    @Test fun forgettingASignUpPromisesNothing() {
        fun assertNoKeyIsVoid() = assertFalse("${said()}", said().any { "Throw away" in it || "not made" in it || "No account" in it })
        open("Start:state=unknown") {
            button("Forget this device").performScrollTo().performClick()
            compose.waitForIdle()
            assertEquals(listOf("Forget this sign-up?", FORGET_SIGN_UP, "Keep", "Forget"), said())
            button("Keep").performClick()
            compose.waitForIdle()
            assertSaysUnknown()
            later()
            button("Forget this device").performScrollTo().performClick()
            button("Forget").performClick()
            compose.waitForIdle()
            compose.onNodeWithText("Forget this device").assertDoesNotExist()
            assertFalse("${said()}", said().any { plain(it) == UNKNOWN })
            assertNoKeyIsVoid()
        }
        val sent = mutableListOf<StartAction>()
        show({ StartScreen(DOUBT.copy(unfinished = Unfinished.Unknown(HOST, forgetting = true))) { sent += it } }) {
            button("Forget").performClick()
            button("Keep").performClick()
            assertEquals(listOf(StartAction.ForgetSignUp, StartAction.KeepSignUp), sent)
            assertNoKeyIsVoid()
        }
    }

    /** The answer comes while the question is open. A finger that was on its way to "Forget" finds the sheet leaving. */
    @Test fun anAnswerIsNotForgotten() {
        val sent = mutableListOf<StartAction>()
        var state by mutableStateOf(DOUBT.copy(unfinished = Unfinished.Unknown(HOST, asking = true, forgetting = true)))
        show({ StartScreen(state) { sent += it } }) {
            val at = button("Forget").fetchSemanticsNode().boundsInRoot.center
            compose.mainClock.autoAdvance = false
            compose.runOnUiThread { state = state.copy(unfinished = Unfinished.NoAccount) }
            repeat(3) { compose.waitForIdle(); compose.mainClock.advanceTimeByFrame() }
            compose.onRoot().performTouchInput { click(at) }
            compose.mainClock.advanceTimeByFrame()
            compose.mainClock.autoAdvance = true
            compose.waitForIdle()
            assertEquals(emptyList<StartAction>(), sent)
        }
    }

    /** Another name than that of the sign-up. The person hears of the first account, and can go on. */
    @Test fun anotherNameSignsInWhereAnAccountMayBe() {
        val sent = mutableListOf<SignInAction>()
        val signIn = SignInState(Cast.Hosts.midgard, Cast.mira.handle, Secret(Cast.Secrets.password), PasskeyWay.Offered, SignInProblem.AccountMayExist, busy = false, accountMayExist = true)
        show({ SignInScreen(signIn) { sent += it } }) {
            assertSaysUnknown()
            for (way in listOf("Continue", "Sign in with a passkey", "Sign in with your identity provider")) button(way).performScrollTo().performClick()
            assertEquals(listOf(SignInAction.SignIn, SignInAction.UsePasskey, SignInAction.UseIdentityProvider), sent)
            compose.onNodeWithText("Have an invite? Create an account").assertDoesNotExist()
        }
    }

    /** A second key would take the place of the first. */
    @Test fun noSecondAccountIsBegunWhereOneMayBe() {
        val sent = mutableListOf<StartAction>()
        fun assertRefused(state: StartState) = show({ StartScreen(state) { sent += it } }) {
            // Above for the first account, and at the field for this invite.
            assertEquals("${said()}", 2, said().count { plain(it) == UNKNOWN })
            assertTrue(isOff("Connect"))
            compose.onNode(hasSetTextAction() and hasText("Instance address")).performScrollTo().performClick().performImeAction()
            assertFalse("$sent", StartAction.Connect in sent)
        }
        val invited = DOUBT.copy(invite = Secret(Cast.Invites.raid), inviteHost = HOST, address = Cast.Hosts.midgard)
        assertRefused(invited)
        assertRefused(invited.copy(unfinished = Unfinished.Unknown(HOST, asking = true)))
        fun assertOpen(why: String, state: StartState) = show({ StartScreen(state) { sent += it } }) {
            sent.clear()
            button("Connect").performScrollTo().performClick()
            assertEquals(why, listOf<StartAction>(StartAction.Connect), sent)
        }
        assertOpen("an address leads to signing in", DOUBT.copy(address = Cast.Hosts.midgard))
        assertOpen("another instance", invited.copy(inviteHost = checkNotNull(Host.of("dilla.example"))))
        assertOpen("for certain there is no account", invited.copy(unfinished = Unfinished.NoAccount))
        show({ StartScreen(invited.copy(instances = listOf(InstanceRow("m", Cast.Hosts.midgard, Cast.ada.handle)))) { sent += it } }) {
            sent.clear()
            button("Paste").performScrollTo().performClick()
            compose.onNode(hasText(Cast.Hosts.midgard) and hasText("@${Cast.ada.handle}") and hasClickAction()).performScrollTo().performClick()
            assertEquals(listOf(StartAction.PasteInvite, StartAction.Open("m")), sent)
        }
    }

    /** The two other ways to an account there. */
    @Test fun neitherJoinNorSignInBeginsOne() {
        val sent = mutableListOf<JoinAction>()
        show({ JoinScreen(JOIN.copy(problem = InviteProblem.AccountMayExist)) { sent += it } }) {
            assertSaysUnknown()
            compose.onNode(hasText("Connect") and hasClickAction()).assertDoesNotExist()
            compose.onNode(hasSetTextAction()).performClick().performImeAction()
            button("Already have an account? Sign in").performClick()
            button("Use another instance").performClick()
            assertEquals(listOf(JoinAction.SignIn, JoinAction.UseAnotherInstance), sent)
        }
        val signIn = SignInState(Cast.Hosts.midgard, "", Secret(""), PasskeyWay.Offered, problem = null, busy = false)
        show({ SignInScreen(signIn) {} }) { compose.onNodeWithText("Have an invite? Create an account").assertExists() }
        show({ SignInScreen(signIn.copy(accountMayExist = true)) {} }) {
            compose.onNodeWithText("Have an invite? Create an account").assertDoesNotExist()
            button("Continue").assertExists()
        }
    }

    /** A finger that looks for the bar finds it, and nothing else has moved for that. */
    @Test fun theHistoryBarIsAsHighAsAFinger() = open("A-7.2") {
        val bar = stops().single { SemanticsProperties.ProgressBarRangeInfo in it.config }
        val words = stops().single { "Restoring your history" in it.speech().joinToString() }
        assertTrue("${bar.inDp()}", bar.inDp().height >= 48f)
        // What the board draws: 10 between the words and the bar, 4 for the bar, and the card's padding below.
        assertEquals("${bar.inDp()}, ${words.inDp()}", words.inDp().bottom + 10f + 2f, bar.inDp().center.y, 1f)
        fun found(at: Offset) = bar.met(Met.Reader, at * bar.density).last().isIn(setOf(bar.id, words.id))
        assertEquals("in the middle of the words", words.id, found(words.inDp().center))
        // The words above and the list below keep what is theirs, and all between them is the bar's.
        for (beside in listOf(-10f, 10f)) assertEquals("$beside from the bar", bar.id, found(bar.inDp().center + Offset(0f, beside)))
    }

    /** The entry has the name that the instance gave it, which holds no port. */
    @Test fun theEntryIsNamedAsTheInstanceNamedIt() = show({ AuthenticatorScreen(AUTHENTICATOR.copy(instance = checkNotNull(Host.of("chat.example:8443")), replacesEarlier = true)) {} }) {
        assertTrue("${said()}", said().any { "added ada@chat.example to" in plain(it) })
    }

    /** What a person kept from before and can no longer use is named. */
    @Test fun whatIsOverIsSaid() {
        for ((id, words) in listOf(
            "Account:state=void" to VOID, "Start:state=noaccount" to "Your account was not made. Throw away the recovery key you saved, and open your invite again to start over.",
            "Code:state=again" to "If you already added ada@${HOST.shown} to your authenticator app, delete that entry. It no longer works. Add this one.",
            "Done:state=again" to "The backup codes you saved before for this account no longer work. Save these.",
        )) open(id) { assertTrue("$id: ${said()}", said().any { plain(it) == words }) }
        for (id in listOf("Account", "Code", "Done")) open(id) { assertFalse("${said()}", said().any { "no longer" in it }) }
    }

    @Test fun whoIsSignedOutSignsInAndKeepsTheInvite() {
        val sent = mutableListOf<JoinServerAction>()
        show({ SheetOver({ JoinServerSheet(JOIN_SERVER.copy(problem = JoinServerProblem.SignedOut)) { sent += it } }) {} }) {
            compose.onNodeWithText("Sign in to ${HOST.shown} to use this invite.").assertExists()
            assertFalse("${said()}", said().any { "You join as" in it })
            assertEquals(Cast.Invites.vanaheim, fieldText("A server invite, as a code or a link."))
            compose.onNode(hasText("Join") and hasClickAction()).assertDoesNotExist()
            button("Cancel").assertExists()
            button("Sign in").performClick()
            assertEquals(listOf<JoinServerAction>(JoinServerAction.SignIn), sent)
        }
    }

    /** The one that comes first has the cursor, and is not talked over by the second. */
    @Test fun theFirstWrongFieldHasTheCursor() {
        var state by mutableStateOf(ACCOUNT)
        var answer = ACCOUNT.copy(nameProblem = NameProblem.Taken, passwordTooShort = true)
        show({ AccountScreen(state) { if (it == AccountAction.Create) state = answer } }, width = 360, height = 640, text = 2f) {
            fun hasCursor(label: String) = compose.onNode(hasSetTextAction() and hasText(label)).fetchSemanticsNode().config[SemanticsProperties.Focused]
            button("Create account").performScrollTo().performClick()
            compose.waitForIdle()
            assertTrue(hasCursor("Username"))
            fun live(text: String) = stops().single { it.speech() == listOf(text) }.config[SemanticsProperties.LiveRegion]
            assertEquals(listOf(LiveRegionMode.Assertive, LiveRegionMode.Polite), listOf(live("That username is taken. Try another."), live("Use at least 12 characters.")))
            state = ACCOUNT
            answer = ACCOUNT.copy(passwordTooShort = true)
            later()
            compose.waitForIdle()
            button("Create account").performScrollTo().performClick()
            compose.waitForIdle()
            assertTrue(hasCursor("Password"))
        }
    }

    @Test fun aWaitIsNotEndedByTyping() {
        val waiting = ACCOUNT.copy(failure = AccountFailure.TooManyTries(42))
        for (edit in listOf(AccountAction.EditName("a"), AccountAction.EditPassword(Secret("b")))) {
            assertEquals(waiting.failure, typed(waiting, edit).failure)
            assertNull(typed(ACCOUNT.copy(failure = AccountFailure.DetailsRefused), edit).failure)
        }
    }

    @Test fun eachTextToReadIsNamed() = open("A-5.1") {
        assertEquals(listOf("Read, Dilla’s terms", "Read, Rules of ${HOST.shown}"), controls().map { it.speech().joinToString() }.filter { it.startsWith("Read") }.map(::plain))
    }

    // Where the invite leads

    /** An invite is from somebody else. The host is there in ASCII, whole, before anything can be sent to it. */
    @Test fun theHostIsShownAsItIsBeforeAnythingIsSent() {
        for (name in listOf("\u0430pple.com", "app\u202Ele.com", "apple.com\u200B", "apple.com/evil", "good.example@evil.example", "a b.example", "", "-a.example", "ＡＰＰＬＥ.com", "a.example:", "a..example", "a.example.", "a-.example", "a.example:0", "a.example:65536", "a.example:99999999999")) assertNull(name, Host.of(name))
        for (name in listOf("xn--pple-43d.com", "chat.example:8443", "192.168.1.4:8443", "[fe80::1]:443", "localhost", "a.example:65535")) assertEquals(name, checkNotNull(Host.of(name)).shown)
        val long = "xn--pple-43d.a-very-long-name-that-goes-on-and-on-and-on.chat.example"
        val sent = mutableListOf<JoinAction>()
        show({ JoinScreen(JOIN.copy(host = Host.of(long))) { sent += it } }, width = 360, height = 640, text = 2f) {
            val question = part("Connect to $long?")
            assertFalse("the host is cut", question.layout().run { hasVisualOverflow || isLineEllipsized(lineCount - 1) })
            assertEquals(emptyList<JoinAction>(), sent)
        }
        // While it leads nowhere there is nothing to connect to.
        show({ JoinScreen(JOIN.copy(host = null)) { sent += it } }) {
            assertTrue(isOff("Connect"))
            field().performClick()
            field().performImeAction()
            assertEquals(emptyList<JoinAction>(), sent.filter { it !is JoinAction.Edit })
        }
    }

    @Test fun anInviteTurnsNothingRound() {
        val sent = mutableListOf<JoinAction>()
        show({ JoinScreen(JOIN.copy(invite = Secret("https://chat.\u202Eexample\u0007/i/a"))) { sent += it } }) {
            assertEquals("https://chat.example/i/a", fieldText("Invite link"))
            field().performTextReplacement("https://\u2066b.example\u2069/i/b")
            assertEquals(listOf<JoinAction>(JoinAction.Edit(Secret("https://b.example/i/b"))), sent)
        }
        // A password is what was typed.
        val typed = mutableListOf<AccountAction>()
        show({ AccountScreen(ACCOUNT.copy(password = Secret(""))) { typed += it } }) {
            compose.onNode(hasSetTextAction() and hasText("Password")).performTextInput("a\u200Fb")
            assertEquals(listOf<AccountAction>(AccountAction.EditPassword(Secret("a\u200Fb"))), typed)
        }
    }

    // Key and codes

    @Test fun theKeyScreenOffersNoCopy() {
        val clipboard = checkNotNull(RuntimeEnvironment.getApplication().getSystemService(ClipboardManager::class.java))
        clipboard.setPrimaryClip(ClipData.newPlainText("", "from before"))
        open("RecoveryKey") {
            assertFalse("${said()}", said().any { "copy" in it.lowercase() })
            assertTrue(stops().none { SemanticsActions.CopyText in it.config || it.config.getOrNull(SemanticsActions.CustomActions).orEmpty().isNotEmpty() })
            // No long press marks it either.
            for (group in stops().filter { it.isGroup }) compose.onAllNodesWithText(group.speech().single())[0].performTouchInput { longClick() }
            assertEquals("from before", clipboard.primaryClip?.getItemAt(0)?.text)
            assertEquals(1, compose.onAllNodes(isRoot()).fetchSemanticsNodes().size)
        }
    }

    @Test fun theNextStepWaitsForTheTick() {
        for ((id, tick, next) in listOf(Triple("RecoveryKey", "I saved my recovery key somewhere safe", "I saved it"), Triple("Done", "I saved my backup codes somewhere safe", "Open Dilla"))) open(id) {
            assertTrue(id, isOff(next))
            button(tick).performClick()
            assertFalse(id, isOff(next))
            button(tick).performClick()
            assertTrue(id, isOff(next))
        }
    }

    @Suppress("DEPRECATION") // As in the view: it is asked for, and stands nowhere.
    @Test fun theKeyIsReadAloudGroupByGroup() = open("RecoveryKey") {
        val groups = stops().filter { it.isGroup }
        assertEquals(Cast.Secrets.recoveryKey.chunked(4), groups.map { it.speech().single() })
        // "0123" is no number.
        for (group in groups) assertTrue(group.config[SemanticsProperties.Text].single().getTtsAnnotations(0, 4).any { it.item is VerbatimTtsAnnotation })
        assertTrue(stops().single { it.speech() == listOf("Read the recovery key aloud") }.press())
        compose.waitForIdle()
        val told = shadowOf(content.context.getSystemService(AccessibilityManager::class.java)).sentAccessibilityEvents.filter { it.eventType == AccessibilityEvent.TYPE_ANNOUNCEMENT }.map { it.text.joinToString("") }
        assertEquals(listOf(Cast.Secrets.recoveryKey.chunked(4).joinToString(". ") { it.toList().joinToString(" ") }), told)
    }

    /** Whoever steers by voice or by a switch hears nothing of it, so there it is no button. */
    @Test fun theKeyIsReadAloudOnlyWhereSomebodyListens() {
        val reader = shadowOf(RuntimeEnvironment.getApplication().getSystemService(AccessibilityManager::class.java))
        reader.setTouchExplorationEnabled(false)
        open("RecoveryKey") {
            compose.onNodeWithContentDescription("Read the recovery key aloud").assertDoesNotExist()
            compose.runOnUiThread { reader.setTouchExplorationEnabled(true) }
            compose.waitForIdle()
            compose.onNodeWithContentDescription("Read the recovery key aloud").assertExists()
        }
    }

    @Test fun fourGroupsStayInARowAtTheLargestText() = open("RecoveryKey", width = 360, height = 640, text = 2f) {
        val rows = parts().filter { it.isGroup }.distinctBy { it.id }.groupBy { it.boundsInRoot.top }.values.map { it.size }
        assertEquals(listOf(4, 4, 4, 1), rows)
        for (group in parts().filter { it.isGroup }) assertEquals(group.speech().toString(), 1, group.layout().lineCount)
    }

    @Test fun aPageWithASecretIsCoveredAndNoOther() {
        for (id in listOf("RecoveryKey", "Code", "Done", "A-6.2", "RecoveryKey:state=dropped", "RecoveryKey:state=unknown", "RecoveryKey:state=forget")) assertTrue(id, isCovered("id" to id))
        for (id in listOf("Join", "Account", "SecondFactor", "A-5.1", "A-7.1")) assertFalse(id, isCovered("id" to id))
    }

    /** What the phone keeps for a stopped app is written to its storage. */
    @Test fun noSecretIsKeptByThePhone() {
        val registry = SaveableStateRegistry(emptyMap()) { true }
        show({
            CompositionLocalProvider(LocalSaveableStateRegistry provides registry) {
                Box { JoinScreen(JOIN) {}; AccountScreen(ACCOUNT) {}; RecoveryKeyScreen(KEY) {}; AuthenticatorScreen(AUTHENTICATOR) {}; BackupCodesScreen(CODES) {}; SheetOver({ JoinServerSheet(JOIN_SERVER) {} }) {} }
            }
        }) {
            compose.waitForIdle()
            val saved = registry.performSave()
            val length = Cast.Secrets.password.length
            assertFalse("the password's length", saved.values.flatten().any { it == listOf(length, length) })
            for (secret in SECRETS) assertFalse("$saved", secret in "$saved")
        }
    }

    /** A line of the log and the report of a crash print states and actions as they are. */
    @Test fun noSecretIsPrinted() {
        for (shown in listOf(
            JOIN, JoinAction.Edit(JOIN.invite), ACCOUNT, AccountAction.EditPassword(ACCOUNT.password), KEY, AUTHENTICATOR, AuthenticatorAction.Edit(AUTHENTICATOR.digits), CODES, JOIN_SERVER, JoinServerAction.Edit(JOIN_SERVER.invite),
        )) {
            assertTrue("$shown", "•••" in "$shown")
            for (text in SECRETS + Cast.ada.handle + Cast.Hosts.midgard) assertFalse("$shown", text in "$shown")
        }
    }

    @Test fun theKeyboardLearnsNoSecretAndAPasswordManagerCanFill() {
        val secret = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
        assertEquals("an invite", secret, kindOf { JoinScreen(JOIN) {} })
        assertEquals("the password", secret, kindOf { AccountScreen(ACCOUNT) {} })
        assertEquals("an invite in the sheet", secret, kindOf { SheetOver({ JoinServerSheet(JOIN_SERVER) {} }) {} })
        open("Account") {
            fun content(label: String) = compose.onNode(hasSetTextAction() and hasText(label)).fetchSemanticsNode().config[SemanticsProperties.ContentType]
            assertEquals(listOf(ContentType.NewUsername, ContentType.NewPassword), listOf(content("Username"), content("Password")))
        }
    }

    // Home

    @Test fun whoIsInNoServerJoinsOne() {
        val sent = mutableListOf<HomeAction>()
        show({ HomeScreen(main.copy(server = null, rows = HomeRows.NoServer(HOST, Cast.ada.handle))) { sent += it } }) {
            button("Join a server").performClick()
            assertEquals(listOf<HomeAction>(HomeAction.JoinServer), sent)
            compose.onNodeWithContentDescription("Search").assertDoesNotExist()
        }
    }

    /** The app can be used meanwhile, and what is missing stays said until the person closes it. */
    @Test fun theHistoryComesOverAListThatWorks() {
        val sent = mutableListOf<HomeAction>()
        var state by mutableStateOf(main.copy(restored = Progress(3, 10)))
        show({ HomeScreen(state) { sent += it } }) {
            assertTrue("${said()}", said().any { "Restoring your history" in it && "3 of 10" in it })
            assertTrue(controls().any { control -> control.speech().any { it.startsWith("general") } })
            state = state.copy(restored = null, hasGaps = true)
            compose.onNodeWithContentDescription("Close").performClick()
            assertEquals(listOf<HomeAction>(HomeAction.CloseHistory), sent)
        }
    }

    // Everything

    @Test fun theMainButtonIsReachableAtTheWorst() {
        for ((id, button) in listOf(
            "Join" to "Connect", "Account" to "Create account", "RecoveryKey" to "I saved it", "SecondFactor" to "Continue", "Code" to "Verify", "Done" to "Open Dilla",
            "A-5.1" to "Continue", "A-5.2" to "Connect", "A-5.3" to "Create account", "A-6.2" to "Verify", "A-7.1" to "Join a server", "C-6.1" to "Join", "C-6.2" to "Join",
            "RecoveryKey:state=dropped" to "Try again", "RecoveryKey:state=unknown" to "Try again", "RecoveryKey:state=refused" to "Forget this device", "RecoveryKey:state=forget" to "Forget", "SecondFactor:state=forget" to "Forget", "Start:state=unknown" to "Connect", "Code:state=again" to "Verify", "Done:state=again" to "Open Dilla", "States-C-6:state=signedout" to "Sign in", "Account:state=void" to "Create account",
        )) assertReachable(id, button)
    }

    /** The key is read out, which sends nothing. */
    @Test fun everyControlCanBePressedByAScreenReader() = pressEveryControl(sendsNothing = setOf("Read the recovery key aloud"))

    @Test fun nothingIsReadTwice() = assertNothingIsReadTwice()

    @Test fun everyIdOfTheFamilyOpens() = assertEquals(
        Catalogue.entries.filter { it.family == Family.Join }.map { it.id }.toSet(), join.fixtures.map { it.id }.toSet(),
    )

    @Test fun pathOneCanBeWalkedByTouch() = gallery("walk" to "1") {
        fun tap(text: String) = button(text).performScrollTo().performClick()
        fun isAt(title: String) = compose.onNodeWithText(title).assertExists()
        isAt("Join with an invite")
        compose.onNodeWithText("Connect to ${HOST.shown}?").assertExists()
        tap("Connect")
        isAt("Create your account")
        compose.onNode(hasSetTextAction() and hasText("Username")).performTextInput(Cast.ada.handle)
        compose.onNodeWithContentDescription("Back").performClick()
        isAt("Join with an invite")
        tap("Connect")
        // What was typed is still there.
        compose.onNode(hasSetTextAction() and hasText(Cast.ada.handle)).assertExists()
        val password = compose.onNode(hasSetTextAction() and hasText("Password"))
        password.performTextInput("short")
        tap("Create account")
        compose.onNodeWithText("Use at least 12 characters.").assertExists()
        password.performTextInput(Cast.Secrets.password)
        tap("Create account")
        isAt("Save your recovery key")
        assertTrue(isOff("I saved it"))
        tap("I saved my recovery key somewhere safe")
        tap("I saved it")
        isAt("Add a second factor")
        tap("Continue")
        isAt("Enter your code")
        compose.onNodeWithContentDescription("Back").performClick()
        isAt("Add a second factor")
        tap("Continue")
        field().performTextInput("481204")
        tap("Verify")
        isAt("You’re in")
        assertTrue(isOff("Open Dilla"))
        tap("I saved my backup codes somewhere safe")
        tap("Open Dilla")
        compose.onNodeWithContentDescription("Lounge, voice channel, 3 in voice · Mira · Sam, sharing a screen · Björn, muted").assertExists()
    }

    private fun assertStartsAt(title: String) {
        compose.waitForIdle()
        val heading = part(title)
        val place = heading.inDp()
        assertTrue("$title at $place", place.top >= Bars.STATUS && place.height > 1 && place.bottom <= RuntimeEnvironment.getApplication().resources.configuration.screenHeightDp)
        assertEquals("the reader is at $title", true, heading.config.getOrNull(SemanticsProperties.Focused))
        assertTrue("$title is announced", parts().any { it.config.getOrNull(SemanticsProperties.PaneTitle) == title })
    }

    private fun fieldText(label: String) = compose.onNode(hasSetTextAction() and hasText(label)).fetchSemanticsNode().config[SemanticsProperties.EditableText].text
    private val SemanticsNode.isGroup get() = speech().singleOrNull()?.matches(Regex("[0-9A-Z]{4}")) == true

    private companion object {
        const val NAME_TAKEN = "The name @ada is taken on ${Cast.Hosts.midgard}."
        const val FORGET_SIGN_UP = "Dilla does not know whether your account was made. If it was, only this phone can finish it. If you forget it here, nobody can sign in to that account, and its name may stay taken."
        const val VOID = "No account was made. Throw away the recovery key you saved. You will get a new one."
        val HOST = checkNotNull(Host.of(Cast.Hosts.midgard))
        val JOIN = JoinState(Secret(Cast.Invites.raid), HOST, known = false, problem = null, busy = false)
        val ACCOUNT = AccountState(HOST, Cast.ada.handle, Secret(Cast.Secrets.password), nameProblem = null, passwordTooShort = false, terms = null, failure = null, busy = false)
        val KEY = RecoveryKeyState(HOST, Cast.ada.handle, Cast.Secrets.recoveryKey.chunked(4).map { Secret(it) }, saved = false)
        /** Once the box is ticked, and the account was asked for. */
        val ASKED = KEY.copy(saved = true, busy = true)
        /** What the person sees after these answers, one for each try. None of them leads away from the key. */
        fun RecoveryKeyState.then(vararg answers: AccountAnswer) = answers.fold(this) { state, answer ->
            when (val after = state.copy(busy = true, failure = null).after(answer)) {
                is AfterKey.Stays -> after.state
                is AfterKey.Asks -> after.state
                AfterKey.Made, AfterKey.KeyIsVoid -> throw AssertionError("$answer leads away from the key")
            }
        }
        /** A line of the table. What it does not name is false or null. */
        fun keyState(from: JSONObject): RecoveryKeyState {
            val known = setOf("busy", "failure", "mayExist", "refusal", "asking", "forgetting")
            assertEquals("$from", emptySet<String>(), from.keys().asSequence().toSet() - known)
            return KEY.copy(
                saved = true, busy = from.optBoolean("busy"), mayExist = from.optBoolean("mayExist"), asking = from.optBoolean("asking"), forgetting = from.optBoolean("forgetting"),
                failure = when (val failure = from.opt("failure")) { null -> null; "connectionDropped" -> AccountFailure.ConnectionDropped; else -> AccountFailure.TooManyTries(secondsOf(failure)) },
                refusal = from.optJSONObject("refusal")?.let(::refusalOf),
            )
        }
        fun kindOf(answer: Any) = if (answer is JSONObject) answer.keys().asSequence().single() else answer as String
        fun answerOf(answer: Any): AccountAnswer = when (kindOf(answer)) {
            "made" -> AccountAnswer.Made
            "notMade" -> AccountAnswer.NotMade
            "lost" -> AccountAnswer.Lost
            "notSent" -> AccountAnswer.NotSent
            "tooManyTries" -> AccountAnswer.TooManyTries(secondsOf(answer))
            "refused" -> AccountAnswer.Refused(refusalOf((answer as JSONObject).getJSONObject("refused")))
            else -> throw AssertionError("$answer")
        }
        private fun secondsOf(from: Any) = (from as JSONObject).run { if (isNull("tooManyTries")) null else getInt("tooManyTries") }
        private fun refusalOf(from: JSONObject) = checkNotNull(Refusal.of(from.getInt("status"), from.getString("code")))
        val TAKEN = checkNotNull(Refusal.of(409, "E_INVALID_REQUEST"))
        const val UNKNOWN = "Dilla does not know yet whether your account was made. Keep your recovery key, and ask ${Cast.Hosts.midgard} again."
        val DOUBT = start.copy(unfinished = Unfinished.Unknown(HOST))
        val AUTHENTICATOR = AuthenticatorState(HOST, Cast.ada.handle, Secret(Cast.Secrets.setupKey), Secret("481204"), problem = null, busy = false)
        val CODES = BackupCodesState(HOST, Cast.ada.handle, Cast.backupCodes.map { Secret(it) }, saved = false)
        val JOIN_SERVER = JoinServerState(Secret(Cast.Invites.vanaheim), HOST, Cast.ada.handle, problem = null, busy = false)
        val SECRETS = listOf(Cast.Invites.raid, Cast.Invites.vanaheim, Cast.Secrets.password, Cast.Secrets.setupKey, "481204", "WXYZ") + Cast.backupCodes
    }
}
