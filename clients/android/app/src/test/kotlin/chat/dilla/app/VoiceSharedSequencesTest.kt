package chat.dilla.app

import chat.dilla.model.DockState
import chat.dilla.model.OutputKind
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.util.concurrent.Executors
import java.util.concurrent.Semaphore

private val cases = Json(File("../../phone-core/cases/voice.json").readText()).value() as Map<*, *>
private fun casesOf(section: String) = ((cases[section] as Map<*, *>)["cases"] as List<*>).map { it as Map<*, *> }.also { assertTrue(section, it.isNotEmpty()) }
private val ROOMS = mapOf("a" to "0123456789abcdef0123456789abcdef", "b" to "fedcba9876543210fedcba9876543210", "c" to "00112233445566778899aabbccddeeff")

/** The calls the dock's presses send, and their answers when the case says so. */
private class PressedCall : PhoneCall {
    val sent = mutableListOf<Map<String, Boolean>>()
    val unanswered = mutableListOf<() -> Unit>()
    override val isLive = true
    override val changes = MutableStateFlow(0L)
    override val routeState = MutableStateFlow(Routes(emptyList(), null))
    override fun setMuted(on: Boolean, answered: () -> Unit) { sent += mapOf("mute" to on); unanswered += answered }
    override fun setDeafened(on: Boolean, answered: () -> Unit) { sent += mapOf("deafen" to on); unanswered += answered }
    override fun join(channelId: String, answer: (String?) -> Unit) = Unit
    override fun leave() = Unit
    override fun resume(refused: () -> Unit) = Unit
    override fun pickOutput(outputId: String) = Unit
}

/** The shared sequences of clients/phone-core/cases/voice.json: the dock's presses (CallDesk) and the switching of rooms (CallController). */
class VoiceSharedSequencesTest {
    /** Every case runs, and all that fail are named. */
    private fun each(section: String, run: (Map<*, *>) -> Unit) {
        val wrong = casesOf(section).mapNotNull { case -> runCatching { run(case) }.exceptionOrNull()?.let { "${case["name"]}: ${it.message}" } }
        assertEquals("", wrong.joinToString("\n"))
    }

    @Test fun press() {
        each("press") { case ->
            val desk = CallDesk()
            val call = PressedCall()
            var dock: DockState? = null
            val drawn = { view: DockView -> dockOf(view, OutputKind.Speaker) }
            for ((at, step) in (case["steps"] as List<*>).map { it as Map<*, *> }.withIndex()) {
                val where = "${case["name"]}, step ${at + 1}"
                val room = step["room"] as Map<*, *>?
                if (room != null) {
                    val view = DockView(MicView.valueOf(room["mic"] as String? ?: "On"), room["deafened"] == true, room["deafenedByModerator"] == true)
                    desk.seen(desk.read { RoomView(ROOMS.getValue("a"), "Lounge", "Midgard Crew", CallPhase.Live, true, emptyList(), null, view, null, null, false) }, drawn)
                    dock = drawn(view)
                } else if (step["answered"] == true) {
                    call.unanswered.toList().also { call.unanswered.clear() }.forEach { it() }
                } else {
                    val before = call.sent.size
                    // As the pages do: the button pressed is the one drawn.
                    val pressed = desk.drawn(dock!!)
                    if (step["press"] == "microphone") desk.microphone(call, pressed) else desk.headset(call, pressed)
                    assertEquals(where, listOfNotNull(step["sends"]), call.sent.drop(before))
                }
                val shows = step["shows"] as Map<*, *>
                val now = desk.drawn(dock!!)
                assertEquals(where, shows["mic"] to shows["deafened"], now.mic.name to now.deafened)
            }
        }
    }

    @Test fun sequence() = each("sequence") { Switching(it["name"] as String).run(it) }
}

/** One case of room switching against the fake engine, each join answering only when the case says so. */
private class Switching(private val name: String) {
    private val mainThread = Executors.newSingleThreadExecutor()
    private val callsThread = Executors.newSingleThreadExecutor()
    private val urgentThread = Executors.newSingleThreadExecutor()
    private val main = mainThread.asCoroutineDispatcher()
    private val scope = CoroutineScope(SupervisorJob() + main)
    private val voice = FakeVoice().also { it.gate = Semaphore(0) }
    private val system = FakeSystem()
    private val line = VoiceLine(scope, callsThread.asCoroutineDispatcher(), urgentThread.asCoroutineDispatcher()) { voice }
    private val controller = CallController(system, line, FakeLife())
    private val desk = CallDesk()
    /** Presses sent and presses answered, by the dock's calls. */
    private var sent = 0
    private var answered = 0
    private val call = object : PhoneCall {
        override val isLive get() = controller.isLive
        override val changes = MutableStateFlow(0L)
        override val routeState = MutableStateFlow(Routes(emptyList(), null))
        override fun setMuted(on: Boolean, answered: () -> Unit) { sent += 1; controller.setMuted(on) { this@Switching.answered += 1; answered() } }
        override fun setDeafened(on: Boolean, answered: () -> Unit) { sent += 1; controller.setDeafened(on) { this@Switching.answered += 1; answered() } }
        override fun join(channelId: String, answer: (String?) -> Unit) = Unit
        override fun leave() = Unit
        override fun resume(refused: () -> Unit) = Unit
        override fun pickOutput(outputId: String) = Unit
    }

