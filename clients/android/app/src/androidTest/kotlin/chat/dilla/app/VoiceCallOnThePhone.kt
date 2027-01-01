package chat.dilla.app

import android.Manifest
import android.os.SystemClock
import android.view.accessibility.AccessibilityNodeInfo
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import java.util.concurrent.atomic.AtomicInteger

/**
 * The call's system side on the phone (phone voice plan, task A4): the real service, Telecom's call and the notification, over an engine of
 * invented answers that says whether its microphone is open. Join from the app in sight starts one service; the notification's Leave, the task
 * removed and the engine's own end each stop it with the microphone closed. `-e voiceMinutes N` also holds a call N minutes with the screen off
 * and leaves it from the notification's button.
 */
@RunWith(AndroidJUnit4::class)
class VoiceCallOnThePhone {
    private val instrumentation get() = InstrumentationRegistry.getInstrumentation()
    private val context get() = instrumentation.targetContext
    private val app get() = context.applicationContext as DillaApp
    private val voice = PhoneVoice()
    private var scenario: ActivityScenario<MainActivity>? = null

    @Before fun inSight() {
        for (permission in listOf(Manifest.permission.RECORD_AUDIO, Manifest.permission.POST_NOTIFICATIONS)) instrumentation.uiAutomation.grantRuntimePermission(context.packageName, permission)
        shell("input keyevent KEYCODE_WAKEUP")
        shell("wm dismiss-keyguard")
        scenario = ActivityScenario.launch(MainActivity::class.java)
        app.voice.client = { voice }
    }

    @After fun out() {
        onMain { app.voice.controller.leave() }
        waitUntil("no call") { !app.voice.controller.isLive }
        scenario?.close()
    }

    private fun join(): String? = onMain { app.voice.join(CHANNEL, micAllowed = true) }

    private fun joined() {
        assertNull(join())
        waitUntil("the call joined") { app.voice.controller.joined != null }
        waitUntil("the notification up") { VoiceCallService.isShowing(context) }
        assertTrue("the service runs in the foreground", serviceInForeground())
        waitUntil("Telecom's call active") { telecomHasACall() }
        assertTrue("the microphone is open in the call", voice.microphoneOpen)
    }

    private fun assertEndedWithTheMicrophoneClosed(leaves: Int = 1) {
        waitUntil("the call ended") { !app.voice.controller.isLive }
        waitUntil("the notification gone") { !VoiceCallService.isShowing(context) }
        waitUntil("the service gone") { !serviceRuns() }
        waitUntil("Telecom's call gone") { !telecomHasACall(state = null) }
        assertEquals(leaves, voice.leaves.get())
        assertFalse("the microphone is closed", voice.microphoneOpen)
    }

    @Test fun theNotificationsLeaveEndsTheCallWithTheMicrophoneClosed() {
        joined()
        VoiceCallService.leaveIntent(context).send()
        assertEndedWithTheMicrophoneClosed()
    }

    @Test fun theTaskRemovedEndsTheCallWithTheMicrophoneClosed() {
        joined()
        // As a swipe in Recents: the task goes, the service stays and hears it (onTaskRemoved).
        scenario!!.onActivity { it.finishAndRemoveTask() }
        assertEndedWithTheMicrophoneClosed()
    }

    @Test fun theEnginesEndStopsTheServiceAndTheNotification() {
        joined()
        voice.endsByItself()
        onMain { app.voice.check() }
        assertEndedWithTheMicrophoneClosed(leaves = 0)
    }

    @Test fun aJoinRightAfterALeaveStays() {
        joined()
        VoiceCallService.leaveIntent(context).send()
        // Join on the main thread's first turn after the first call ended, while its Telecom end is still under way.
        assertNull(onMain {
            while (app.voice.controller.isLive) kotlinx.coroutines.yield()
            app.voice.join(CHANNEL, micAllowed = true)
        })
        waitUntil("the second call joined") { app.voice.controller.joined != null }
        SystemClock.sleep(5_000)
        assertTrue("the second call lives", app.voice.controller.joined != null)
        assertTrue("its notification stays", VoiceCallService.isShowing(context))
        assertTrue("its service stays in the foreground", serviceInForeground())
        assertTrue("its Telecom call is active", telecomHasACall())
        assertTrue(voice.microphoneOpen)
    }

    @Test fun aSecondJoinIsBusyAndStartsNoSecondService() {
        joined()
        assertEquals("E_CALL_BUSY", join())
        assertEquals(1, voice.joins.get())
        assertEquals("one service record", 1, shell("dumpsys activity services ${context.packageName}/${VoiceCallService::class.java.name}").split("ServiceRecord{").size - 1)
        assertTrue(voice.microphoneOpen)
    }

