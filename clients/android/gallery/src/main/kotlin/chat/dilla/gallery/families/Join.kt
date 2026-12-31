package chat.dilla.gallery

import androidx.activity.compose.BackHandler
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import chat.dilla.components.SheetOver
import chat.dilla.home.HomeRow
import chat.dilla.home.HomeRows
import chat.dilla.home.HomeScreen
import chat.dilla.home.TabMarks
import chat.dilla.join.AccountAction
import chat.dilla.join.AccountFailure
import chat.dilla.join.AccountScreen
import chat.dilla.join.AccountState
import chat.dilla.join.AuthenticatorAction
import chat.dilla.join.AuthenticatorScreen
import chat.dilla.join.AuthenticatorState
import chat.dilla.join.BackupCodesAction
import chat.dilla.join.BackupCodesScreen
import chat.dilla.join.BackupCodesState
import chat.dilla.join.DigitsProblem
import chat.dilla.join.FactorAction
import chat.dilla.join.FactorScreen
import chat.dilla.join.FactorState
import chat.dilla.join.InviteProblem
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
import chat.dilla.model.Forget
import chat.dilla.model.Held
import chat.dilla.model.Host
import chat.dilla.model.Mark
import chat.dilla.model.Progress
import chat.dilla.model.Refusal
import chat.dilla.model.SecondFactor
import chat.dilla.model.Secret
import chat.dilla.signin.SignInProblem
import chat.dilla.signin.Unfinished

private val HOST = checkNotNull(Host.of(Cast.Hosts.midgard))
private val HANDLE = Cast.ada.handle
/** The instance takes no shorter one. */
private const val SHORTEST_PASSWORD = 12

private val opened = JoinState(Secret(Cast.Invites.raid), HOST, known = false, problem = null, busy = false, leadsBack = false)
private val account = AccountState(HOST, HANDLE, Secret(Cast.Secrets.password), nameProblem = null, passwordTooShort = false, terms = null, failure = null, busy = false)
private val recoveryKey = RecoveryKeyState(HOST, HANDLE, Cast.Secrets.recoveryKey.chunked(4).map { Secret(it) }, saved = false)
private val inDoubt = recoveryKey.copy(saved = true, held = Held.Unsure)
private val asks = inDoubt.copy(refusal = Refusal.NameTaken, forget = Forget.Asked)
private val factor = FactorState(HOST, HANDLE, passkeyPossible = true)
private val authenticator = AuthenticatorState(HOST, HANDLE, Secret(Cast.Secrets.setupKey), digits = Secret("481204"), problem = null, busy = false)
private val backupCodes = BackupCodesState(HOST, HANDLE, Cast.backupCodes.map { Secret(it) }, saved = false)

/** Where an invite leads, as the core would say it. */
internal fun hostOf(invite: String) = Host.of(invite.substringAfter("https://", "").substringBefore('/'))
private fun typed(state: JoinState, action: JoinAction) = if (action is JoinAction.Edit) state.copy(invite = action.invite, host = hostOf(action.invite.text), problem = null) else state
internal fun typed(state: AccountState, action: AccountAction) = when (action) {
    is AccountAction.EditName -> state.copy(name = action.text, nameProblem = null, failure = state.failure.afterAnEdit)
    is AccountAction.EditPassword -> state.copy(password = action.password, passwordTooShort = false, failure = state.failure.afterAnEdit)
    is AccountAction.TickTerms -> state.copy(terms = state.terms?.copy(ticked = action.ticked))
    AccountAction.Agree -> state.copy(terms = state.terms?.copy(done = true))
    AccountAction.Create -> state.copy(passwordTooShort = state.password.text.length < SHORTEST_PASSWORD)
    else -> state
}
/** Only the clock ends a wait. */
private val AccountFailure?.afterAnEdit get() = takeIf { it is AccountFailure.TooManyTries }
private fun next(state: RecoveryKeyState, action: RecoveryKeyAction) = when (action) {
    is RecoveryKeyAction.Tick -> state.copy(saved = action.saved)
    RecoveryKeyAction.ForgetDevice -> state.copy(forget = Forget.Asked)
    RecoveryKeyAction.KeepSignUp, RecoveryKeyAction.ForgetSignUp -> state.copy(forget = null)
    else -> state
}
private fun next(state: FactorState, action: FactorAction) = when (action) {
    FactorAction.ForgetDevice -> state.copy(forget = Forget.Asked)
    FactorAction.KeepSignUp, FactorAction.ForgetSignUp -> state.copy(forget = null)
    is FactorAction.Continue -> state
}
private fun typed(state: AuthenticatorState, action: AuthenticatorAction) = if (action is AuthenticatorAction.Edit) state.copy(digits = action.digits, problem = null) else state
private fun ticked(state: BackupCodesState, action: BackupCodesAction) = if (action is BackupCodesAction.Tick) state.copy(saved = action.saved) else state

