package probe

import android.app.Activity
import android.os.Bundle
import android.os.Debug
import android.os.Process
import android.os.SystemClock
import java.io.File
import kotlin.concurrent.thread
import org.json.JSONArray
import org.json.JSONObject
import uniffi.m0_core_ffi.HeaderMode
import uniffi.m0_core_ffi.LockMode
import uniffi.m0_core_ffi.M0Core
import uniffi.phone_client_probe.KeyStore
import uniffi.phone_client_probe.PhoneClient
import uniffi.phone_client_probe.PhoneState
import uniffi.phone_client_probe.httpsAnswer
import uniffi.phone_client_probe.nativeRoots
import uniffi.phone_client_probe.trust

/**
 * One start measures one thing, named by the extra `run`, and writes `files/result.json`:
 * `client` (dilla-client: start, Home, a channel, a text, stop), `core` (M0's binding on the same store), `none` (the app
 * with JNA loaded and nothing else, for the memory), `tls` (certificate checks).
 */
class ProbeActivity : Activity() {
    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        val run = intent.getStringExtra("run") ?: return
        thread {
            val report = JSONObject()
            try {
                // The client writes its keys anew when the folder was copied, so they stay beside the store.
                when (run) {
                    "client" -> client(report, intent.getIntExtra("messages", 0), intent.getIntExtra("rest", 0))
                    "core" -> core(report)
                    // Stopped at once, and after `wait` ms: in the middle of the first catch-up.
                    "early" -> early(report, intent.getIntExtra("wait", 0))
                    "offline" -> offline(report)
                    "none" -> com.sun.jna.Native.POINTER_SIZE
                    "tls" -> {
                        report.put("native_roots", nativeRoots().toInt())
                        val began = System.nanoTime()
                        val system = systemRoots()
                        report.put("system_roots", system.size)
                        val extra = File(filesDir, "ca.der").takeIf { it.exists() }?.readBytes()
                        trust(system + listOfNotNull(extra))
                        report.put("system_roots_ms", since(began))
                        report.put("https", httpsAnswer(intent.getStringExtra("url")!!))
                    }
                }
            } catch (e: Throwable) {
                report.put("error", e.toString().take(300))
            }
            memory(report, "end")
            val part = File(filesDir, "result.part")
            part.writeText(report.toString())
            part.renameTo(File(filesDir, "result.json"))
        }
    }

    private fun client(report: JSONObject, messages: Int, rest: Int) {
        val keys = Keys(File(filesDir, "keys.txt"))
        report.put("since_process_ms", SystemClock.uptimeMillis() - Process.getStartUptimeMillis())
        trust(systemRoots())
        val t = System.nanoTime()
        val client = PhoneClient.start(reader(), keys)
        report.put("started_ms", since(t))
        var changes = 0
        fun until(name: String, seconds: Int, done: (PhoneState) -> Boolean): PhoneState {
            var s = client.state()
            while (!done(s)) {
                if (since(t) > seconds * 1000) {
                    val empty = s.home.filter { it.last.isEmpty() }
                    throw IllegalStateException("no $name: ${s.home.size} rows, ${empty.size} without text, " +
                        "${empty.count { it.server.isEmpty() }} of them direct, connection ${s.connection}")
                }
                client.nextState(1000uL)?.let { s = it; changes++ }
            }
            report.put(name, since(t))
            return s
        }
        // 50 groups have messages; the server's own first channel is a 51st row, and nobody ever wrote in it.
        until("home_ms", 60) { it.home.isNotEmpty() }
        val whole = until("whole_ms", 60) { s -> s.home.count { it.last.isNotEmpty() } >= 50 }
        until("online_ms", 60) { it.connection == 2.toUByte() }
        report.put("changes_until_whole", changes)
        memory(report, "home")
        // What crosses for Home alone, then with a channel of a page open.
        report.put("state_home_ms", JSONArray(List(50) { timed { client.state() } }))
        val id = whole.home.first { it.last.isNotEmpty() && it.server.isNotEmpty() }.id
        report.put("open_channel_ms", timed { client.openChannel(id) })
        report.put("rows", until("channel_ms", 60) { it.open.isNotEmpty() }.open.size)
        report.put("state_channel_ms", JSONArray(List(50) { timed { client.state() } }))
        repeat(messages) { n ->
            val text = "from the phone $n ${System.currentTimeMillis()}"
            val sent = System.nanoTime()
            client.sendText(id, text)
            report.append("send_shown_ms", since(sent))
            while (client.state().open.none { it.body == text && it.state == 0.toUByte() }) {
                if (since(sent) > 30_000) throw IllegalStateException("not stored")
                client.nextState(500uL)
            }
            report.append("send_stored_ms", since(sent))
        }
        report.put("mark_read_ms", timed { client.markRead(id) })
        // Rested, as a phone in the hand is: how often the state changes with nothing going on, and the memory then.
        val restFrom = System.nanoTime()
        val cpu = Process.getElapsedCpuTime()
        var quiet = 0
        while (since(restFrom) < rest * 1000) if (client.nextState(250uL) != null) quiet++
        report.put("rest_changes", quiet).put("rest_cpu_ms", Process.getElapsedCpuTime() - cpu)
        memory(report, "used")
        val stop = System.nanoTime()
        report.put("stop_inside_ms", client.stop())
        report.put("stop_ms", since(stop))
    }

    /** Without links: the store refuses one anywhere in its path, and Android's `/data/user/0` is one. */
    private fun reader() = File(filesDir.canonicalFile, "reader").path

    private fun early(report: JSONObject, wait: Int) {
        trust(systemRoots())
        val client = PhoneClient.start(reader(), Keys(File(filesDir, "keys.txt")))
        Thread.sleep(wait.toLong())
        report.put("connection", client.state().connection.toInt())
        report.put("stop_ms", timed { client.stop() })
    }

    /** With no way to the server at first; the driver opens one after some seconds. */
    private fun offline(report: JSONObject) {
        trust(systemRoots())
        val t = System.nanoTime()
        val client = PhoneClient.start(reader(), Keys(File(filesDir, "keys.txt")))
        report.put("started_ms", since(t))
        var s = client.state()
        while (s.home.size < 50 && since(t) < 20_000) client.nextState(500uL)?.let { s = it }
        report.put("home_ms", since(t))
        Thread.sleep(1000)
        s = client.state()
        report.put("home_rows", s.home.size).put("rows_with_text", s.home.count { it.last.isNotEmpty() })
        report.put("direct_with_text", s.home.count { it.server.isEmpty() && it.last.isNotEmpty() })
        report.put("connection_then", s.connection.toInt())
        File(filesDir, "offline.done").writeText("")
        while (s.connection != 2.toUByte() || s.home.count { it.last.isNotEmpty() } < 50) {
            if (since(t) > 120_000) throw IllegalStateException("not online again")
            client.nextState(500uL)?.let { s = it }
        }
        report.put("whole_after_ms", since(t))
        report.put("stop_ms", timed { client.stop() })
    }

    private fun core(report: JSONObject) {
        val key = Keys(File(filesDir, "keys.txt")).all().first().second
        val store = reader() + "/instances/0/store.db"
        report.put("since_process_ms", SystemClock.uptimeMillis() - Process.getStartUptimeMillis())
        val t = System.nanoTime()
        val core = M0Core.open(store, key, null, HeaderMode.ENCRYPTED, LockMode.NONE)
        val groups = core.groups()
        report.put("groups_ms", since(t)).put("groups", groups.size)
        val pages = groups.map { core.timeline(it.groupId, 0uL, 50u) }
        report.put("pages_ms", since(t)).put("rows", pages.sumOf { it.size })
        memory(report, "home")
        report.put("stop_ms", timed { core.shut() })
    }

    private fun memory(report: JSONObject, name: String) {
        val status = File("/proc/self/status").readLines()
        fun kb(field: String) = status.first { it.startsWith("$field:") }.filter { it.isDigit() }.toInt()
        val info = Debug.MemoryInfo().also { Debug.getMemoryInfo(it) }
        report.put("memory_$name", JSONObject().put("rss_kb", kb("VmRSS")).put("peak_rss_kb", kb("VmHWM"))
            .put("pss_kb", info.totalPss).put("native_heap_kb", info.getMemoryStat("summary.native-heap").toInt())
            .put("private_kb", info.totalPrivateDirty + info.totalPrivateClean).put("threads", kb("Threads")))
    }
}

private fun since(nanos: Long) = (System.nanoTime() - nanos) / 1e6
private fun timed(body: () -> Unit): Double { val t = System.nanoTime(); body(); return since(t) }

/** What Android trusts, with what the person added or switched off. */
private fun systemRoots(): List<ByteArray> {
    val store = java.security.KeyStore.getInstance("AndroidCAStore").apply { load(null) }
    return store.aliases().toList().map { store.getCertificate(it).encoded }
}

/** The test's keys in a plain file: a real app wraps them with the Keystore. */
private class Keys(private val file: File) : KeyStore {
    @Synchronized fun all() = file.readLines().filter { it.isNotEmpty() }.map { line ->
        val (name, hex) = line.split(' ')
        name to hex.chunked(2).map { it.toInt(16).toByte() }.toByteArray()
    }
    private fun save(all: List<Pair<String, ByteArray>>) =
        file.writeText(all.joinToString("") { (name, key) -> "$name ${key.joinToString("") { "%02x".format(it) }}\n" })

    override fun read(name: String) = all().firstOrNull { it.first == name }?.second
    override fun write(name: String, secret: ByteArray) = save(all().filter { it.first != name } + (name to secret))
    override fun remove(name: String) = save(all().filter { it.first != name })
}
