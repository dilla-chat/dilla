package chat.dilla.m0

import android.app.Activity
import android.os.Build
import android.os.Bundle
import android.os.Process
import android.widget.TextView
import java.io.File
import kotlin.concurrent.thread
import org.json.JSONArray
import org.json.JSONObject
import uniffi.m0_core_ffi.HeaderMode
import uniffi.m0_core_ffi.LockMode
import uniffi.m0_core_ffi.M0Core
import uniffi.m0_core_ffi.M0Exception
import uniffi.m0_core_ffi.TimelineRow
import uniffi.m0_core_ffi.selftestGroupRound

private const val PAGE = 50

/** A step that did not do what it must; only the code leaves the app. */
private class Refused(code: String) : Exception(code)

/**
 * Takes the timings of spike a, by the method of `crates/m0-seed/src/measure.rs`, and makes a group. One start does one
 * thing, named by the extra `run`, and adds it to `files/measure.json`:
 *  - `open`: from before `M0Core.open` to the answer of `groups()`. The first call into the binding also loads JNA and the
 *    library, so that is in the number. The driver stops the app between two starts, so each is a process of its own.
 *  - `pages`: every page of the big channel from the newest to the oldest, then the newest page of each other group.
 *  - `selftest`: one `selftest_group_round`.
 * `starts` counts the finished ones, and `error` holds a code when one failed. The store is `files/store/`, as `m0-seed`
 * made it.
 */
class MeasureActivity : Activity() {
    private val dir by lazy { File(filesDir, "store") }
    private val result by lazy { File(filesDir, "measure.json") }

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        val screen = TextView(this).apply {
            textSize = 24f
            fitsSystemWindows = true // Else the text is behind the title bar.
        }
        setContentView(screen)
        val run = intent.getStringExtra("run")?.let { asked -> listOf("open", "pages", "selftest").firstOrNull { it == asked } }
        if (run == null || state != null) return
        screen.text = "$run …"
        thread {
            val report = if (result.exists()) JSONObject(result.readText()) else aboutThisDevice()
            val line = try {
                when (run) {
                    "open" -> open(report)
                    "pages" -> pages(report)
                    "selftest" -> selftest(report)
                    else -> throw Refused("E_RUN")
                }
            } catch (e: Throwable) {
                val code = when (e) {
                    is M0Exception.Core -> e.code
                    is Refused -> e.message
                    else -> e.javaClass.simpleName // The text of any other error may hold data.
                }
                report.put("error", code)
                "$run: $code"
            }
            report.put("starts", report.optInt("starts") + 1)
            report.put("measurements", measurements(report))
            // Whole or not at all: the driver reads it while the app runs.
            val part = File(filesDir, "measure.json.part")
            part.writeText(report.toString(1))
            part.renameTo(result)
            runOnUiThread { screen.text = line }
        }
    }

    private fun open(report: JSONObject): String {
        val store = Store(dir)
        val start = System.nanoTime()
        val core = store.open()
        val groups = core.groups()
        val ms = msSince(start)
        core.shut()
        if (groups.size != store.groups) throw Refused("E_GROUP_COUNT")
        report.append("open_ms", ms)
        report.append("open_pids", Process.myPid())
        return "open: %.1f ms".format(ms)
    }

    private fun pages(report: JSONObject): String {
        val store = Store(dir)
        val core = store.open()
        val groups = core.groups()
        val times = mutableListOf<Double>()
        fun page(group: ByteArray, before: ULong): List<TimelineRow> {
            val start = System.nanoTime()
            val rows = core.timeline(group, before, PAGE.toUInt())
            times += msSince(start)
            if (rows.size != PAGE) throw Refused("E_PAGE_NOT_FULL")
            return rows
        }
        val seen = HashSet<ULong>()
        var before = 0uL
        repeat(store.bigMessages / PAGE) {
            val rows = page(store.bigGroup, before)
            before = rows.first().seq
            rows.mapTo(seen) { it.seq }
        }
        if (seen.size != store.bigMessages) throw Refused("E_MESSAGE_MISSING_OR_TWICE")
        groups.filterNot { it.groupId.contentEquals(store.bigGroup) }.forEach { page(it.groupId, 0uL) }
        report.put("rss_mb", peakRssMb())
        core.shut()

        // The same as `open`, in a process that has loaded the library: the difference is what the binding costs once.
        val start = System.nanoTime()
        val again = store.open()
        again.groups()
        report.put("open_again_ms", msSince(start))
        again.shut()

        report.put("page_ms", JSONArray(times))
        report.put("pages", times.size)
        return "pages: ${times.size}, slowest %.1f ms".format(times.max())
    }

    private fun selftest(report: JSONObject): String {
        val round = selftestGroupRound()
        val (created, joined, readBack) = listOf(round.created, round.joined, round.readBack).map { it.toInt() }
        report.put("selftest", JSONObject().put("created", created).put("joined", joined).put("read_back", readBack))
        return "created $created, joined $joined, read_back $readBack"
    }
}

