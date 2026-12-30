package chat.dilla.app

import chat.dilla.model.Secret
import chat.dilla.signin.AddDeviceAction
import chat.dilla.signin.AddDeviceState
import chat.dilla.signin.CodeAction
import chat.dilla.signin.CodeKind
import chat.dilla.signin.CodeProblem
import chat.dilla.signin.KeyProblem
import chat.dilla.signin.SignInAction
import chat.dilla.signin.SignInProblem
import chat.dilla.signin.StartAction
import chat.dilla.signin.StartProblem
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The models run in the test's background scope, which runCurrent runs and advanceUntilIdle would not. */
@OptIn(ExperimentalCoroutinesApi::class)
class SignInModelsTest {
    private val engine = FakeEngine()
    private val flow = engine.flow
    private val memory = Memory()
    private val session = Session(engine, engine, { emptyList() }, memory, waitMs = 2)
    private val nav = Navigator(Page.Start)
    private fun TestScope.io() = StandardTestDispatcher(testScheduler)
    private val address = "chat.example.org"

    @Test fun startListsTheInstancesAndSignsInAtOne() = runTest {
        val start = StartModel(engine, session, nav, backgroundScope, io())
        runCurrent()
        assertEquals(listOf("chat.example.org"), start.state.value.instances.map { it.host })
        assertNull("nobody is known to be signed in there", start.state.value.instances.single().handle)
        start.send(StartAction.Open(engine.instance))
        runCurrent()
        assertEquals(listOf("signIn https://chat.example.org"), engine.calls)
        assertEquals(Page.SignIn(flow, address), nav.top)
        assertEquals(listOf("chat.example.org", "127.0.0.1:18443", "chat.example.org"), listOf("https://chat.example.org/", "http://127.0.0.1:18443", "chat.example.org").map(::shownHost))
    }

    @Test fun startConnectsToTheAddressOrSaysItCouldNot() = runTest {
        val start = StartModel(engine, session, nav, backgroundScope, io())
        start.send(StartAction.EditAddress(" chat.example.org "))
        start.send(StartAction.Connect)
        assertTrue(start.state.value.checking)
        runCurrent()
        assertFalse(start.state.value.checking)
        assertEquals("a host alone is asked for over HTTPS", "signIn https://chat.example.org", engine.calls.single())
        assertTrue(nav.top is Page.SignIn)
        nav.back()
        engine.signInFails = "E_ADDRESS"
        start.send(StartAction.Connect)
        runCurrent()
        assertEquals(StartProblem.CouldNotConnect, start.state.value.problem)
        assertEquals(Page.Start, nav.top)
        engine.signInFails = null
        start.send(StartAction.EditAddress("http://127.0.0.1:18443"))
        start.send(StartAction.Connect)
        runCurrent()
        assertEquals("a whole address goes as it is", "signIn http://127.0.0.1:18443", engine.calls.last())
    }

    @Test fun signInGoesOnByWhatIsOwedAndKeepsNoPassword() = runTest {
        val model = SignInModel(flow, address, nav, backgroundScope, io())
        model.send(SignInAction.EditName(" ada "))
        model.send(SignInAction.EditPassword(Secret("hunter22")))
        model.send(SignInAction.SignIn)
        runCurrent()
        assertEquals(listOf("login ada hunter22"), flow.got)
        assertEquals("", model.state.value.password.text)
        assertEquals(Page.Code(flow, address, "ada"), nav.top)
        nav.back()
        flow.loginAnswer = { Owed.Nothing }
        model.send(SignInAction.EditPassword(Secret("hunter22")))
        model.send(SignInAction.SignIn)
        runCurrent()
        assertEquals(Page.AddDevice(flow, address, "ada", backupCode = null), nav.top)
    }

