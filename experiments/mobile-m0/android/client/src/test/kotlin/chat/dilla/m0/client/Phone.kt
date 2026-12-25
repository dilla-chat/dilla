package chat.dilla.m0.client

import okhttp3.Request
import uniffi.m0_core_ffi.IdentityState
import uniffi.m0_core_ffi.M0Core
import java.io.File
import java.nio.file.Files
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList

/** A phone with an empty store, in a folder of its own. */
internal class Phone(private val server: String, private val world: World? = null, val keys: MemoryKeys = MemoryKeys()) {
    val wire = Wire()
    val data: File = Files.createTempDirectory("m0-phone").toFile()
    val store = File(data, "store.db")
    val erasing = File(data, "store.db.erasing")
    private val id = File(data, "store.db.id")

    /** The clock of the phone. */
    @Volatile var now = 0L
    var client = started()

    /** The test's own requests, which are not among those the client sent. */
    val http = Http(server, true)

    /** The app started again on the same store. The one before is gone, and its lock with it. */
    suspend fun restart() {
        client.disconnect()
        client = started()
    }

    fun started(server: String = this.server, keys: KeyStore = this.keys) = DillaClient(data, keys, Http(server, true, exchange = wire::exchange), { now })

    /** Nothing of an account: no key, no store, and no erase left to finish. */
    val isNew get() = keys.isEmpty && !store.exists() && !erasing.exists() && !id.exists()

    /** The default is what is right, and the account's next code. */
    suspend fun signIn(
        user: String = secret("username"), password: String = secret("password"), code: String? = null, key: String = secret("recovery_key"),
    ) = client.signIn(user, password, code ?: checkNotNull(world).code(), key)

    private fun secret(name: String) = world?.secret(name) ?: if (name == "recovery_key") "0".repeat(52) else name

    suspend fun <T> core(body: (M0Core) -> T): T {
        client.core.open()
        return client.core.run(body)
    }

    suspend fun me(): IdentityState = core { it.identity() }
    suspend fun token(): String = checkNotNull(core { it.session() }).token.reveal()

    /** How often the instance's newest list of the account names this device. */
    suspend fun timesListed(): Int {
        val me = me()
        val head = http.call("GET", "/v1/users/${me.userId!!.hex()}/device-list", token = token())
        val devices = Cbor.decode(Cbor.decode(head.body).items(4)[1].bytes()).items(6)[4].items()
        return devices.count { it.items(5)[0].bytes(16).contentEquals(me.deviceId) }
    }
}

/** Compared here, so that a failing test prints no id and no name. */
internal fun IdentityState.isSameAs(other: IdentityState) = phase == other.phase && username == other.username &&
    listPublished == other.listPublished && userId.contentEquals(other.userId) && deviceId.contentEquals(other.deviceId)

internal class MemoryKeys : KeyStore {
    private val all = ConcurrentHashMap<String, ByteArray>()
    val isEmpty get() = all.isEmpty()
    fun forget() = all.clear()
    override fun load(name: String) = all[name]?.clone()
    override fun save(name: String, value: ByteArray) { all[name] = value.clone() }
    override fun remove(name: String) { all.remove(name) }
}

/** What the client sent, as "METHOD /path", and what is to go wrong with it. */
internal class Wire {
    sealed class Fault {
        /** The server does it, and its answer never comes. */
        data object AnswerLost : Fault()

        /** The server never hears of it, and this comes back. */
        class Answered(val status: Int, val body: ByteArray) : Fault()

        /** The server does it, and says something else about it. */
        class Changed(val change: (List<Cbor>) -> List<Cbor>) : Fault()
    }

    class Hook(val request: String, val body: suspend () -> Unit)

    private val real = exchangeOver(instanceClient())
    val seen = CopyOnWriteArrayList<String>()

    /** Each is for the next request that starts or ends with its text, and once. */
    val faults = CopyOnWriteArrayList<Pair<String, Fault>>()

    /** Runs before the first request that starts or ends with its text goes out. */
    @Volatile var during: Hook? = null

    /** While set, no request reaches the server, and each is answered with this. */
    @Volatile var hostile: Fault.Answered? = null

    suspend fun exchange(request: Request, limits: Limits): Answer {
        val line = "${request.method} ${request.url.encodedPath}"
        fun fits(text: String) = line.startsWith(text) || line.endsWith(text)
        seen.add(line)
        hostile?.let { return Answer(it.status, it.body) }
        during?.takeIf { fits(it.request) }?.let {
            during = null
            it.body()
        }
        val fault = faults.firstOrNull { fits(it.first) }?.also(faults::remove)?.second
        if (fault is Fault.Answered) return Answer(fault.status, fault.body)
        val answer = real(request, limits)
        if (fault == Fault.AnswerLost) throw DillaError("E_NETWORK")
        if (fault is Fault.Changed) return Answer(answer.status, Cbor.Items(fault.change(Cbor.decode(answer.body).items())).encoded)
        return answer
    }

    companion object {
        fun refused(status: Int, code: String = "E_TEST") =
            Fault.Answered(status, Cbor.of(Cbor.Text(code), Cbor.Text("detail"), Cbor.Null).encoded)
    }
}

internal const val PUT_LIST = "PUT /v1/users/"
internal const val PUT_STATE = "PUT /v1/backups/1/0"
