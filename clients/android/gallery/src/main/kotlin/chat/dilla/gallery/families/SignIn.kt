package chat.dilla.gallery

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import chat.dilla.components.TabBar
import chat.dilla.home.HomeAction
import chat.dilla.home.HomeRow
import chat.dilla.home.HomeRows
import chat.dilla.home.HomeScreen
import chat.dilla.home.HomeState
import chat.dilla.home.HomeTab
import chat.dilla.home.LastMessage
import chat.dilla.home.ServerHead
import chat.dilla.home.TabMarks
import chat.dilla.home.TabsAction
import chat.dilla.home.TabsState
import chat.dilla.home.VoicePerson
import chat.dilla.model.ConnectionLine
import chat.dilla.model.Forget
import chat.dilla.model.Mark
import chat.dilla.model.Progress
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
import chat.dilla.signin.StartProblem
import chat.dilla.signin.StartScreen
import chat.dilla.signin.StartState
import chat.dilla.signin.Unfinished
import chat.dilla.signin.asked

private const val HOST = Cast.Hosts.midgard
private val HANDLE = Cast.ada.handle
private const val KEY = Cast.Secrets.recoveryKey
private val backupCode = Cast.backupCodes.first()

internal val start = StartState(invite = Secret(""), address = HOST, instances = emptyList(), checking = false, problem = null)
internal val signInForm = SignInState(HOST, name = HANDLE, password = Secret(Cast.Secrets.password), passkey = PasskeyWay.Offered, problem = null, busy = false)
private val code = CodeState(HOST, HANDLE, CodeKind.Authenticator, Secret(Cast.Secrets.signInCode), problem = null, busy = false)
private val addDevice = AddDeviceState.EnterKey(HOST, HANDLE, key = Secret(KEY.take(22)), helpers = KeyHelper.entries.toSet(), problem = null, adding = false)
private val added = AddedState(HOST, HANDLE, Cast.Devices.phone, restored = Progress(3, 10))

private val lounge = HomeRow.Voice(idOf("lounge"), Cast.Rooms.lounge, listOf(
    VoicePerson(Cast.mira.person(), speaking = true), VoicePerson(Cast.sam.person(), live = true), VoicePerson(Cast.bjorn.person(), microphoneOff = true),
))
private val general = HomeRow.Channel(idOf("general"), Cast.Channels.general, LastMessage(Cast.mira.name, excerptOf(Cast.Messages.packingList)), Mark.New(3))
private val raids = HomeRow.Category(idOf("raids"), Cast.Categories.raids, folded = false, shown = 2, total = 2)
private val loot = HomeRow.Channel(idOf("loot"), Cast.Channels.loot, LastMessage(Cast.lin.name, excerptOf("@${Cast.ada.name} ${Cast.Messages.whichChest}")), Mark.Mention(1))
private val longName = HomeRow.Channel(idOf("long"), Cast.Channels.longName, last = null, mark = Mark.None)
private val officers = HomeRow.Channel(idOf("officers"), Cast.Channels.officers, last = null, mark = Mark.None, isPrivate = true)
private val harbour = HomeRow.Voice(idOf("harbour"), Cast.Rooms.harbour, emptyList())
private val afk = HomeRow.Voice(idOf("afk"), Cast.Rooms.afk, emptyList(), isAfk = true)

private val marks = TabMarks(messages = Mark.New(2), activity = Mark.Mention(3))
internal val main = HomeState(
    ServerHead(Cast.midgard.at, Cast.midgard.name, online = 4, inVoice = 3, mentionsElsewhere = 2), connection = null,
    HomeRows.Ready(listOf(lounge, general, raids, loot, longName, officers, harbour, afk)), callBar = null, marks, notice = null,
)