    @Test fun signInSaysAWrongPasswordTooManyTriesAndALostAnswer() = runTest {
        val model = SignInModel(flow, address, nav, backgroundScope, io())
        model.send(SignInAction.EditName("ada"))
        model.send(SignInAction.EditPassword(Secret("x")))
        for ((code, problem) in listOf(
            EngineException("E_UNAUTHENTICATED") to SignInProblem.WrongPassword,
            EngineException("E_RATE_LIMITED", seconds = 42) to SignInProblem.TooManyTries(42),
            EngineException("E_NETWORK") to SignInProblem.ConnectionDropped,
            EngineException("E_TIMEOUT") to SignInProblem.ConnectionDropped,
            // Without the phone's roots no connection is made: that is a connection problem too.
            EngineException("E_TLS_NO_ROOTS") to SignInProblem.ConnectionDropped,
        )) {
            flow.loginAnswer = { throw code }
            model.send(SignInAction.SignIn)
            runCurrent()
            assertEquals(code.code, problem, model.state.value.problem)
            assertEquals("the password stays for the next try", "x", model.state.value.password.text)
        }
        assertEquals(Page.Start, nav.top)
    }

    @Test fun leavingTheSignInEndsItsFlow() = runTest {
        nav.go(Page.SignIn(flow, address))
        SignInModel(flow, address, nav, backgroundScope, io()).send(SignInAction.Back)
        runCurrent()
        assertEquals(listOf("end"), flow.got)
        assertEquals(Page.Start, nav.top)
    }

    @Test fun aWrongAppCodeGoesALostOneStays() = runTest {
        val model = CodeModel(flow, address, "ada", wrongBackupCode = false, nav, backgroundScope, io())
        assertEquals(CodeKind.Authenticator, model.state.value.kind)
        flow.codeAnswer = { throw EngineException("E_UNAUTHENTICATED") }
        model.send(CodeAction.Edit(Secret("123456")))
        model.send(CodeAction.Verify)
        runCurrent()
        assertEquals(CodeProblem.Wrong, model.state.value.problem)
        assertEquals("", model.state.value.code.text)
        flow.codeAnswer = { throw EngineException("E_NETWORK") }
        model.send(CodeAction.Edit(Secret("654321")))
        model.send(CodeAction.Verify)
        runCurrent()
        assertEquals(CodeProblem.ConnectionDropped, model.state.value.problem)
        assertEquals("654321", model.state.value.code.text)
        flow.codeAnswer = {}
        model.send(CodeAction.Verify)
        runCurrent()
        assertEquals(Page.AddDevice(flow, address, "ada", backupCode = null), nav.top)
        assertEquals("", model.state.value.code.text)
        assertEquals(listOf("code 123456", "code 654321", "code 654321"), flow.got)
    }

    @Test fun anExpiredAssertionBeginsTheSignInAgain() = runTest {
        nav.go(Page.SignIn(flow, address))
        nav.go(Page.Code(flow, address, "ada"))
        flow.codeAnswer = { throw EngineException("E_NO_ASSERTION") }
        val model = CodeModel(flow, address, "ada", wrongBackupCode = false, nav, backgroundScope, io())
        model.send(CodeAction.Edit(Secret("123456")))
        model.send(CodeAction.Verify)
        runCurrent()
        assertTrue(nav.top is Page.SignIn)
    }

    @Test fun aBackupCodeGoesWithTheRecoveryKey() = runTest {
        nav.go(Page.Code(flow, address, "ada"))
        val code = CodeModel(flow, address, "ada", wrongBackupCode = false, nav, backgroundScope, io())
        code.send(CodeAction.UseBackupCode)
        code.send(CodeAction.Edit(Secret("ABCD-EFGH")))
        code.send(CodeAction.Verify)
        runCurrent()
        assertTrue("nothing is asked yet", flow.got.isEmpty())
        val page = nav.top as Page.AddDevice
        assertEquals("ABCD-EFGH", page.backupCode?.text)
        assertEquals("the code page keeps it no more", "", code.state.value.code.text)
        // A refused backup code leads back to its page, which says so.
        flow.addAnswer = { throw EngineException("E_UNAUTHENTICATED") }
        val key = AddDeviceModel(flow, address, "ada", page.backupCode, session, nav, backgroundScope, io(), engine::signIn)
        key.send(AddDeviceAction.Edit(Secret("KEY KEY")))
        key.send(AddDeviceAction.Add)
        runCurrent()
        assertEquals(listOf("add ABCD-EFGH KEY KEY"), flow.got)
        assertEquals(Page.Code(flow, address, "ada", wrongBackupCode = true), nav.top)
        val again = CodeModel(flow, address, "ada", wrongBackupCode = true, nav, backgroundScope, io())
        assertEquals(CodeKind.Backup, again.state.value.kind)
        assertEquals(CodeProblem.Wrong, again.state.value.problem)
    }

