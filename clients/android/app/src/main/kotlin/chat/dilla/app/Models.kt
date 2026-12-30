package chat.dilla.app

import chat.dilla.model.ScreenModel
import chat.dilla.model.Secret
import chat.dilla.signin.AddDeviceAction
import chat.dilla.signin.AddDeviceState
import chat.dilla.signin.CodeAction
import chat.dilla.signin.CodeKind
import chat.dilla.signin.CodeProblem
import chat.dilla.signin.CodeState
import chat.dilla.signin.InstanceRow
import chat.dilla.signin.KeyHelper
import chat.dilla.signin.KeyProblem
import chat.dilla.signin.PasskeyWay
import chat.dilla.signin.SignInAction
import chat.dilla.signin.SignInProblem
import chat.dilla.signin.SignInState
import chat.dilla.signin.StartAction
import chat.dilla.signin.StartProblem
import chat.dilla.signin.StartState
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** A page's model: its state, and the engine called on [io], never on the main thread. */
abstract class Model<S, A>(first: S, protected val scope: CoroutineScope, protected val io: CoroutineDispatcher) : ScreenModel<S, A> {
    protected val now = MutableStateFlow(first)
    override val state: StateFlow<S> = now
    /** [call] on [io]; then its answer, or the engine's refusal. */
    protected fun <T> ask(call: () -> T, answer: (Result<T>) -> Unit) {
        scope.launch { answer(withContext(io) { runCatching(call) }) }
    }
    /** The page is left: what has to be said to the engine then goes on after the page's own calls have ended. */
    open fun leave() = Unit
}

internal val Throwable.code: String? get() = (this as? EngineException)?.code
internal val Throwable.seconds: Int? get() = (this as? EngineException)?.seconds?.toInt()

/** The answer did not come, or no connection could be made (without the phone's roots none is). Anything else that is not known counts as this too. */
internal fun isDropped(code: String?) = code == null || code in setOf("E_NETWORK", "E_TIMEOUT", "E_TLS_NO_ROOTS")

/** Start: the instances of this phone, and an address to sign in at. Invites and making an account come later (the join family). */
class StartModel(private val engine: Engine, private val session: Session, private val nav: Navigator, scope: CoroutineScope, io: CoroutineDispatcher) :
    Model<StartState, StartAction>(StartState(Secret(""), "", emptyList(), checking = false, problem = null), scope, io) {
    private var known = emptyList<InstanceRowView>()
    init {
        session.takeLeftWith()?.let { why -> now.update { it.copy(failed = why) } }
        ask({ engine.instances() to runCatching { session.client().status() }.getOrNull() }) { result ->
            result.onSuccess { (rows, status) ->
                known = rows
                // Only the account that runs has a known name: whether another instance has one is known only by starting it.
                now.update { it.copy(instances = rows.map { row -> InstanceRow(row.id, row.host, status?.username?.takeIf { row.id == session.instance && status.phase == Phase.Ready }) }) }
            }
        }
    }

    override fun send(action: StartAction) {
        when (action) {
            is StartAction.EditAddress -> now.update { it.copy(address = action.text, problem = null, failed = null) }
            StartAction.Connect -> if (!now.value.checking && now.value.address.isNotBlank()) begin(withScheme(now.value.address.trim()))
            is StartAction.Open -> {
                val row = known.firstOrNull { it.id == action.instanceId } ?: return
                if (row.id == session.instance) nav.reset(Page.Home) else begin(row.address)
            }
            else -> Unit
        }
    }

    private fun begin(address: String) {
        now.update { it.copy(checking = true, problem = null, checkedHost = address) }
        // A client of that instance holds it: it stops first (else E_RUNNING).
        ask({ session.stopNow(); engine.signIn(address).let { it to shownHost(it.address()) } }) { result ->
            now.update { it.copy(checking = false) }
            result.onSuccess { (flow, at) -> nav.go(Page.SignIn(flow, at)) }.onFailure { now.update { state -> state.copy(problem = StartProblem.CouldNotConnect) } }
        }
    }
}

/** An instance as the pages name it: its host, and its port where it has one of its own. */
internal fun shownHost(address: String): String =
    address.substringAfter("://").substringBefore('/').substringBefore('?').substringBefore('#').substringAfterLast('@').ifEmpty { address }

