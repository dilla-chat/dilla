package chat.dilla.m0.client

import com.google.gson.JsonObject
import com.google.gson.JsonParser
import kotlinx.coroutines.runBlocking
import org.junit.rules.ExternalResource
import java.io.File
import java.net.HttpURLConnection
import java.net.ServerSocket
import java.net.URI
import java.nio.file.Files
import java.nio.file.Path
import java.util.concurrent.CompletableFuture
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

/**
 * A test host with one account, for one suite: an account may have 8 listed devices. scripts/swift-world.mjs makes three of them
 * for all suites, and ends them when this program does. `variable` is the script's name for one. The secrets are read here and
 * never printed. With `keepsTime` the suite has hosts of its own, whose clock is the desktop's: a moderator's
 * removal is good for 25 s by that. With `calls` its one host has a sound server in it (Sound).
 */
class World(private val variable: String, private val keepsTime: Boolean = false, private val calls: Boolean = false) : ExternalResource() {
    private lateinit var secrets: JsonObject
    private lateinit var control: String
    private var spent = 0L

    companion object {
        private val names = listOf("M0_SECRETS", "M0_UNFINISHED_SECRETS", "M0_SYNC_SECRETS", "M0_SYNC_PEER")

        /** Until this program lets go of the script's input. */
        private val shared by lazy(::start)

        private fun start(): Map<String, String> {
            val script = File(System.getenv("M0"), "scripts/swift-world.mjs").path
            val process = ProcessBuilder("node", script, "sh", "-c", names.joinToString("; ") { "echo \"\$$it\"" } + "; read _ || true")
                .redirectError(ProcessBuilder.Redirect.INHERIT).start()
            val lines = process.inputStream.bufferedReader()
            return names.associateWith { CompletableFuture.supplyAsync(lines::readLine).get(5, TimeUnit.MINUTES) ?: error("no test host") }
        }
    }

    private val variables by lazy { if (keepsTime) start() else shared }

    private var sound: Sound? = null

    override fun after() {
        sound?.close()
    }

    override fun before() {
        if (calls) sound = Sound()
        val file = sound?.secrets ?: File(variables.getValue(variable))
        secrets = json(file.readText())
        control = json(File(file.parentFile, "world.json").readText())["control"].asString
        spent = secrets["totp_last"].asLong
    }

    private fun json(text: String) = JsonParser.parseString(text).asJsonObject
    fun secret(name: String): String = secrets[name].asString

    private val key get() = Totp.key(secret("totp_secret"))

    /**
     * The next code, good once. The host's clock goes on to its time instead of the test waiting for it. One that keeps time
     * takes a code of the next half minute, and only a second one within that has to wait.
     */
    @Synchronized fun code(): String {
        val now = json(clock(null))["now"].asLong
        val counter = maxOf(spent + 1, now / 30)
        if (keepsTime) runBlocking { eventually(65) { json(clock(null))["now"].asLong / 30 + 1 >= counter } }
        else if (counter * 30 > now) clock("""{"seconds":${counter * 30 - now},"sweep":false}""")
        spent = counter
        return Totp.code(key, counter)
    }

    /** Six digits that are no code of any counter the server would take now. */
    fun wrongCode(): String {
        val now = json(clock(null))["now"].asLong / 30
        val right = (now - 3..now + 3).map { Totp.code(key, it) }
        return (0..9).map { "$it".repeat(6) }.first { it !in right }
    }

    private fun clock(step: String?) = ask("$control/debug/clock", step)

    /** Has the desktop of M0_SYNC_SECRETS do something (m0-peer/src/peer.rs), and answers what it says. */
    fun desktop(op: String): JsonObject = json(sound?.ask(op) ?: ask(variables.getValue("M0_SYNC_PEER"), op)).also {
        check(it["ok"].asBoolean) { "the desktop: ${it["code"]}" }
    }

    private fun ask(address: String, line: String?): String = (URI(address).toURL().openConnection() as HttpURLConnection).run {
        if (line != null) {
            doOutput = true
            setRequestProperty("Content-Type", "application/json")
            outputStream.use { it.write(line.toByteArray()) }
        }
        check(responseCode in 200..299) { "the test host answered $responseCode" }
        inputStream.use { it.readBytes().decodeToString() }
    }
}

/**
 * A test host with a sound server in it, and its desktop, m0-peer built with the feature `calls`. The hosts of swift-world.mjs
 * have none. The desktop's answers name their operation, and what it writes every second in a call does not.
 */
private class Sound : AutoCloseable {
    private val processes = ArrayList<Process>()
    private val folder = Files.createTempDirectory(Path.of(System.getenv("M0_OUT"), "state"), "calls-").toFile()
    val secrets = File(folder, "phone.json")
    private val desktop: Process
    private val answers = LinkedBlockingQueue<String>()

    init {
        try {
            val port = ServerSocket(0).use { it.localPort } // The sound server's address has the port the host was asked for.
            val host = started("node", File(System.getenv("M0"), "scripts/run-host.mjs").path, "--sfu", "--port", "$port")
            val lines = host.inputStream.bufferedReader()
            val world = File(folder, "world.json")
            world.writeText(CompletableFuture.supplyAsync(lines::readLine).get(2, TimeUnit.MINUTES) ?: error("no test host"))
            desktop = started(File(System.getenv("M0_OUT"), "bin/m0-peer-calls").path, "--world", world.path)
            thread(isDaemon = true) { desktop.inputStream.bufferedReader().forEachLine { if ("\"op\"" in it) answers.add(it) } }
            check("\"ok\":true" in ask("""{"op":"setup"}""")) { "the desktop has no world" }
        } catch (e: Throwable) {
            close()
            throw e
        }
    }

    private fun started(vararg command: String): Process =
        ProcessBuilder(*command).redirectError(ProcessBuilder.Redirect.INHERIT).start().also(processes::add)

    fun ask(line: String): String {
        desktop.outputStream.run { write("$line\n".toByteArray()); flush() }
        return answers.poll(150, TimeUnit.SECONDS) ?: error("the desktop does not answer")
    }

    override fun close() {
        for (process in processes.reversed()) {
            process.destroy()
            if (!process.waitFor(30, TimeUnit.SECONDS)) process.destroyForcibly()
        }
        folder.deleteRecursively()
    }
}