/** What `m0-seed` wrote beside the store. */
private class Store(private val dir: File) {
    private val info = JSONObject(File(dir, "store.json").readText())
    val groups = info.getJSONObject("counts").getInt("groups")
    val bigMessages = info.getJSONObject("counts").getInt("big_messages")
    val bigGroup = bytes("big_group")
    private val key = bytes("key")
    private val salt = bytes("salt")

    fun open() = M0Core.open(File(dir, "store.db").path, key, salt, HeaderMode.READABLE, LockMode.HELD)

    private fun bytes(name: String) =
        info.getString(name).chunked(2).map { it.toInt(16).toByte() }.toByteArray()
}

/** Any one sign of an emulator is enough: its numbers must never pass for a phone's. */
private fun isEmulator(): Boolean =
    Build.HARDWARE in setOf("ranchu", "goldfish", "cutf_cvm") ||
        listOf(Build.FINGERPRINT, Build.PRODUCT, Build.MODEL, Build.DEVICE).any {
            it.contains("generic") || it.contains("sdk_gphone") || it.contains("emu")
        } || Build.SUPPORTED_ABIS.first().startsWith("x86")

private fun aboutThisDevice() = JSONObject()
    .put("device", if (isEmulator()) "android-emulator" else "android-phone")
    .put("model", "${Build.MANUFACTURER} ${Build.MODEL}")
    .put("system", "Android ${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT}), ${Build.SUPPORTED_ABIS.first()}")
    .put("simulator", isEmulator())
    // Of the library, which build-android.sh always builds with --release. The Kotlin is debuggable, for `run-as`.
    .put("build", "release")
    .put("app_build", BuildConfig.COMMIT)

/** One entry for each criterion that has numbers, with every field `scripts/record.mjs` reads. */
private fun measurements(report: JSONObject): JSONArray {
    val all = JSONArray()
    fun add(id: String, measured: Number, unit: String, n: Int) {
        val one = JSONObject().put("id", id).put("measured", measured).put("unit", unit).put("n", n)
        for (key in listOf("device", "model", "system", "simulator", "build", "app_build")) one.put(key, report.get(key))
        all.put(one)
    }
    for ((id, name) in listOf("a1" to "open_ms", "a2" to "page_ms")) {
        val times = report.optJSONArray(name) ?: continue
        add(id, (0 until times.length()).maxOf(times::getDouble), "ms", times.length())
    }
    report.optJSONObject("selftest")?.let { add("a4", minOf(it.getInt("created"), it.getInt("joined")), "count", 1) }
    return all
}

private fun msSince(start: Long) = (System.nanoTime() - start) / 1e6

/** The most memory this process has held. */
private fun peakRssMb(): Double {
    val line = File("/proc/self/status").readLines().first { it.startsWith("VmHWM") }
    return line.filter(Char::isDigit).toLong() * 1024 / 1e6
}