/** The engine takes a whole address: a host typed alone is one over HTTPS. */
internal fun withScheme(address: String) = if ("://" in address) address else "https://$address"

/** The name and the password. Passkeys and identity providers come later. */
class SignInModel(private val flow: SignInFlow, private val address: String, private val nav: Navigator, scope: CoroutineScope, io: CoroutineDispatcher) :
    Model<SignInState, SignInAction>(SignInState(address, "", Secret(""), PasskeyWay.NotPossibleHere, problem = null, busy = false), scope, io) {
    override fun send(action: SignInAction) {
        when (action) {
            is SignInAction.EditName -> now.update { it.copy(name = action.text, problem = null) }
            is SignInAction.EditPassword -> now.update { it.copy(password = action.password, problem = null) }
            SignInAction.SignIn -> if (!now.value.busy && now.value.name.isNotBlank() && now.value.password.text.isNotEmpty()) {
                val name = now.value.name.trim()
                val password = now.value.password.text
                now.update { it.copy(busy = true, problem = null) }
                ask({ flow.login(name, password) }) { result ->
                    // The password is not kept once it was used.
                    now.update { it.copy(busy = false, password = if (result.isSuccess) Secret("") else it.password) }
                    result.onSuccess { owed ->
                        when (owed) {
                            Owed.Nothing -> nav.go(Page.AddDevice(flow, address, name, backupCode = null))
                            Owed.Code -> nav.go(Page.Code(flow, address, name))
                            // v0 cannot use a passkey yet: the page says so where its way is.
                            Owed.Passkey -> now.update { it.copy(passkey = PasskeyWay.NotPossibleHere) }
                        }
                    }.onFailure { failure -> now.update { it.copy(problem = signInProblem(failure)) } }
                }
            }
            SignInAction.Back, SignInAction.BackToInstances -> { ask({ flow.end() }) {}; nav.back() }
            else -> Unit
        }
    }
}

internal fun signInProblem(failure: Throwable): SignInProblem = when (failure.code) {
    "E_UNAUTHENTICATED" -> SignInProblem.WrongPassword
    "E_RATE_LIMITED" -> SignInProblem.TooManyTries(failure.seconds ?: 60)
    else -> SignInProblem.ConnectionDropped
}

/**
 * The code of the authenticator app, checked at once, or a backup code, which goes with the recovery key ([SignInFlow.addDeviceWithBackupCode]).
 * [wrongBackupCode]: that one came back refused.
 */
class CodeModel(
    private val flow: SignInFlow, private val address: String, private val handle: String, wrongBackupCode: Boolean, private val nav: Navigator, scope: CoroutineScope, io: CoroutineDispatcher,
) : Model<CodeState, CodeAction>(
    CodeState(address, handle, if (wrongBackupCode) CodeKind.Backup else CodeKind.Authenticator, Secret(""), problem = if (wrongBackupCode) CodeProblem.Wrong else null, busy = false), scope, io,
) {
    override fun send(action: CodeAction) {
        when (action) {
            is CodeAction.Edit -> now.update { it.copy(code = action.code, problem = null) }
            CodeAction.UseBackupCode -> now.update { it.copy(kind = CodeKind.Backup, code = Secret(""), problem = null) }
            CodeAction.UseAuthenticatorApp -> now.update { it.copy(kind = CodeKind.Authenticator, code = Secret(""), problem = null) }
            CodeAction.Verify -> if (!now.value.busy && now.value.code.text.isNotEmpty()) verify()
            CodeAction.Back -> nav.back()
        }
    }

    private fun verify() {
        val sent = now.value.code
        if (now.value.kind == CodeKind.Backup) {
            nav.go(Page.AddDevice(flow, address, handle, backupCode = sent))
            now.update { it.copy(code = Secret("")) }
            return
        }
        now.update { it.copy(busy = true, problem = null) }
        ask({ flow.code(sent.text) }) { result ->
            now.update { it.copy(busy = false) }
            result.onSuccess {
                now.update { it.copy(code = Secret(""), unanswered = null) }
                nav.go(Page.AddDevice(flow, address, handle, backupCode = null))
            }.onFailure { failure ->
                when (failure.code) {
                    // The sign-in has to begin again.
                    "E_NO_ASSERTION" -> nav.back()
                    // A wrong code of the app is over.
                    "E_UNAUTHENTICATED" -> now.update { it.copy(problem = CodeProblem.Wrong, code = Secret("")) }
                    "E_RATE_LIMITED" -> now.update { it.copy(problem = CodeProblem.TooManyTries(failure.seconds ?: 60)) }
                    // Lost on its way: the code stays.
                    else -> now.update { it.copy(problem = CodeProblem.ConnectionDropped, unanswered = sent) }
                }
            }
        }
    }
}