    @Test fun theRecoveryKeyAddsThePhoneAndTheClientStarts() = runTest {
        // The sign-in holds the instance until it ends: the client starts only after that (else E_RUNNING).
        flow.open = true
        val model = AddDeviceModel(flow, address, "ada", null, session, nav, backgroundScope, io(), engine::signIn)
        session.start()
        model.send(AddDeviceAction.Edit(Secret("ABCD EFGH")))
        model.send(AddDeviceAction.Add)
        runCurrent()
        assertEquals(listOf(Page.Home), nav.stack.value)
        assertEquals(engine.instance, memory.instance)
        waitFor { runCatching { session.client() }.isSuccess }
        assertEquals(listOf("add ABCD EFGH", "end"), flow.got)
    }

    @Test fun theKeysRefusalsAreSaid() = runTest {
        val model = AddDeviceModel(flow, address, "ada", null, session, nav, backgroundScope, io(), engine::signIn)
        model.send(AddDeviceAction.Edit(Secret("ABCD")))
        for ((code, problem) in listOf(
            EngineException("E_KEY_LENGTH") to KeyProblem.TooShort,
            EngineException("E_RECOVERY_KEY") to KeyProblem.WrongKey(emptyList()),
            EngineException("E_FORBIDDEN") to KeyProblem.TooManyDevices,
            EngineException("E_RATE_LIMITED", seconds = 9) to KeyProblem.TooManyTries(9),
        )) {
            flow.addAnswer = { throw code }
            model.send(AddDeviceAction.Add)
            runCurrent()
            val state = model.state.value as AddDeviceState.EnterKey
            assertEquals(code.code, problem, state.problem)
            assertFalse(state.adding)
            assertFalse(state.mayHaveArrived)
            assertEquals("ABCD", state.key.text)
        }
    }

    @Test fun afterALostAnswerTheClientSaysWhetherThePhoneWasAdded() = runTest {
        session.start()
        val model = AddDeviceModel(flow, address, "ada", null, session, nav, backgroundScope, io(), engine::signIn)
        model.send(AddDeviceAction.Edit(Secret("ABCD")))
        engine.client.status = engine.client.status.copy(phase = Phase.NoAccount)
        flow.addAnswer = { throw EngineException("E_NETWORK") }
        model.send(AddDeviceAction.Add)
        runCurrent()
        val lost = model.state.value as AddDeviceState.EnterKey
        assertEquals(KeyProblem.ConnectionDropped, lost.problem)
        assertTrue(lost.mayHaveArrived)
        assertNull("the account is not there: nothing is opened", memory.instance)
        // It arrived after all: the next try asks first, and adds nothing twice.
        engine.client.status = engine.client.status.copy(phase = Phase.Ready)
        model.send(AddDeviceAction.Add)
        runCurrent()
        assertEquals(listOf(Page.Home), nav.stack.value)
        assertEquals(engine.instance, memory.instance)
        assertEquals(listOf("add ABCD", "end"), flow.got)
    }

    @Test fun aLostAnswerThatArrivedLeadsHomeAtOnce() = runTest {
        session.start()
        val model = AddDeviceModel(flow, address, "ada", null, session, nav, backgroundScope, io(), engine::signIn)
        model.send(AddDeviceAction.Edit(Secret("ABCD")))
        flow.addAnswer = { throw EngineException("E_TIMEOUT") }
        model.send(AddDeviceAction.Add)
        runCurrent()
        assertEquals(listOf(Page.Home), nav.stack.value)
        assertEquals(engine.instance, memory.instance)
    }

