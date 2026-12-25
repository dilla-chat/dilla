package chat.dilla.m0.client

import com.google.gson.JsonObject
import com.google.gson.JsonParser
import org.junit.rules.ExternalResource
import java.io.File
import java.net.HttpURLConnection
import java.net.URI
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit

/**
 * A test host with one account, for one suite: an account may have 8 listed devices. scripts/swift-world.mjs makes three of them
 * for all suites, and ends them when this program does. `variable` is the script's name for one. The secrets are read here and
 * never printed.
 */
class World(private val variable: String) : ExternalResource() {
    private lateinit var secrets: JsonObject
    private lateinit var control: String
    private var spent = 0L

    companion object {
        private val names = listOf("M0_SECRETS", "M0_UNFINISHED_SECRETS", "M0_SYNC_SECRETS")

        /** Until this program lets go of the script's input. */
        private val files: Map<String, File> by lazy {
            val script = File(System.getenv("M0"), "scripts/swift-world.mjs").path
            val process = ProcessBuilder("node", script, "sh", "-c", names.joinToString("; ") { "echo \"\$$it\"" } + "; read _ || true")
                .redirectError(ProcessBuilder.Redirect.INHERIT).start()
            val lines = process.inputStream.bufferedReader()
            names.associateWith { File(CompletableFuture.supplyAsync(lines::readLine).get(5, TimeUnit.MINUTES) ?: error("no test host")) }
        }
    }

    override fun before() {
        val file = files.getValue(variable)
        secrets = json(file.readText())
        control = json(File(file.parentFile, "world.json").readText())["control"].asString
        spent = secrets["totp_last"].asLong
    }

    private fun json(text: String) = JsonParser.parseString(text).asJsonObject
    fun secret(name: String): String = secrets[name].asString

    private val key get() = Totp.key(secret("totp_secret"))

    /** The next code, good once. The host's clock goes on to its time instead of the test waiting for it. */
    @Synchronized fun code(): String {
        val now = json(clock(null))["now"].asLong
        val counter = maxOf(spent + 1, now / 30)
        if (counter * 30 > now) clock("""{"seconds":${counter * 30 - now},"sweep":false}""")
        spent = counter
        return Totp.code(key, counter)
    }

    /** Six digits that are no code of any counter the server would take now. */
    fun wrongCode(): String {
        val now = json(clock(null))["now"].asLong / 30
        val right = (now - 3..now + 3).map { Totp.code(key, it) }
        return (0..9).map { "$it".repeat(6) }.first { it !in right }
    }

    private fun clock(step: String?): String = (URI("$control/debug/clock").toURL().openConnection() as HttpURLConnection).run {
        if (step != null) {
            doOutput = true
            setRequestProperty("Content-Type", "application/json")
            outputStream.use { it.write(step.toByteArray()) }
        }
        check(responseCode in 200..299) { "the host's clock answered $responseCode" }
        inputStream.use { it.readBytes().decodeToString() }
    }
}
