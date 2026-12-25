// area: the running client: the store and its key, the state the screens read
package chat.dilla.m0.client

import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.withContext
import uniffi.m0_core_ffi.IdentityState
import java.io.File

/**
 * One account on one server, on this phone. `data` is this client's own folder. Nothing is opened or checked yet: a server
 * without TLS is refused at the first request, with E_INSECURE.
 */
class DillaClient internal constructor(data: File, keys: KeyStore, private val http: Http, private val clock: Clock) {
    @Suppress("UNUSED_PARAMETER") // `socket` is for `connect`, in part two.
    constructor(
        server: String,
        data: File,
        keys: KeyStore,
        socket: suspend (String) -> GatewaySocket,
        /** For a test server on this very computer. */
        allowLoopback: Boolean = false,
        /**
         * One that goes on while the phone sleeps, or a sign-in that took too long is told as a wrong password. Java's stands
         * still in Android's deep sleep: an app hands in `SystemClock.elapsedRealtimeNanos`.
         */
        clock: Clock = Clock(System::nanoTime),
    ) : this(data, keys, Http(server, allowLoopback), clock)

    internal val core = CoreDispatcher(data, keys)
    private val busy = Mutex()

    /**
     * Adds this phone to the account. A phone that has one takes no credentials, so none is ever taken for checked:
     * E_OTHER_ACCOUNT for another name, E_SIGNIN_UNFINISHED when `resumeSignIn` is what is left, else E_ALREADY_SIGNED_IN.
     */
    suspend fun signIn(user: String, password: String, code: String, recoveryKey: String) = alone {
        val closed = core.closed
        val name = SignIn.handle(user)
        refuseIfSignedIn(name)
        if (!SignIn.looksLikeAKey(recoveryKey)) throw DillaError("E_RECOVERY_KEY_FORM")
        val signIn = SignIn(http, clock)
        val assertion = signIn.prove(name, password, code)
        refuseIfSignedIn(name) // Another client on the same folder may have been faster.
        try {
            core.erase() // An enrolment that never got its identity is of no use: its assertion is spent.
            core.open(closed)
            signIn.enrol(core, assertion, name, recoveryKey)
            signIn.settle(core)
        } catch (e: Throwable) {
            withContext(NonCancellable) { cleanUp(e) }
            throw e
        }
    }

    private suspend fun refuseIfSignedIn(name: String) {
        val me = identity() ?: return
        if (me.username != name) throw DillaError("E_OTHER_ACCOUNT")
        throw DillaError(if (SignIn.finished(core)) "E_ALREADY_SIGNED_IN" else "E_SIGNIN_UNFINISHED")
    }

    /**
     * What the ceremony leaves behind when it fails: nothing, unless an identity was stored that may be on the server's list.
     * Only here does something the server said lead to an erase, as on the desktop (signin.rs, `after_complete`).
     */
    private suspend fun cleanUp(after: Throwable) = try {
        val me = identity()
        if (me == null || !me.listPublished && after in SignIn.LOST) core.erase()
        Unit
    } catch (_: DillaError) {
        // The first failure is the one to tell. An erase cut short is finished at the next open.
    }

    /**
     * Goes on with an enrolment that was cut short after its identity was stored. The device's key is what the server checks:
     * nobody is asked for a password, and none is taken. Whatever the server answers, the identity stays: it may be listed.
     */
    suspend fun resumeSignIn() = alone {
        identity() ?: throw DillaError("E_NOT_SIGNED_IN")
        if (SignIn.finished(core)) throw DillaError("E_ALREADY_SIGNED_IN")
        SignIn(http, clock).settle(core)
    }

    /** A new session in place of the stored one, shown by the device's key. */
    suspend fun renewSession() = alone {
        identity() ?: throw DillaError("E_NOT_SIGNED_IN")
        SignIn(http, clock).settle(core, purpose = 1)
    }

    /**
     * Erases this phone's store. It asks the server nothing, so the account goes on listing the device until somebody removes
     * it there. This is the way out for a phone whose key was lost, whose sign-in cannot be finished, or whose device was
     * removed.
     */
    suspend fun startOver() = alone { withContext(NonCancellable) { core.erase() } }

    /**
     * Closes the store. A sign-in that is under way ends with E_CORE_SHUT, and leaves the store closed however it ends. The next
     * call opens it again.
     */
    suspend fun disconnect() = withContext(NonCancellable) { core.shut() }

    /** One at a time of all that changes who this phone is. */
    private suspend fun alone(body: suspend () -> Unit) {
        if (!busy.tryLock()) throw DillaError("E_SIGNING_IN")
        val closed = core.closed
        try {
            body()
        } finally {
            // To look at what is left it may have been opened again.
            if (core.closed != closed) withContext(NonCancellable) { core.shut() }
            busy.unlock()
        }
    }

    /** Who the store belongs to. A phone without a store gets none made for the question. */
    private suspend fun identity(): IdentityState? {
        if (!core.exists()) return null
        core.open()
        return core.run { it.identity() }.takeIf { it.phase == 2uL && it.userId != null }
    }
}