    /**
     * `-e voiceTelecomEnds 1`: Telecom ends the call itself (onDisconnect), as a car or a watch would: the engine leaves once, the microphone
     * closes and the service stops. Telecom is made to end it from outside the app, on a phone: a paired car's or watch's hang-up, a headset's
     * button (task A8). The emulator has no way to: unregistering Core-Telecom's account leaves the call, and a second phone call is not answered.
     */
    @Test fun telecomsDisconnectEndsTheCallWithTheMicrophoneClosed() {
        assumeTrue("only with -e voiceTelecomEnds", InstrumentationRegistry.getArguments().getString("voiceTelecomEnds") != null)
        joined()
        waitUntil("Telecom ended the call", within = 120_000) { !app.voice.controller.isLive }
        assertEndedWithTheMicrophoneClosed()
    }

    /**
     * `-e voiceHold 1`: a phone call answered over the voice call holds it (Telecom's onSetInactive: the engine's hold, the microphone closed);
     * the app coming into sight, or Resume, during the phone call leaves it held; once the phone call ended, Resume makes it active again. The phone call comes from outside: the emulator's console (`gsm call`,
     * answered with KEYCODE_CALL, ended with `gsm cancel`).
     */
    @Test fun aPhoneCallHoldsTheVoiceCall() {
        assumeTrue("only with -e voiceHold", InstrumentationRegistry.getArguments().getString("voiceHold") != null)
        joined()
        waitUntil("held by the phone call", within = 120_000) { voice.held }
        assertFalse("the microphone is closed while held", voice.microphoneOpen)
        assertTrue("the call lives on", app.voice.controller.joined != null)
        // The app comes into sight during the phone call: the phone call keeps the line, the voice call stays on hold.
        waitUntil("the phone call active") { phoneCallActive() }
        shell("input keyevent KEYCODE_HOME")
        SystemClock.sleep(1_000)
        context.startActivity(android.content.Intent(context, MainActivity::class.java).addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK))
        SystemClock.sleep(3_000)
        assertTrue("the phone call keeps the line", phoneCallActive())
        assertTrue("the voice call stays held", voice.held && telecomHasACall(state = "ON_HOLD"))
        // A Resume tap while the phone call is up changes nothing.
        onMain { app.voice.resume() }
        SystemClock.sleep(2_000)
        assertTrue("the phone call keeps the line", phoneCallActive())
        assertTrue(voice.held)
        // Once it ended, Telecom leaves the voice call on hold: the room's Resume gives it back.
        waitUntil("the phone call over", within = 120_000) { shell("dumpsys telecom").lineSequence().none { it.trimStart().startsWith("[Call id=") && "self_mng" !in it } }
        assertTrue("still held until Resume", voice.held)
        onMain { app.voice.resume() }
        waitUntil("given back by Resume") { !voice.held }
        waitUntil("Telecom's call active again") { telecomHasACall() }
        assertTrue(voice.microphoneOpen)
        assertEquals(0, voice.leaves.get())
    }

    /** `-e voiceMinutes N`: a call held N minutes with the screen off, then left from the notification's own button. */
    @Test fun aCallHeldWithTheScreenOffAndLeftFromTheNotification() {
        val minutes = InstrumentationRegistry.getArguments().getString("voiceMinutes")?.toIntOrNull()
        assumeTrue("only with -e voiceMinutes", minutes != null)
        joined()
        shell("input keyevent KEYCODE_SLEEP")
        waitUntil("the screen off") { !screenOn() }
        val end = SystemClock.elapsedRealtime() + minutes!! * 60_000L
        var checks = 0
        while (SystemClock.elapsedRealtime() < end) {
            SystemClock.sleep(30_000)
            checks += 1
            assertFalse("the screen stays off", screenOn())
            assertTrue("the call lives", app.voice.controller.joined != null)
            assertTrue("the microphone stays open", voice.microphoneOpen)
            assertTrue("the notification stays", VoiceCallService.isShowing(context))
            assertTrue("the service stays in the foreground", serviceInForeground())
            assertTrue("Telecom still has the call", telecomHasACall())
        }
        assertEquals(0, voice.leaves.get())
        assertTrue(checks >= minutes * 2 - 1)
        shell("input keyevent KEYCODE_WAKEUP")
        shell("wm dismiss-keyguard")
        waitUntil("the screen on") { screenOn() }
        // The system's own button on the CallStyle notification (its word, "Hang up", is the system's, not the app's).
        val button = until("the notification's Hang up button") { shell("cmd statusbar expand-notifications"); find("Hang up") }
        assertTrue(button.performAction(AccessibilityNodeInfo.ACTION_CLICK))
        assertEndedWithTheMicrophoneClosed()
        shell("cmd statusbar collapse")
    }

    // The phone, through the shell and the accessibility tree.

    /** The first node that says [text] (its text or what it is called, in any case, bidi marks aside) and can be pressed, in every window. */
    private fun find(text: String): AccessibilityNodeInfo? {
        val automation = instrumentation.uiAutomation
        automation.serviceInfo = automation.serviceInfo.apply { flags = flags or android.accessibilityservice.AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS }
        val roots = automation.windows.mapNotNull { it.root } + listOfNotNull(automation.rootInActiveWindow)
        fun says(node: AccessibilityNodeInfo) = listOfNotNull(node.text, node.contentDescription).any { it.toString().contains(text, ignoreCase = true) }
        fun search(node: AccessibilityNodeInfo?, depth: Int): AccessibilityNodeInfo? {
            if (node == null || depth > 40) return null
            if (node.isClickable && says(node)) return node
            return (0 until node.childCount).firstNotNullOfOrNull { search(node.getChild(it), depth + 1) }
        }
        return roots.firstNotNullOfOrNull { search(it, 0) }
    }

    private fun shell(command: String): String =
        instrumentation.uiAutomation.executeShellCommand(command).let { fd -> android.os.ParcelFileDescriptor.AutoCloseInputStream(fd).use { it.readBytes().decodeToString() } }

    private fun services() = shell("dumpsys activity services ${context.packageName}/${VoiceCallService::class.java.name}")
    private fun serviceRuns() = "ServiceRecord{" in services()
    private fun serviceInForeground() = services().let { "ServiceRecord{" in it && "isForeground=true" in it }
    private fun screenOn() = "mWakefulness=Awake" in shell("dumpsys power")
    /** Telecom's list of calls (dumpsys telecom, mCalls) holds an active self-managed one of this app's. */
    /** A phone call of the carrier's, not this app's, is active. */
    private fun phoneCallActive() = shell("dumpsys telecom").lineSequence().any { it.trimStart().startsWith("[Call id=") && "state=ACTIVE," in it && "self_mng" !in it }

    private fun telecomHasACall(state: String? = "ACTIVE") = shell("dumpsys telecom").lineSequence().any {
        it.trimStart().startsWith("[Call id=") && (state == null || "state=$state," in it) && "tpac=ComponentInfo{${context.packageName}/" in it && "self_mng" in it
    }

    private fun <T> onMain(body: suspend () -> T): T = runBlocking { withContext(Dispatchers.Main) { body() } }

    private fun <T : Any> until(what: String, within: Long = 15_000, value: () -> T?): T {
        val deadline = SystemClock.elapsedRealtime() + within
        while (true) {
            value()?.let { return it }
            check(SystemClock.elapsedRealtime() < deadline) { "waited for $what" }
            SystemClock.sleep(100)
        }
    }

    private fun waitUntil(what: String, within: Long = 15_000, condition: () -> Boolean) { until(what, within) { if (condition()) Unit else null } }

    private companion object {
        const val CHANNEL = "0123456789abcdef0123456789abcdef"
    }
}