    @Test fun anExpiredSignInBeginsAgain() = runTest {
        nav.go(Page.SignIn(flow, address))
        nav.go(Page.AddDevice(flow, address, "ada", null))
        flow.addAnswer = { throw EngineException("E_SIGNIN_EXPIRED") }
        val model = AddDeviceModel(flow, address, "ada", null, session, nav, backgroundScope, io(), engine::signIn)
        model.send(AddDeviceAction.Edit(Secret("ABCD")))
        model.send(AddDeviceAction.Add)
        runCurrent()
        assertEquals(listOf(Page.Start, Page.SignIn(flow, address)), nav.stack.value)
    }

    @Test fun noStateOrPagePrintsASecretOrAName() = runTest {
        val model = SignInModel(flow, address, nav, backgroundScope, io())
        model.send(SignInAction.EditName("ada"))
        model.send(SignInAction.EditPassword(Secret("hunter22")))
        val code = CodeModel(flow, address, "ada", false, nav, backgroundScope, io())
        code.send(CodeAction.Edit(Secret("ABCD-EFGH")))
        val key = AddDeviceModel(flow, address, "ada", Secret("WXYZ-WXYZ"), session, nav, backgroundScope, io(), engine::signIn)
        key.send(AddDeviceAction.Edit(Secret("KLMN OPQR")))
        val printed = listOf(
            model.state.value.password, code.state.value, key.state.value, Page.AddDevice(flow, address, "ada", Secret("WXYZ-WXYZ")), Page.Code(flow, address, "ada"),
            Page.SignIn(flow, address), StatusView(Phase.Ready, null, Connection.Online, "u1", "ada"), EngineException("E_UNAUTHENTICATED"),
        ).joinToString()
        for (secret in listOf("hunter22", "ABCD", "WXYZ", "KLMN", "ada", "example")) assertFalse("$secret in $printed", printed.contains(secret))
    }

    @Test fun aSignInAgainStopsTheClientOfThatInstanceFirst() = runTest {
        memory.instance = engine.instance
        session.start()
        waitFor { runCatching { session.client() }.isSuccess }
        val start = StartModel(engine, session, nav, backgroundScope, io())
        runCurrent()
        start.send(StartAction.EditAddress("chat.example.org"))
        start.send(StartAction.Connect)
        runCurrent()
        assertNull("no E_RUNNING", start.state.value.problem)
        assertTrue(nav.top is Page.SignIn)
        assertTrue(engine.client.stopped)
    }

    @Test fun aDeviceThatCouldNotBeErasedYetShowsStartWithWhy() = runTest {
        memory.instance = engine.instance
        session.start()
        waitFor { runCatching { session.client() }.isSuccess }
        engine.client.status = engine.client.status.copy(phase = Phase.Revoked, failure = "E_STILL_OPEN")
        nav.reset(Page.Home)
        HomeModel(session, nav, backgroundScope, io())
        runCurrent()
        assertEquals(listOf(Page.Start), nav.stack.value)
        val start = StartModel(engine, session, nav, backgroundScope, io())
        runCurrent()
        assertEquals("E_STILL_OPEN", start.state.value.failed)
        start.send(StartAction.EditAddress("chat.example.org"))
        assertEquals("said once, and gone when the person goes on", null, start.state.value.failed)
    }

    @Test fun anInstanceTheEngineRefusesToStartLeadsToStart() = runTest {
        memory.instance = engine.instance
        engine.startFails = "E_REVOKED"
        session.start()
        waitFor { memory.instance == null }
        nav.reset(Page.Home)
        HomeModel(session, nav, backgroundScope, io())
        runCurrent()
        assertEquals(listOf(Page.Start), nav.stack.value)
        assertEquals("E_REVOKED", StartModel(engine, session, nav, backgroundScope, io()).also { runCurrent() }.state.value.failed)
    }
}