/** What is typed stays; everything else stands still, as on the board. */
private fun typed(state: StartState, action: StartAction) = when (action) {
    is StartAction.EditInvite -> state.copy(invite = action.invite, inviteHost = hostOf(action.invite.text), problem = null)
    is StartAction.EditAddress -> state.copy(address = action.text, problem = null)
    StartAction.PasteInvite -> state.copy(invite = Secret(Cast.Invites.raid), inviteHost = hostOf(Cast.Invites.raid), problem = null)
    StartAction.AskAgain -> state.copy(unfinished = (state.unfinished as? Unfinished.Unknown)?.asked() ?: state.unfinished)
    StartAction.ForgetDevice -> state.asking(true)
    StartAction.KeepSignUp -> state.asking(false)
    StartAction.ForgetSignUp -> state.copy(unfinished = null)
    else -> state
}
private fun StartState.asking(whether: Boolean) = copy(unfinished = (unfinished as? Unfinished.Unknown)?.copy(forget = Forget.Asked.takeIf { whether }) ?: unfinished)
private fun typed(state: SignInState, action: SignInAction) = when (action) {
    is SignInAction.EditName -> state.copy(name = action.text)
    is SignInAction.EditPassword -> state.copy(password = action.password)
    else -> state
}
private fun typed(state: CodeState, action: CodeAction) = if (action == CodeAction.UseBackupCode) state.copy(kind = CodeKind.Backup, code = Secret(""), problem = null)
else if (action == CodeAction.UseAuthenticatorApp) state.copy(kind = CodeKind.Authenticator, code = Secret(""), problem = null)
else if (action is CodeAction.Edit) state.copy(code = action.code, problem = null) else state
private fun typed(state: AddDeviceState, action: AddDeviceAction): AddDeviceState = when {
    state !is AddDeviceState.EnterKey -> state
    action is AddDeviceAction.Edit -> state.copy(key = action.key, problem = state.problem.takeIf { it is KeyProblem.TooManyTries })
    action is AddDeviceAction.Use -> state.copy(key = Secret(KEY), problem = state.problem.takeIf { it is KeyProblem.TooManyTries })
    else -> state
}
internal fun folded(state: HomeState, action: HomeAction): HomeState {
    val rows = (state.rows as? HomeRows.Ready)?.rows
    if (action !is HomeAction.ToggleCategory || rows == null) return state
    return state.copy(rows = HomeRows.Ready(rows.map { if (it is HomeRow.Category && it.id == action.id) it.copy(folded = !it.folded) else it }))
}

internal fun start(id: String, state: StartState) = fixture(id, state, next = ::typed) { shown, send -> StartScreen(shown, send) }
internal fun signIn(id: String, state: SignInState) = fixture(id, state, next = ::typed) { shown, send -> SignInScreen(shown, send) }
private fun enterCode(id: String, state: CodeState) = fixture(id, state, next = ::typed) { shown, send -> CodeScreen(shown, send) }
private fun done(id: String, state: AddedState) = fixture(id, state) { shown, send: (AddedAction) -> Unit -> AddedScreen(shown, send) }
private fun addDevice(id: String, state: AddDeviceState) = fixture(id, state, next = ::typed) { shown, send -> AddDeviceScreen(shown, send) }
internal fun home(id: String, state: HomeState, next: (HomeState, HomeAction) -> HomeState = ::afterOn) = fixture(id, state, next = next) { shown, send -> HomeScreen(shown, send) }
private fun tabs(active: HomeTab, id: String) = fixture("Tabs:active=$id", TabsState(active, marks), next = { state, action: TabsAction -> if (action is TabsAction.Tab) state.copy(active = action.tab) else state }) { shown, send ->
    Box(Modifier.fillMaxSize()) { TabBar(shown, Modifier.align(Alignment.BottomCenter)) { send(TabsAction.Tab(it)) } }
}

