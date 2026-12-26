// area: sign in with a password and a code, add the phone as a device
package chat.dilla.m0.client

import uniffi.m0_core_ffi.IdentityState

/**
 * Adds this phone to an account (protocol/02 § Device sessions, protocol/09 § Auth ceremonies, protocol/03 § Recovery):
 *
 * 1. `prove`: password and code become an assertion. Nothing is stored yet.
 * 2. `enrol`: the assertion registers a new device, whose pending session may read the account's sealed backup. The recovery
 *    key opens it, and the core signs a device list that names this phone. From here on the store holds an identity.
 * 3. `settle`: the list is published, an enrolled session replaces the pending one, the server's key is pinned, and the sealed
 *    state goes up. Each step is skipped when it was done before, so a phone cut short goes on from its store.
 */
internal class SignIn(private val http: Http, private val clock: Clock) {
    // 1

    /** An assertion that owes nothing more: it is good for one registration, for five minutes. */
    class Assertion(val value: String, val since: Long)

    suspend fun prove(user: String, password: String, code: String): Assertion {
        val since = clock.nanos()
        val login = credential("E_LOGIN_FAILED") {
            post("/v1/auth/password/login", Cbor.of(Cbor.Text(user), Cbor.Text(password)))
        }.items(2)
        return when (login[1].uint()) {
            0uL -> Assertion(login[0].text(), since)
            1uL -> credential("E_CODE_FAILED") { post("/v1/auth/totp/verify", Cbor.of(login[0], Cbor.Text(code))) }
                .let { Assertion(it.items(1)[0].text(), since) }
            else -> throw DillaError("E_PASSKEY_REQUIRED")
        }
    }

    /** A refused password or code, under a code of its own: the server's is the same for both. */
    private suspend fun credential(code: String, ask: suspend () -> Cbor): Cbor = try {
        ask()
    } catch (e: DillaError) {
        throw if (e.status in 400..499 && e.status != 429) DillaError(code, e.status) else e
    }

    // 2

    suspend fun enrol(core: CoreDispatcher, assertion: Assertion, user: String, recoveryKey: String) {
        val instance = instance()
        val device = Cbor.decode(core.run { it.enrolBegin(instance.id) }).items(2)[0].bytes(16)
        val nonce = challenge(device)
        val body = core.run { it.enrolSessionSign(nonce, assertion.value.toByteArray()) }
        val late = clock.nanos() - assertion.since >= FIVE_MINUTES
        val session = try {
            open(device, body)
        } catch (e: DillaError) {
            throw when (e.status) {
                403 -> DillaError("E_DEVICE_CAP", 403)
                401 -> DillaError(if (late) "E_SIGNIN_EXPIRED" else "E_LOGIN_FAILED", 401)
                else -> e
            }
        }
        if (session.scope != Scope.PENDING) throw DillaError("E_SESSION_SCOPE")
        core.run {
            it.sessionStore(session.token, session.expires, session.idleExpires)
            it.enrolRegistered(session.user)
        }

        val root = backup(0, session.token) ?: throw DillaError("E_NO_BACKUP")
        val state = backup(1, session.token) ?: ByteArray(0)
        val list = deviceList(session.user, session.token) ?: throw DillaError("E_NO_BACKUP")
        val now = (System.currentTimeMillis() / 1000).toULong()
        val signed = core.run { it.enrolComplete(recoveryKey, root, state, list, user, now) }
        // A list another device signed and never published comes before this phone's own, which stands on it. If this fails, so
        // does the publication in `settle`, and that one decides.
        val interrupted = Cbor.decode(signed).items(3)[2] as? Cbor.Bytes ?: return
        try {
            publish(interrupted.value, session.user, session.token)
        } catch (_: DillaError) {
        }
    }

    /** One sealed object of the account, or null when the server holds none. */
    private suspend fun backup(kind: Int, token: String): ByteArray? {
        val answer = http.call("GET", "/v1/backups/$kind/0", token = token, ok = setOf(200, 404))
        return if (answer.status == 404) null else Cbor.decode(answer.body).items(2)[0].bytes()
    }

    /**
     * The account's newest device list in the form of a publication, or null. The core takes these four elements only; the
     * server's answer goes on after them.
     */
    private suspend fun deviceList(user: ByteArray, token: String): ByteArray? {
        val answer = http.call("GET", "/v1/users/${user.hex()}/device-list", token = token, ok = setOf(200, 404))
        return if (answer.status == 404) null else Cbor.Items(Cbor.decode(answer.body).items(4).take(4)).encoded
    }