/** The recovery key, as typed: the engine takes out spaces and dashes. Adding with a code from another device comes later. */
class AddDeviceModel(
    private val flow: SignInFlow, address: String, handle: String, private val backupCode: Secret?, private val session: Session, private val nav: Navigator,
    scope: CoroutineScope, io: CoroutineDispatcher, private val signInAgain: (address: String) -> SignInFlow,
) : Model<AddDeviceState, AddDeviceAction>(AddDeviceState.EnterKey(address, handle, Secret(""), setOf(KeyHelper.Paste), problem = null, adding = false), scope, io) {
    private val key get() = now.value as AddDeviceState.EnterKey
    /** The flow was ended to ask the client whether the phone was added: a new sign-in is needed to add it after all. */
    @Volatile private var ended = false

    override fun send(action: AddDeviceAction) {
        when (action) {
            is AddDeviceAction.Edit -> now.update { key.copy(key = action.key, problem = null) }
            AddDeviceAction.Add -> if (!key.adding && key.key.text.isNotEmpty()) add()
            AddDeviceAction.Back -> nav.back()
            else -> Unit
        }
    }

    private fun add() {
        val typed = key.key.text
        val askFirst = key.mayHaveArrived
        now.update { key.copy(adding = true, problem = null) }
        ask({
            val instance = flow.instanceId()
            // After a lost answer the phone may be a device of the account already: that is asked first.
            if (askFirst && session.isAdded(instance)) true
            else if (ended) throw EngineException("E_SIGNIN_EXPIRED")
            else {
                val added = runCatching { if (backupCode == null) flow.addDevice(typed) else flow.addDeviceWithBackupCode(backupCode.text, typed) }
                val failure = added.exceptionOrNull()
                // The sign-in holds the instance until it ends: no client starts before that (E_RUNNING).
                if (failure == null || isDropped(failure.code)) { flow.end(); ended = true }
                when {
                    failure == null -> { session.use(instance); true }
                    isDropped(failure.code) && session.isAdded(instance) -> true
                    else -> throw failure
                }
            }
        }) { result ->
            result.onSuccess {
                nav.reset(Page.Home)
            }.onFailure { failure ->
                when (failure.code) {
                    // A sign-in that cannot go on begins again, with a new flow, from the name and the password.
                    "E_SIGNIN_EXPIRED" -> {
                        val address = flow.address()
                        ask({ runCatching { flow.end() }; signInAgain(address) to shownHost(address) }) { again ->
                            again.onSuccess { (next, at) -> nav.backTo({ it is Page.SignIn }) { Page.SignIn(next, at) } }.onFailure { nav.backTo({ it is Page.SignIn }) }
                        }
                    }
                    "E_UNAUTHENTICATED" -> nav.backTo({ it is Page.Code }) { (it as Page.Code).copy(wrongBackupCode = true) }
                    else -> now.update {
                        key.copy(
                            adding = false,
                            problem = when (failure.code) {
                                "E_KEY_LENGTH" -> KeyProblem.TooShort
                                "E_RECOVERY_KEY" -> KeyProblem.WrongKey(emptyList())
                                "E_FORBIDDEN" -> KeyProblem.TooManyDevices
                                "E_RATE_LIMITED" -> KeyProblem.TooManyTries(failure.seconds)
                                else -> KeyProblem.ConnectionDropped
                            },
                            mayHaveArrived = key.mayHaveArrived || isDropped(failure.code),
                        )
                    }
                }
            }
        }
    }
}
