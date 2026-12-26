package chat.dilla.m0.client

import com.google.gson.JsonObject
import com.google.gson.JsonParser
import kotlinx.coroutines.runBlocking
import org.junit.rules.ExternalResource
import java.io.File
import java.net.HttpURLConnection
import java.net.URI
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit

/**
 * A test host with one account, for one suite: an account may have 8 listed devices. scripts/swift-world.mjs makes three of them
 * for all suites, and ends them when this program does. `variable` is the script's name for one. The secrets are read here and
 * never printed. With `keepsTime` the suite has hosts of its own, whose clock is the desktop's: a moderator's
 * removal is good for 25 s by that.
 */
class World(private val variable: String, private val keepsTime: Boolean = false) : ExternalResource() {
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

    override fun before() {
        val file = File(variables.getValue(variable))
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
    fun desktop(op: String): JsonObject = json(ask(variables.getValue("M0_SYNC_PEER"), op)).also {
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