/** Sign in, add this phone, and the first look at Home. */
internal val signIn = Built(
    fixtures = listOf(
        start("Start", start),
        start("A-1.1", start.copy(checking = true, checkedHost = HOST)),
        start("A-1.2", start.copy(address = Cast.Invites.badAddress, problem = StartProblem.CouldNotConnect, checkedHost = Cast.Invites.badAddress)),
        start("A-1.3", start.copy(invite = Secret(Cast.Invites.bad), address = "", problem = StartProblem.BadInvite)),
        signIn("SignIn", signInForm),
        signIn("A-2.1", signInForm.copy(problem = SignInProblem.WrongPassword)),
        signIn("A-2.2", signInForm.copy(problem = SignInProblem.TooManyTries(42))),
        signIn("A-2.3", signInForm.copy(name = "", password = Secret(""), passkey = PasskeyWay.Waiting)),
        signIn("A-3.2", signInForm.copy(name = "", password = Secret(""), problem = SignInProblem.PasskeyClosed)),
        signIn("A-3.3", signInForm.copy(problem = SignInProblem.NoSecondFactor(HANDLE))),
        signIn("A-4.1", signInForm.copy(problem = SignInProblem.NoRecoveryData(HANDLE))),
        signIn("SI-3.1", signInForm.copy(name = "", password = Secret(""), atProvider = true)),
        signIn("SI-3.2", signInForm.copy(name = "", password = Secret(""), problem = SignInProblem.PasskeyOfAnotherAccount)),
        enterCode("SignInCode", code),
        enterCode("SI-1.1", code.copy(code = Secret(""), problem = CodeProblem.Wrong)),
        enterCode("SI-1.2", code.copy(code = Secret("4812"))),
        enterCode("SI-1.3", code.copy(kind = CodeKind.Backup, code = Secret(backupCode))),
        enterCode("SI-1.4", code.copy(kind = CodeKind.Backup, code = Secret(Cast.Secrets.refusedBackupCode), problem = CodeProblem.Wrong)),
        enterCode("SI-2.1", code.copy(problem = CodeProblem.ConnectionDropped)),
        addDevice("AddDevice", addDevice),
        addDevice("SI-2.2", addDevice.copy(key = Secret(KEY), problem = KeyProblem.ConnectionDropped)),
        addDevice("SI-2.3", AddDeviceState.SignInRanOut(HOST, HANDLE)),
        addDevice("SI-4.1", addDevice.copy(key = Secret(KEY.take(44)), problem = KeyProblem.TooShort)),
        addDevice("SI-4.2", addDevice.copy(key = Secret(backupCode), problem = KeyProblem.BackupCodeTyped)),
        addDevice("SI-4.3", addDevice.copy(key = Secret(KEY), problem = KeyProblem.TooManyDevices)),
        addDevice("B-1.1", addDevice.copy(key = Secret(KEY.replaceRange(23, 24, "O")), problem = KeyProblem.WrongKey(listOf(6)))),
        addDevice("B-1.2", addDevice.copy(key = Secret(KEY), adding = true)),
        addDevice("44-5.3", addDevice.copy(key = Secret(KEY), problem = KeyProblem.WrongKey(emptyList()))),
        done("Added", added),
        done("SI-5.1", added.copy(restored = Progress(10, 10))),
        done("SI-5.2", added.copy(hasGaps = true)),
        enterCode("States-SI-1:state=maybeused", code.copy(kind = CodeKind.Backup, code = Secret(Cast.Secrets.refusedBackupCode), problem = CodeProblem.Wrong, unanswered = Secret(Cast.Secrets.refusedBackupCode))),
        addDevice("States-SI-4:state=maybeadded", addDevice.copy(key = Secret(KEY), problem = KeyProblem.TooManyDevices, mayHaveArrived = true)),
        addDevice("States-SI-2:state=waiting", addDevice.copy(key = Secret(KEY), problem = KeyProblem.TooManyTries(42))),
        addDevice("States-44-5:state=damaged", addDevice.copy(key = Secret(KEY), problem = KeyProblem.DamagedData)),
        home("Main", main),
        home("C-1.1", main.copy(server = main.server?.copy(online = 0, inVoice = 0, mentionsElsewhere = 0), rows = HomeRows.Loading)),
        home("C-1.2", main.copy(connection = ConnectionLine.Offline, rows = HomeRows.Ready(listOf(lounge, general, raids, loot, longName, harbour)))),
        home("AN1-1.1", main.copy(rows = HomeRows.Ready(listOf(lounge.copy(people = emptyList(), count = 3), general, raids, loot, longName, officers, harbour)))),
        home("410-1.1", main.copy(server = main.server?.copy(mentionsElsewhere = 0), rows = HomeRows.Ready(listOf(lounge.copy(people = emptyList(), count = 3), general, loot, longName)), tabs = TabMarks(Mark.None, Mark.None))),
        tabs(HomeTab.Home, "home"), tabs(HomeTab.Messages, "dms"), tabs(HomeTab.Activity, "activity"), tabs(HomeTab.You, "you"),
    ),
    walks = listOf(Walk(2) { SignInWalk() }),
)

private enum class Step { Start, SignIn, Code, AddDevice, Added, Home }

/** Path 2: from the first start to Home. Each step keeps what was typed when a person comes back to it. */
@Composable
private fun SignInWalk() {
    var at by rememberSaveable { mutableStateOf(Step.Start) }
    fun back() { at = Step.entries[maxOf(at.ordinal - 1, 0)] }
    // An account that was added is added: from there on nothing leads back.
    BackHandler(enabled = at in Step.SignIn..Step.AddDevice) { back() }
    when (at) {
        Step.Start -> Shown("start", start, ::typed) { state, send -> StartScreen(state) { send(it); if (it == StartAction.Connect) at = Step.SignIn } }
        Step.SignIn -> Shown("sign in", signInForm.copy(name = "", password = Secret("")), ::typed) { state, send ->
            SignInScreen(state) { send(it); when (it) { SignInAction.SignIn -> at = Step.Code; SignInAction.Back -> back(); else -> Unit } }
        }
        Step.Code -> Shown("code", code.copy(code = Secret("")), ::typed) { state, send ->
            CodeScreen(state) { send(it); when (it) { CodeAction.Verify -> at = Step.AddDevice; CodeAction.Back -> back(); else -> Unit } }
        }
        Step.AddDevice -> Shown("add device", addDevice.copy(key = Secret("")) as AddDeviceState, ::typed) { state, send ->
            AddDeviceScreen(state) { send(it); when (it) { AddDeviceAction.Add -> at = Step.Added; AddDeviceAction.Back -> back(); else -> Unit } }
        }
        Step.Added -> AddedScreen(added) { at = Step.Home }
        Step.Home -> ConnectedHome()
    }
}
