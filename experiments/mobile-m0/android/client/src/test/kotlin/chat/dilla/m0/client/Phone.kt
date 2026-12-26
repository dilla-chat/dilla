package chat.dilla.m0.client

import okhttp3.Request
import uniffi.m0_core_ffi.IdentityState
import uniffi.m0_core_ffi.M0Core
import java.io.File
import java.nio.file.Files
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.CopyOnWriteArrayList

/** A phone with an empty store, in a folder of its own. */
internal class Phone(private val server: String, private val world: World? = null, val keys: MemoryKeys = MemoryKeys()) {
    val wire = Wire()

    /** What becomes of the phone's connections to the gateway. */
    val script = Script()
    val data: File = Files.createTempDirectory("m0-phone").toFile()
    val store = File(data, "store.db")
    val erasing = File(data, "store.db.erasing")
    private val id = File(data, "store.db.id")

    /** The clock of the phone. */
    @Volatile var now = 0L

    /** How many messages it asks for at a time. */
    var rows = 256
    var client = started()

    /** The test's own requests, which are not among those the client sent. */
    val http = Http(server, true)

    /** The app started again on the same store. The one before is gone, and its lock with it. */
    suspend fun restart() {
        client.disconnect()
        client = started()
    }

    fun started(server: String = this.server, keys: KeyStore = this.keys) = 
        DillaClient(data, keys, Http(server, true, exchange = wire::exchange), { now }, script::open, script.patience, rows)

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

/**
 * The phone's connections go to the real server, and a test decides what arrives. Whatever it does with a frame, it does it
 * between the server and the client.
 */
internal class Script {
    var patience = Patience(first = 50)

    /** The requests that went out, as "METHOD route", with the time of each. */
    val asked = CopyOnWriteArrayList<String>()
    val opened = CopyOnWriteArrayList<Long>()

    /** What becomes of a frame of the server's. `route` is the request it answers. None: it is lost. */
    @Volatile var incoming: suspend (Frame, route: String?) -> List<Frame> = { frame, _ -> listOf(frame) }

    /** Runs before a request goes out. False: it does not, unless it is let go later. */
    @Volatile var outgoing: suspend (String) -> Boolean = { true }

    /** Status and code for the next messages, which never get to the server. */
    val refusals = ConcurrentLinkedQueue<Pair<Int, String>>()

    /** Groups that are in the phone's store only. The server is made to say that there is nothing new in them. */
    val ownGroups = CopyOnWriteArrayList<String>()

    /** The socket in use. */
    @Volatile private var current: Cut? = null

    /** So many connections cannot be opened. */
    @Volatile var unreachable = 0

    suspend fun open(url: String): GatewaySocket {
        opened.add(System.nanoTime())
        if (unreachable-- > 0) throw DillaError("E_NETWORK")
        return Cut(openSocket(url)).also { current = it }
    }

    /** What was kept from going out goes out now. */
    suspend fun letGo() = checkNotNull(current).run { kept.forEach { real.send(it) }; kept.clear() }

    /** The network goes away. */
    suspend fun cut() = end(DillaError("E_NETWORK"))
    suspend fun end(why: DillaError) = checkNotNull(current).run { gone = why; real.shut() }

    /** A request the client knows nothing of. It passes over the answer. */
    suspend fun ask(method: String, route: String) =
        checkNotNull(current).real.send(Frame(Frame.REQUEST, null, listOf(OWN, Cbor.Text(method), Cbor.Text(route), Cbor.Bytes(ByteArray(0)), Cbor.Null)).encoded)

    /** The server says something, and in the order of what it said before. */
    fun say(frame: Frame) = checkNotNull(current).said.add(frame)

    /** `frame` with another answer in it. */
    fun answer(frame: Frame, status: Int, body: Cbor) = Frame(frame.op, null, listOf(frame.payload[0], Cbor.Uint(status.toULong()), Cbor.Bytes(body.encoded)))
    fun refusal(frame: Frame, status: Int, code: String = "E_TEST") = answer(frame, status, Cbor.of(Cbor.Text(code), Cbor.Text(""), Cbor.Null))

    companion object {
        /** The id of the test's own requests. */
        val OWN = Cbor.Uint(1uL shl 40)
    }

    private inner class Cut(val real: GatewaySocket) : GatewaySocket {
        private val routes = ConcurrentHashMap<ULong, String>()
        private val refused = ConcurrentHashMap<ULong, List<Cbor>>()
        private val ready = ArrayDeque<Frame>()
        val said = CopyOnWriteArrayList<Frame>()
        val kept = CopyOnWriteArrayList<ByteArray>()
        @Volatile var gone: DillaError? = null

        override suspend fun send(frame: ByteArray) {
            gone?.let { throw it }
            val it = Frame.decode(frame)
            if (it.op == Frame.REQUEST) {
                val route = "${it.payload[1].text()} ${it.payload[2].text()}"
                asked.add(route)
                routes[it.payload[0].uint()] = route
                if (!outgoing(route)) { kept.add(frame); return }
            }
            val refusal = if (it.op == Frame.REQUEST && routes[it.payload[0].uint()]!!.endsWith("/message")) refusals.poll() else null
            if (refusal == null) return real.send(frame)
            // It asks something harmless in its place, and gets the refusal for an answer.
            val (status, code) = refusal
            refused[it.payload[0].uint()] = listOf(Cbor.Uint(status.toULong()), Cbor.Bytes(Cbor.of(Cbor.Text(code), Cbor.Text(""), Cbor.Null).encoded))
            real.send(Frame(it.op, null, listOf(it.payload[0], Cbor.Text("GET"), Cbor.Text("/v1/communities"), Cbor.Bytes(ByteArray(0)), Cbor.Null)).encoded)
        }

        override suspend fun receive(): ByteArray {
            while (true) {
                ready.removeFirstOrNull()?.let { return it.encoded }
                var frame = Frame.decode(try { real.receive() } catch (e: DillaError) { throw gone ?: e })
                if (frame.op == Frame.RESPONSE) refused.remove(frame.payload[0].uint())?.let { frame = Frame(frame.op, null, listOf(frame.payload[0]) + it) }
                val route = if (frame.op == Frame.RESPONSE) routes[frame.payload[0].uint()] else null
                if (route != null && ownGroups.any(route::contains)) frame = answer(frame, 200, Cbor.of())
                ready.addAll(incoming(frame, route))
                while (said.isNotEmpty()) ready.add(said.removeAt(0))
            }
        }

        override suspend fun shut() = real.shut()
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

        /** What came back is no answer. */
        class Failed(val why: DillaError) : Fault()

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
        if (fault is Fault.Failed) throw fault.why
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
