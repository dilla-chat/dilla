package chat.dilla.app

import android.os.ParcelFileDescriptor
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The engine's everyday path in the release as R8 shrinks it (releaseTest, -PdillaReleaseTest; clients/android/scripts/live.sh
 * with LIVE_RELEASE=1 runs these one at a time against the walk's test host, as it runs Walk against the debug app). A
 * release takes no loopback address in its screens, so this walks the app's own engine adapter (Adapter.kt) and its own
 * key store instead of the pages: sign-in with a code and the recovery key, the client's change loop, home, a channel read
 * and written and the peer's answer, the engine's error codes, and after a restart the same without a sign-in. Nothing of
 * the walk's secrets is printed: a failure names the step alone.
 */
@RunWith(AndroidJUnit4::class)
class ReleaseWalk {
    private val app get() = InstrumentationRegistry.getInstrumentation().targetContext.applicationContext as DillaApp
    /** A folder of the walk's own: live.sh clears the app's data at the start of each pass, and keeps it across the two tests. */
    private val root get() = File(app.noBackupFilesDir, "release-walk")
    /** The engine as the app opens it, with the loopback the walk's host is on (the app's own opens with it off). */
    private fun engine(): Engine = openEngine(root.path, app.keys, allowLoopback = true)

    @Test fun aPhoneIsAddedAndReadsAndWrites() {
        val world = WalkFile.read()
        EngineCalls.setRoots(systemRoots())
        val engine = engine()
        // The error mapping, through the glue and the adapter.
        assertEquals("E_NO_INSTANCE", refusal { engine.start("0") })
        assertEquals("E_ADDRESS", refusal { EngineCalls.canonicalAddress("dilla.example", false) })
        assertEquals(emptyList<InstanceRowView>(), engine.instances())

        val flow = engine.signIn(world.getString("address"))
        val owed = step("login") { flow.login(world.getString("username"), world.getString("password")) }
        if (owed == Owed.Code) step("code") { flow.code(world.getString("code")) }
        step("recovery key") { flow.addDevice(world.getString("recoveryKey")) }
        val instance = flow.instanceId()
        // The flow holds the instance until it ends (SURFACE.md): ended before the start, as the app's sign-in does.
        flow.end()
        assertEquals(listOf(instance), engine.instances().map { it.id })

        val client = engine.start(instance)
        try {
            val channel = world.getString("channel")
            until(client, "home with the channel") { client.home().servers.any { s -> s.channels.any { it.id == channel } } }
            // Home is there: live.sh has the peer write now, as a device added later holds nothing from before it.
            InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand("touch $HOME_MARK").close()
            client.open(channel)
            until(client, "the peer's message") { texts(client, channel).contains(world.getString("channelText")) }
            step("send") { client.send(channel, world.getString("phoneText"), null) }
            until(client, "the peer's answer") { texts(client, channel).contains(world.getString("answer")) }
        } finally {
            client.stop()
        }
    }

    /** After live.sh has ended the app: the instance is there, it starts without a sign-in, and what it wrote is still there. */
    @Test fun afterARestartHomeComesWithoutASignIn() {
        val world = WalkFile.read()
        EngineCalls.setRoots(systemRoots())
        val engine = engine()
        val instance = engine.instances().singleOrNull()?.id
        assertTrue("one instance after the restart", instance != null)
        val client = engine.start(instance!!)
        try {
            val channel = world.getString("channel")
            until(client, "home with the channel") { client.home().servers.any { s -> s.channels.any { it.id == channel } } }
            client.open(channel)
            until(client, "the phone's message") { texts(client, channel).contains(world.getString("phoneText")) }
        } finally {
            client.stop()
        }
    }

    private fun texts(client: PhoneClient, channel: String): Set<String> =
        client.conversation(channel, 0)?.rows.orEmpty().filterIsInstance<RowView.Message>().map { it.message.text }.toSet()

    /** The change loop, as the app's: each answer reads the views again, until [done] or [WAIT]. */
    private fun until(client: PhoneClient, what: String, done: () -> Boolean) {
        val end = System.currentTimeMillis() + WAIT
        while (!done()) {
            if (System.currentTimeMillis() > end) fail("not there after $WAIT ms: $what (status ${client.status().phase})")
            client.nextChange(2_000)
        }
    }

    /** A step whose failure says its name and its code, never what it was given. */
    private fun <T> step(name: String, call: () -> T): T = try { call() } catch (e: EngineException) { throw AssertionError("$name: ${e.code}") }

    private fun refusal(call: () -> Any?): String? = try { call(); null } catch (e: EngineException) { e.code }

    private companion object {
        const val WAIT = 60_000L
        const val HOME_MARK = "/data/local/tmp/dilla-walk-home"
    }
}

/** What live.sh put together from the walk's host (clients/phone-engine/WALK.md), read through the shell. */
private object WalkFile {
    private const val FILE = "/data/local/tmp/dilla-walk.json"
    fun read(): JSONObject {
        val pipe = InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand("cat $FILE")
        val text = ParcelFileDescriptor.AutoCloseInputStream(pipe).use { it.readBytes().decodeToString() }
        assertTrue("live.sh's file is there", text.isNotBlank())
        return JSONObject(text)
    }
}