    private suspend fun publish(list: ByteArray, user: ByteArray, token: String) {
        http.call("PUT", "/v1/users/${user.hex()}/device-list", list, token)
    }

    // 3

    /** Ends with a new enrolled session in the store. `purpose` is what it is asked for: 0 a session, 1 a renewal. */
    suspend fun settle(core: CoreDispatcher, purpose: Int = 0) {
        val me = core.run { it.identity() }
        if (!me.listPublished) publishOwn(core, me)
        val token = establish(core, purpose, setOf(Scope.ENROLLED))

        val instance = instance()
        core.run { it.instanceSignerKeyPin(instance.id, instance.signer) }
        val sealed = Cbor.decode(core.run { it.sealedObjects() }).items(3)
        if (sealed[2].uint() != 0uL) return
        try {
            http.call("PUT", "/v1/backups/1/0", Cbor.of(sealed[1]).encoded, token)
        } catch (e: DillaError) {
            // An operator took the account's second factor: no backup goes up before it has one again. The device is one of
            // the account's all the same, and the next settle uploads it.
            if (e == DillaError(Origin.INSTANCE, "E_FACTOR_REQUIRED") && e.status == 403) return
            throw e
        }
        core.run { it.stateSealedUploaded() }
    }

    /**
     * Publishes the list that names this phone. The answer to an earlier try may have been lost, so a conflict is a race with
     * another device only when the server's list is not this very one.
     */
    private suspend fun publishOwn(core: CoreDispatcher, me: IdentityState) {
        val user = me.userId ?: throw DillaError("E_NOT_SIGNED_IN")
        val list = core.run { it.deviceListBody() }
        suspend fun publishedWith(token: String): Boolean = try {
            publish(list, user, token)
            true
        } catch (e: DillaError) {
            when (e.status) {
                401 -> false
                409 -> {
                    val served = deviceList(user, token) ?: throw RACED
                    if (!served.contentEquals(list) && !adopt(core, me, served, version(list), token)) throw RACED
                    true
                }
                else -> throw e
            }
        }
        // The session may be gone while the device still stands: the server is asked once more, with the device's key.
        val stored = core.run { it.session()?.run { token.reveal().also { destroy() } } }
        if (stored == null || !publishedWith(stored)) {
            val token = try {
                establish(core, 0, setOf(Scope.PENDING, Scope.ENROLLED))
            } catch (e: DillaError) {
                throw if (e == REVOKED) evicted() else e
            }
            if (!publishedWith(token)) throw evicted()
        }
        core.run {
            if (!it.identity().listPublished) it.deviceListPublished()
            it.sessionClear() // It reaches nothing more: the next session is an enrolled one.
        }
    }

    /**
     * Takes a list over that is as new as the phone's own or newer, when it names the phone: the server had its list, and another
     * device has added one since. The core checks every list on the way there. False: the phone's own can never be published.
     */
    private suspend fun adopt(core: CoreDispatcher, me: IdentityState, served: ByteArray, own: ULong, token: String): Boolean {
        if (version(served) < own || !names(served, me.deviceId)) return false
        val lists = DeviceLists.read(http, token, Id(me.userId ?: return false), own)
        val (_, listed) = Cbor.decode(core.run { it.ownDeviceListUpdate(lists.since(own)) }).items(2)
        return listed.uint() != 0uL
    }

    /** Asked before the core, which keeps what it is given. A list that cannot be read names nobody. */
    private fun names(served: ByteArray, device: ByteArray?) = try {
        val devices = Cbor.decode(Cbor.decode(served).items(4)[1].bytes()).items(6)[4].items()
        devices.any { it.items(5)[0].bytes().contentEquals(device) && it.items()[4] == Cbor.Null }
    } catch (_: DillaError) {
        false
    }

    /** A session that reaches everything, for a phone that is signed in. */
    suspend fun session(core: CoreDispatcher): String = establish(core, 0, setOf(Scope.ENROLLED))