/** The engine's voice calls, invented: a join goes through at once; whether the microphone is open is all it keeps, with counts. */
private class PhoneVoice : VoiceCalls {
    val joins = AtomicInteger()
    val leaves = AtomicInteger()
    @Volatile var microphoneOpen = false
        private set
    @Volatile private var view: CallView? = null
    @Volatile var held = false
        private set
    @Volatile private var muted = false

    override fun voiceJoin(channelId: String, micAllowed: Boolean) {
        joins.incrementAndGet()
        muted = !micAllowed
        view = CallView(CallPhase.Live, connected = true, mic = if (micAllowed) MicView.On else MicView.Off, ended = false, paused = false)
        open()
    }

    override fun voiceLeave() {
        leaves.incrementAndGet()
        view = null
        microphoneOpen = false
    }

    override fun voiceMute(on: Boolean) {
        muted = on
        view = view?.copy(mic = if (on) MicView.Muted else MicView.On)
        open()
    }

    override fun voiceDeafen(on: Boolean) {}

    override fun voiceInterrupted(on: Boolean) {
        held = on
        view = view?.copy(paused = on)
        open()
    }

    override fun voiceRouteChanged() {}
    override fun callView(): CallView? = view

    fun endsByItself() {
        microphoneOpen = false
        view = view?.copy(phase = CallPhase.Ended, ended = true)
    }

    private fun open() { microphoneOpen = view?.let { !it.ended } == true && !muted && !held }
}