    /** As a page does: reads the room the engine has, draws its dock, and presses what is drawn. */
    private fun press(button: Any?) = onMain {
        val own = DockView(if (voice.selfMuted || voice.selfDeafened) MicView.Muted else MicView.On, voice.selfDeafened, false)
        val dock = { view: DockView -> dockOf(view, OutputKind.Speaker) }
        desk.seen(desk.read { RoomView(ROOMS.getValue("a"), "Lounge", "Midgard Crew", CallPhase.Live, true, emptyList(), null, own, null, null, false) }, dock)
        val drawn = desk.drawn(dock(own))
        if (button == "microphone") desk.microphone(call, drawn) else desk.headset(call, drawn)
    }

    private fun <T> onMain(body: suspend () -> T): T = runBlocking(main) { body() }
    /** Until everything asked for has run, or a join holds it. */
    private fun rest() { onMain { withTimeoutOrNull(100) { line.settled() } } }

    fun run(case: Map<*, *>) = try {
        var mark = 0
        var underWay = false
        var returns: Semaphore? = null
        var held = 0
        var askedAtEnd = emptyList<String>()
        system.beforeEnded = { askedAtEnd = voice.asked.toList() }
        for ((at, event) in (case["events"] as List<*>).map { it as Map<*, *> }.withIndex()) {
            val where = "$name, event ${at + 1}"
            when {
                "join" in event -> {
                    // Leave on the join's way to the engine, from the engine's own thread: the leave goes beside it.
                    val leave = { onMain { controller.leave() }; waitFor { voice.leaves > 0 } }
                    if (event["leave"] == "beforeAsked") voice.beforeInterrupted = leave
                    if (event["leave"] == "asAsked") voice.beforeJoin = leave
                    onMain { controller.join(ROOMS.getValue(event["join"] as String), true) }
                    if (event["leave"] == "asAsked") waitFor { voice.leaves > 0 && voice.joining }
                    else if (controller.isLive && event["leave"] == null) waitFor { voice.joining }
                }
                "press" in event -> {
                    var gate: Semaphore? = null
                    if (event["slow"] == true) { gate = Semaphore(0); voice.slow = gate; returns = gate; held = answered }
                    press(event["press"])
                }
                "returns" in event -> {
                    assertEquals("$where: answered while an earlier call was under way (${sent} sent)", held, answered)
                    returns!!.release()
                    waitFor { answered == sent }
                }
                "leave" in event -> { onMain { controller.leave() }; waitFor { voice.leaves > 0 } }
                "hold" in event -> { mark = voice.asked.size; underWay = voice.joining; onMain { controller.telecomInactive(system.call!!, event["hold"] == true) } }
                "told" in event -> {
                    val told = "interrupted ${event["told"] == "hold"}"
                    try { waitFor { told in voice.asked.toList().drop(mark) } } catch (late: IllegalStateException) { throw AssertionError("$where: not told ${event["told"]}: ${voice.asked}") }
                    if (underWay) assertTrue("$where: told only after the join answered", voice.joining)
                }
                else -> {
                    waitFor { voice.joining }
                    voice.joinFails = "E_NETWORK".takeIf { event["answers"] == "fails" }
                    val before = voice.answers
                    voice.gate!!.release()
                    waitFor { voice.answers > before }
                }
            }
            rest()
        }
        val end = case["end"] as Map<*, *>
        onMain { line.settled() }
        val asked = voice.asked.toList()
        (end["joins"] as List<*>?)?.let { joins -> assertEquals("$name: joins $asked", joins.map { ROOMS.getValue(it as String) }, voice.channels.toList()) }
        (end["joinsAtMost"] as List<*>?)?.let { joins -> assertEquals("$name: joins $asked", joins.map { ROOMS.getValue(it as String) }.take(voice.channels.size), voice.channels.toList()) }
        end["inRoom"]?.let { assertEquals("$name: in a room $asked", it, voice.inCall) }
        end["deafened"]?.let { assertEquals("$name: deafened $asked", it, voice.selfDeafened) }
        (end["sent"] as List<*>?)?.let { calls ->
            val wanted = calls.map { c -> (c as Map<*, *>).entries.single().let { "${it.key} ${it.value}" } }
            assertEquals("$name: sent", wanted, asked.filter { it.startsWith("mute ") || it.startsWith("deafen ") })
        }
        assertEquals("$name: left $asked", end["left"], asked.lastIndexOf("leave") > asked.indexOfLast { it.startsWith("join") })
        assertEquals("$name: live", end["live"], controller.isLive)
        // A join or move that failed left the engine before the system's call ended.
        val events = (case["events"] as List<*>).map { it as Map<*, *> }
        if (events.any { it["answers"] == "fails" } && events.none { "leave" in it } && end["live"] == false) {
            assertTrue("$name: the system's call ended before the leave $askedAtEnd", askedAtEnd.lastIndexOf("leave") > askedAtEnd.indexOfLast { it.startsWith("join") })
        }
        assertEquals("$name: held $asked", end["held"], voice.engineHeld)
        assertEquals("$name: microphone $asked", end["micOpen"], voice.microphoneOpen)
    } finally {
        scope.cancel()
        voice.gate!!.release(10)
        listOf(mainThread, callsThread, urgentThread).forEach { it.shutdownNow() }
    }
}