private fun join(id: String, state: JoinState) = fixture(id, state, next = ::typed) { shown, send -> JoinScreen(shown, send) }
private fun account(id: String, state: AccountState) = fixture(id, state, next = ::typed) { shown, send -> AccountScreen(shown, send) }
private fun recoveryKey(id: String, state: RecoveryKeyState) = fixture(id, state, next = ::next) { shown, send -> RecoveryKeyScreen(shown, send) }
private fun factor(id: String, state: FactorState) = fixture(id, state, next = ::next) { shown, send -> FactorScreen(shown, send) }
private fun backupCodes(id: String, state: BackupCodesState) = fixture(id, state, next = ::ticked) { shown, send -> BackupCodesScreen(shown, send) }
private fun authenticator(id: String, state: AuthenticatorState) = fixture(id, state, next = ::typed) { shown, send -> AuthenticatorScreen(shown, send) }

private fun typed(state: JoinServerState, action: JoinServerAction) = if (action is JoinServerAction.Edit) state.copy(invite = action.invite, problem = state.problem.takeIf { it == JoinServerProblem.SignedOut }) else state

/** Home as these boards draw it: fewer channels, and nobody by name in the voice channel. */
private val overHome = main.copy(rows = HomeRows.Ready((main.rows as HomeRows.Ready).rows.filterNot { it.id == idOf("officers") || it.id == idOf("afk") }.map { if (it is HomeRow.Voice) it.copy(people = emptyList(), count = it.count) else it }))
private val opensServer = JoinServerState(Secret(Cast.Invites.vanaheim), HOST, HANDLE, problem = null, busy = false)
private fun joinServer(id: String, state: JoinServerState) = fixture(id, state, next = ::typed) { shown, send -> SheetOver({ JoinServerSheet(shown, send) }) { HomeScreen(overHome) {} } }

/** Join by an invite, create an account. */
internal val join = Built(
    fixtures = listOf(
        join("Join", opened),
        account("Account", account),
        recoveryKey("RecoveryKey", recoveryKey),
        factor("SecondFactor", factor),
        authenticator("Code", authenticator),
        backupCodes("Done", backupCodes),
        account("A-5.1", account.copy(terms = Terms(ticked = true, done = false))),
        join("A-5.2", opened.copy(problem = InviteProblem.Expired, leadsBack = true)),
        account("A-5.3", account.copy(password = Secret(Cast.Secrets.password.take(8)), nameProblem = NameProblem.Taken, passwordTooShort = true)),
        join("A-6.1", opened.copy(problem = InviteProblem.NoNewAccounts, leadsBack = true)),
        authenticator("A-6.2", authenticator.copy(problem = DigitsProblem.ConnectionDropped)),
        home("A-7.1", main.copy(server = null, rows = HomeRows.NoServer(HOST, HANDLE), tabs = TabMarks(Mark.None, Mark.None))),
        home("A-7.2", overHome.copy(restored = Progress(3, 10))),
        joinServer("C-6.1", opensServer),
        joinServer("C-6.2", opensServer.copy(problem = JoinServerProblem.Expired)),
        account("Account:state=void", account.copy(nameProblem = NameProblem.Taken, keyIsVoid = true)),
        recoveryKey("RecoveryKey:state=making", recoveryKey.copy(saved = true, busy = true)),
        recoveryKey("RecoveryKey:state=dropped", recoveryKey.copy(saved = true, failure = AccountFailure.ConnectionDropped)),
        recoveryKey("RecoveryKey:state=unknown", inDoubt),
        recoveryKey("RecoveryKey:state=unknowndropped", inDoubt.copy(failure = AccountFailure.ConnectionDropped)),
        recoveryKey("RecoveryKey:state=unknownwaiting", inDoubt.copy(failure = AccountFailure.TooManyTries(42))),
        recoveryKey("RecoveryKey:state=refused", inDoubt.copy(refusal = Refusal.NameTaken)),
        recoveryKey("RecoveryKey:state=otherinstance", recoveryKey.copy(saved = true, failure = AccountFailure.OtherInstance)),
        recoveryKey("RecoveryKey:state=phonefailed", recoveryKey.copy(saved = true, failure = AccountFailure.Failed("E_STORE"))),
        recoveryKey("RecoveryKey:state=unfinished", recoveryKey.copy(saved = true, held = Held.Unfinished)),
        recoveryKey("RecoveryKey:state=forget", asks),
        recoveryKey("RecoveryKey:state=forgetting", asks.copy(forget = Forget.Running)),
        recoveryKey("RecoveryKey:state=forgetfailed", asks.copy(forget = Forget.KeyKept)),
        factor("SecondFactor:state=forget", factor.copy(forget = Forget.Asked)),
        factor("SecondFactor:state=forgetfailed", factor.copy(forget = Forget.ConnectionDropped)),
        authenticator("Code:state=again", authenticator.copy(digits = Secret(""), replacesEarlier = true)),
        backupCodes("Done:state=again", backupCodes.copy(replacesEarlier = true)),
        joinServer("States-C-6:state=signedout", opensServer.copy(problem = JoinServerProblem.SignedOut)),
        start("Start:state=noaccount", start.copy(unfinished = Unfinished.NoAccount)),
        start("Start:state=unknown", start.copy(unfinished = Unfinished.Unknown(HOST))),
        start("Start:state=unfinished", start.copy(unfinished = Unfinished.Unknown(HOST, isMade = true))),
        start("Start:state=madeinvite", start.copy(unfinished = Unfinished.Unknown(HOST, isMade = true), invite = Secret(Cast.Invites.raid), inviteHost = HOST)),
        start("Start:state=otherinstance", start.copy(unfinished = Unfinished.Unknown(HOST, failure = AccountFailure.OtherInstance))),
        start("Start:state=wait", start.copy(unfinished = Unfinished.Unknown(HOST, failure = AccountFailure.TooManyTries(42)))),
        start("Start:state=forget", start.copy(unfinished = Unfinished.Unknown(HOST, forget = Forget.Asked))),
        start("Start:state=unknowninvite", start.copy(unfinished = Unfinished.Unknown(HOST), invite = Secret(Cast.Invites.raid), inviteHost = HOST)),
        join("Join:state=unknown", opened.copy(problem = InviteProblem.AccountMayExist, leadsBack = true)),
        join("Join:state=void", opened.copy(problem = InviteProblem.Expired, leadsBack = true, keyIsVoid = true)),
        signIn("SignIn:state=mayexist", signInForm.copy(name = Cast.mira.handle, problem = SignInProblem.AccountMayExist, accountMayExist = true)),
    ),
    walks = listOf(Walk(1) { JoinWalk() }),
)