    /**
     * A session for the device in the store, shown by its key alone, and stored. A refusal is tried once more, because the
     * challenge may have run out on the way. Refused twice, the device is no longer one of the account's.
     */
    private suspend fun establish(core: CoreDispatcher, purpose: Int, accept: Set<Scope>): String {
        val device = core.run { it.identity() }.deviceId ?: throw DillaError("E_NOT_SIGNED_IN")
        repeat(2) {
            val nonce = challenge(device)
            val body = core.run { it.sessionSign(nonce, purpose.toUByte()) }
            val session = try {
                open(device, body)
            } catch (e: DillaError) {
                if (e.status != 401) throw e
                null
            }
            if (session != null) {
                if (session.scope !in accept) throw DillaError("E_SESSION_SCOPE")
                core.run { it.sessionStore(session.token, session.expires, session.idleExpires) }
                return session.token
            }
        }
        core.run { it.sessionClear() }
        throw REVOKED
    }

    // The server's answers

    private enum class Scope { ENROLLED, PENDING, PROVISIONAL }

    private class Session(val token: String, val scope: Scope, val user: ByteArray, val expires: ULong, val idleExpires: ULong)

    /** The server's id, the key it signs membership changes with, and the version of its rules. */
    class Instance(val id: ByteArray, val signer: ByteArray, val policy: ULong)

    private suspend fun challenge(device: ByteArray): ByteArray =
        post("/v1/devices/${device.hex()}/sessions/challenge", Cbor.of()).items(2)[0].bytes(32)

    /** `body` is the core's: the nonce, and the device key's signature over it. */
    private suspend fun open(device: ByteArray, body: ByteArray): Session {
        val parts = Cbor.decode(http.call("POST", "/v1/devices/${device.hex()}/sessions", body).body).items(7)
        val scope = Scope.entries.firstOrNull { it.ordinal.toULong() == parts[1].uint() }
        if (scope == null || !parts[3].bytes(16).contentEquals(device)) throw DillaError("E_DECODE")
        // Of any other form it is no token (protocol/02 § Device sessions, item 3), and the core would keep it.
        val token = parts[0].text().takeIf(TOKEN::matches) ?: throw DillaError("E_DECODE")
        return Session(token, scope, parts[2].bytes(16), parts[4].uint(), parts[5].uint())
    }

    suspend fun instance(): Instance {
        val document = Cbor.decode(http.call("GET", "/v1/instance").body).items(11)
        return Instance(document[3].bytes(16), document[10].bytes(32), document[8].uint())
    }

    private suspend fun post(path: String, body: Cbor) = Cbor.decode(http.call("POST", path, body.encoded).body)

    companion object {
        /** Another device changed the list first, or the server knows this one no more: this phone's list never comes up. */
        val LOST = setOf(DillaError("E_LIST_RACE"), DillaError("E_SIGNIN_EVICTED"))
        private val REVOKED get() = DillaError("E_REVOKED", 401)
        private fun evicted() = DillaError("E_SIGNIN_EVICTED", onlyStartOverHelps = true)
        private val RACED get() = DillaError("E_LIST_RACE", onlyStartOverHelps = true)
        private fun version(list: ByteArray) = Cbor.decode(list).items(4)[0].uint()

        /** 32 bytes as base64url. */
        private val TOKEN = Regex("[A-Za-z0-9_-]{43}")
        private const val FIVE_MINUTES = 300_000_000_000

        /**
         * The name as the server keeps it (internal/auth/handle.go): full-width characters and capitals folded. A name with
         * anything else but ASCII in it is no account's, and stays as it is.
         */
        fun handle(typed: String) = typed.map { if (it in '\uff01'..'\uff5e') it - 0xfee0 else it }
            .joinToString("") { (if (it in 'A'..'Z') it + 0x20 else it).toString() }

        /**
         * Whether the key has the form of one. It is asked first: a mistyped key should cost no code and no device. Only the
         * form is known here, and the core asks for it again.
         */
        fun looksLikeAKey(typed: String): Boolean {
            val key = typed.uppercase().filterNot { it in " \t\r\n-\u2013\u2014" }
            // Crockford's 32 characters, and the three people write for 1 and 0. Of the last one only the first bit counts.
            return key.length == 52 && key.all { it in "0123456789ABCDEFGHJKMNPQRSTVWXYZILO" } && key.last() in "0OG"
        }

        /** Whether every step of `settle` was done once. */
        suspend fun finished(core: CoreDispatcher): Boolean {
            val (listed, sealed) = core.run { it.identity().listPublished to it.sealedObjects() }
            return listed && Cbor.decode(sealed).items(3)[2].uint() != 0uL
        }
    }
}
