// area: the running client: the store and its key, the state the screens read
package chat.dilla.m0.client

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import uniffi.m0_core_ffi.IdentityState
import uniffi.m0_core_ffi.M0Core
import uniffi.m0_core_ffi.TimelineRow
import java.io.File

/**
 * One account on one server, on this phone. `data` is this client's own folder. Nothing is opened or checked yet: a server
 * without TLS is refused at the first request, with E_INSECURE.
 */
class DillaClient internal constructor(
    data: File,
    keys: KeyStore,
    private val http: Http,
    private val clock: Clock,
    private val socket: suspend (String) -> GatewaySocket,
    private val patience: Patience = Patience(),
    private val rows: Int = 256,
) {
    constructor(
        server: String,
        data: File,
        keys: KeyStore,
        socket: suspend (String) -> GatewaySocket = { openSocket(it) },
        /** For a test server on this very computer. */
        allowLoopback: Boolean = false,
        /**
         * One that goes on while the phone sleeps, or a sign-in that took too long is told as a wrong password. Java's stands
         * still in Android's deep sleep: an app hands in `SystemClock.elapsedRealtimeNanos`.
         */
        clock: Clock = Clock(System::nanoTime),
    ) : this(data, keys, Http(server, allowLoopback), clock, socket)

    internal val core = CoreDispatcher(data, keys)

    /** Held while who this phone is may change. */
    private val busy = Mutex()

    /** Held while `link` changes. After `busy`, where both are needed. */
    private val door = Mutex()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    /** `online` is told once: when every group was caught up, or why that never came to be. */
    private class Link(val job: Job, val online: CompletableDeferred<Unit>)

    @Volatile private var link: Link? = null

    /** There while a connection is. */
    @Volatile private var engine: SyncEngine? = null
    private val unread = Unread()
    private val outcomes = Outcomes()
    internal val seats = Seats()

    /** How often `disconnect` was called. */
    @Volatile private var ends = 0

    // Who this phone is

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
        if (identity() == null || after in SignIn.LOST) core.erase()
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
     * Ends the connection and erases this phone's store. It asks the server nothing, so the account goes on listing the device
     * until somebody removes it there. This is the way out for a phone whose key was lost, whose sign-in cannot be finished, or
     * whose device was removed.
     */
    suspend fun startOver() = alone {
        withContext(NonCancellable) {
            door.withLock { hangUp() }
            core.erase()
            unread.clear()
            seats.clear()
        }
    }

    /** One at a time of all that changes who this phone is. */
    private suspend fun alone(body: suspend () -> Unit) {
        if (!busy.tryLock()) throw DillaError("E_SIGNING_IN")
        val closed = core.closed
        try {
            body()
        } finally {
            // To look at what is left it may have been opened again. `connect` waits for `busy`, so it is never its store.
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

    // Connected

    /**
     * Connects, joins every channel's group, and catches every group up. Then the store follows the server until `disconnect`: a
     * connection that ends is made again, after a wait that grows. The first one is not tried twice: what is wrong with it is
     * thrown. A sign-in under way is waited for.
     */
    suspend fun connect() {
        val before = ends
        val linked = busy.withLock {
            door.withLock {
                if (ends != before) throw CoreDispatcher.SHUT // While this waited for a sign-in to end.
                link?.takeIf { it.job.isActive } ?: run {
                    identity() ?: throw DillaError("E_NOT_SIGNED_IN")
                    if (!SignIn.finished(core)) throw DillaError("E_SIGNIN_UNFINISHED")
                    val online = CompletableDeferred<Unit>()
                    Link(scope.launch { stayConnected(online) }, online).also {
                        link = it
                        it.job.invokeOnCompletion { online.completeExceptionally(CoreDispatcher.SHUT); outcomes.end(DillaError("E_QUEUED")) }
                    }
                }
            }
        }
        linked.online.await()
    }

    private suspend fun stayConnected(online: CompletableDeferred<Unit>) {
        var failures = 0
        while (true) {
            val began = clock.nanos()
            val why = try {
                live { online.complete(Unit) }
                DillaError("E_CLOSED")
            } catch (e: CancellationException) {
                throw e
            } catch (e: DillaError) {
                e
            } catch (_: Exception) {
                DillaError("E_UNEXPECTED") // Its text might name something.
            }
            if (!online.isCompleted || why in FINAL) return Unit.also { online.completeExceptionally(why) }
            // Not at the first sign of life: a server that takes everybody in and drops them again is not asked twice a second.
            if (clock.nanos() - began > 30_000_000_000) failures = 0
            delay(maxOf(patience.again(failures++), Patience.asked(why.retryAfterMs)))
        }
    }

    /** One connection, from its opening until it ends. */
    private suspend fun live(online: () -> Unit) {
        val signIn = SignIn(http, clock)
        val instance = signIn.instance()
        val stored = core.run { it.session()?.run { token.reveal().also { destroy() } } }
        var token = stored ?: signIn.session(core)
        val feeds = core.run { it.groups() }.filter { it.hasFeed }.map { Id(it.groupId) }
        val connection = try {
            open(instance, token)
        } catch (e: DillaError) {
            if (e !in REFUSED || stored == null) throw if (e in REFUSED) DillaError("E_SESSION_REFUSED") else e
            // It ran out, or was ended. The device's key gets another, unless the device is one of the account's no more.
            token = signIn.session(core)
            try { open(instance, token) } catch (e: DillaError) { throw if (e in REFUSED) DillaError("E_SESSION_REFUSED") else e }
        }
        feeds.forEach(unread::mark) // Now there is somebody to ask.
        val engine = SyncEngine(core, connection, Trust(core, http, token), instance, unread, outcomes, seats, patience, rows, http.address.isHttps)
        try {
            engine.run({ this.engine = engine }, online)
        } finally {
            withContext(NonCancellable) {
                connection.shut()
                engine.leave()
            }
            this.engine = null
        }
    }

    private suspend fun open(instance: SignIn.Instance, token: String): Connection {
        val me = core.run { it.identity() }.instanceId ?: throw DillaError("E_NOT_SIGNED_IN")
        if (!instance.id.contentEquals(me)) throw DillaError("E_OTHER_INSTANCE")
        return Connection.open(socket(http.gateway), me, token, patience, unread)
    }

    /**
     * Ends the connection, tells the server how far this phone has read, and closes the store: what is being written is finished
     * first. A sign-in that is under way ends with E_CORE_SHUT, and leaves the store closed however it ends. The next call opens
     * it again.
     */
    suspend fun disconnect() = withContext(NonCancellable) {
        door.withLock {
            ends++
            hangUp()
            core.shut()
        }
    }

    private suspend fun hangUp() {
        engine?.let { withTimeoutOrNull(2000) { it.saveCursors() } }
        link?.job?.cancelAndJoin()
        link = null
    }

    // What there is to see

    /** For the calls (Calls.kt). */
    internal fun online(): SyncEngine = engine ?: throw OFFLINE

    /** The servers of the account, and their text channels. */
    suspend fun servers(): List<ServerRow> = (engine ?: throw OFFLINE).servers()

    /**
     * Sends a text, and returns when the server has it. It waits in the store until then, and longer than a connection: E_QUEUED
     * says that `disconnect` came first, and that it goes out after the next `connect`. E_NOT_SENT_… says that it was refused.
     */
    suspend fun send(text: String, channel: ByteArray) {
        val job = link?.job?.takeIf { it.isActive } ?: throw OFFLINE
        val row = core.run { it.groups() }.firstOrNull { it.kind == 0uL && it.state == ACTIVE && it.targetId.contentEquals(channel) }
        val group = Id(row?.groupId ?: throw DillaError("E_NO_GROUP"))
        val request = Cbor.of(Cbor.Uint(0u), Cbor.Null, Cbor.Text(text), Cbor.of(), Cbor.Null).encoded
        suspend fun prepare() = core.run { it.sendPrepare(group.bytes, request, Trust.now()) }
        val prepared = try {
            prepare()
        } catch (e: DillaError) {
            if (e !in Trust.VERDICTS) throw e
            (engine ?: throw OFFLINE).judge()
            prepare()
        }
        val done = outcomes.expect(group, Id(Cbor.decode(prepared).items(1)[0].bytes(16)))
        try {
            engine?.push(group)
            outcomes.settle(group, core.outbox(group)) // It may have gone before anybody waited for it.
        } catch (e: DillaError) {
            if (e != CoreDispatcher.SHUT) throw e
        }
        if (!job.isActive && !done.isCompleted) throw DillaError("E_QUEUED")
        done.await()
    }

    /** Fetches what this phone lacks of a group, with what moderators removed, and answers its newest messages. */
    suspend fun bringUpToDate(group: ByteArray): List<TimelineRow> {
        (engine ?: throw OFFLINE).bringUpToDate(Id(group))
        return timeline(group)
    }

    /**
     * Up to 200 messages before `before`, the oldest first, from the store: also without a connection. E_REMOVALS_UNREAD: the
     * group is not to be shown, since a moderator may have removed something and the phone has not read what. That is so from the
     * moment a connection stands until the feed was read, and stays so when the connection ends before that.
     *
     * After a new start, nobody could be asked until the first connection stands. Then this answers what the store has, and a
     * message that was removed meanwhile is among it. The desktop is stricter: it shows nothing of a community until it has
     * read every feed once.
     */
    suspend fun timeline(group: ByteArray, before: ULong = 0u): List<TimelineRow> =
        unread.show(Id(group)) { stored { it.timeline(group, before, 200u) } }

    /** The groups of the channels this phone is in, from the store. */
    suspend fun groups(): List<ByteArray> = stored { it.groups() }.filter { it.kind == 0uL }.map { it.groupId }

    private suspend fun <T> stored(body: (M0Core) -> T): T {
        identity() ?: throw DillaError("E_NOT_SIGNED_IN")
        return core.run(body)
    }

    private companion object {
        val OFFLINE get() = DillaError("E_OFFLINE")

        /** The gateway does not take the session. */
        val REFUSED = listOf("E_UNAUTHENTICATED", "E_CLOSED_4003", "E_CLOSED_4004").map { DillaError(Origin.INSTANCE, it) }.toSet()

        /** Trying again would change nothing. */
        val FINAL = listOf("E_REVOKED", "E_SESSION_SCOPE", "E_SESSION_REFUSED", "E_OTHER_INSTANCE", "E_VERSION").map(::DillaError).toSet() +
            listOf("E_CLOSED_4006", "E_UPGRADE_REQUIRED", "E_VERSION").map { DillaError(Origin.INSTANCE, it) } + CoreDispatcher.SHUT
    }
}