private enum class JoinStep { Join, Account, RecoveryKey, Factor, Code, Done, Home }

/** Path 1: from an invite that somebody sent to Home. */
@Composable
private fun JoinWalk() {
    var at by rememberSaveable { mutableStateOf(JoinStep.Join) }
    fun back() { at = if (at == JoinStep.Code) JoinStep.Factor else JoinStep.Join }
    // From the key only the way on, and with it the account is there: nothing leads back to before it.
    BackHandler(enabled = at == JoinStep.Account || at == JoinStep.Code) { back() }
    when (at) {
        JoinStep.Join -> Shown("join", opened, ::typed) { state, send -> JoinScreen(state) { send(it); if (it == JoinAction.Connect) at = JoinStep.Account } }
        JoinStep.Account -> Shown("account", account.copy(name = "", password = Secret("")), ::typed) { state, send ->
            AccountScreen(state) { send(it); if (it == AccountAction.Create && state.password.text.length >= SHORTEST_PASSWORD) at = JoinStep.RecoveryKey else if (it == AccountAction.Back) back() }
        }
        JoinStep.RecoveryKey -> Shown("key", recoveryKey, ::next) { state, send -> RecoveryKeyScreen(state) { send(it); if (it == RecoveryKeyAction.Continue) at = JoinStep.Factor } }
        JoinStep.Factor -> Shown("factor", factor, ::next) { state, send -> FactorScreen(state) { send(it); if (it is FactorAction.Continue) at = if (it.factor == SecondFactor.Passkey) JoinStep.Done else JoinStep.Code } }
        JoinStep.Code -> Shown("code", authenticator.copy(digits = Secret("")), ::typed) { state, send ->
            AuthenticatorScreen(state) { send(it); when (it) { AuthenticatorAction.Verify -> at = JoinStep.Done; AuthenticatorAction.Back -> back(); else -> Unit } }
        }
        JoinStep.Done -> Shown("done", backupCodes, ::ticked) { state, send -> BackupCodesScreen(state) { send(it); if (it == BackupCodesAction.OpenDilla) at = JoinStep.Home } }
        JoinStep.Home -> ConnectedHome()
    }
}
