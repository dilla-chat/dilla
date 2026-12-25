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
 * A test host with one account, for one suite: an account may have 8 listed devices. scripts/swift-world.mjs makes both, and
 * ends them when this program does. The secrets are read here and never printed.
 */
class World : ExternalResource() {
    private lateinit var process: Process
    private lateinit var secrets: JsonObject
    private lateinit var control: String
    private var spent = 0L

    override fun before() {
        val script = File(System.getenv("M0"), "scripts/swift-world.mjs").path
        process = ProcessBuilder("node", script, "sh", "-c", "echo \"\$M0_SECRETS\"; read _ || true")
            .redirectError(ProcessBuilder.Redirect.INHERIT).start()
        val path = CompletableFuture.supplyAsync { process.inputStream.bufferedReader().readLine() }.get(5, TimeUnit.MINUTES)
        val file = File(path ?: error("the test host did not start"))
        secrets = json(file.readText())
        control = json(File(file.parentFile, "world.json").readText())["control"].asString
        spent = secrets["totp_last"].asLong
    }

    override fun after() {
        process.outputStream.close()
        if (!process.waitFor(30, TimeUnit.SECONDS)) process.destroy()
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
