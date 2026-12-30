package chat.dilla.gallery

import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.test.hasText
import chat.dilla.model.NotifyChoice
import chat.dilla.you.DiagnosticsScreen
import chat.dilla.you.LockScreenCalls
import chat.dilla.you.NotificationSettingsAction
import chat.dilla.you.NotificationSettingsScreen
import chat.dilla.you.PrivacyAction
import chat.dilla.you.PrivacyScreen
import chat.dilla.you.StorageAction
import chat.dilla.you.StorageScreen
import chat.dilla.you.AboutScreen
import chat.dilla.you.SafetyNumbersAction
import chat.dilla.you.SafetyNumbersScreen
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The app's settings: voice, appearance, privacy, safety numbers, about, storage, diagnostics, notifications. */
class SettingsTest : OnPhone(you) {
    private fun speech() = stops().map { it.speech().joinToString(" · ") }
    private fun says(words: String) = speech().any { words in it }
    private fun stop(said: String): SemanticsNode = stops().first { it.speech().joinToString(" · ") == said }
    private val asked = mutableListOf<Any>()

    /** Every switch says On or Off, in a word that is seen and that is spoken, and it is what the switch is. */
    @Test fun aSwitchSaysOnOrOff() {
        for (id in listOf("M-2.2", "M-3.1", "M-1.3", "I-2.1")) open(id) {
            val switches = parts().filter { it.config.getOrNull(SemanticsProperties.Role) == Role.Switch }
            assertTrue("$id has switches", switches.isNotEmpty())
            for (switch in switches) {
                val on = switch.config.getOrNull(SemanticsProperties.ToggleableState) == ToggleableState.On
                val word = if (on) "On" else "Off"
                assertEquals("$id", word, switch.config.getOrNull(SemanticsProperties.StateDescription))
                assertTrue("$id: $word seen", compose.onAllNodes(hasText(word), useUnmergedTree = true).fetchSemanticsNodes().any { it.boundsInRoot.overlaps(switch.boundsInRoot) })
            }
        }
    }

    /** With the largest letters what a row holds goes under its name, at its start. */
    @Test fun aHintMovesUnderItsRowAtTheLargestText() = open("410-2.1", text = 2f) {
        val title = compose.onAllNodes(hasText("Sign-in"), useUnmergedTree = true).fetchSemanticsNodes().first().boundsInRoot
        val hint = compose.onAllNodes(hasText("8 of 10 codes left"), useUnmergedTree = true).fetchSemanticsNodes().first().boundsInRoot
        assertTrue("$hint under $title", hint.top >= title.bottom - 1 && kotlin.math.abs(hint.left - title.left) < 2)
    }

    /** What may go to the host names nobody: no handle, no server, no device, no instance. */
    @Test fun diagnosticsNameNobody() = show({ DiagnosticsScreen(diagnostics) {} }) {
        val all = parts().flatMap { it.speech() }.joinToString(" ")
        assertTrue(all, says("State · connected · 24 ms") && says("Node · eu-north-2") && says("Voice · idle") && says("E_STORE · today 19:58") && says("Copy for the host"))
        val names = Cast.people.flatMap { listOf(it.name, "@${it.handle}") } + listOf(Cast.midgard.name, Cast.Hosts.midgard, Cast.Hosts.bridgeWatch, Cast.Devices.phone, Cast.Devices.laptop)
        assertTrue(all, names.none { it in all })
    }

    /** The row about calls over the lock screen is there only where the system asks for it. */
    @Test fun theLockScreenRowIsThereOnlyWhenAsked() {
        show({ NotificationSettingsScreen(notifications) {} }) { assertTrue("${speech()}", !says("Show calls on the lock screen")) }
        show({ NotificationSettingsScreen(notifications.copy(lockScreenCalls = LockScreenCalls.Off)) { asked += it } }) {
            assertTrue("${speech()}", speech().any { it.startsWith("Show calls on the lock screen · Android lets Dilla show a ringing call over the lock screen only if you allow it.") && it.endsWith(" · Off") })
            stops().first { it.speech().joinToString(" · ").startsWith("Show calls on the lock screen") }.press()
            assertEquals(listOf<Any>(NotificationSettingsAction.LockScreenSettings), asked)
        }
    }

    /** Do not disturb and a refusal of the system say what still works, with the way out; the choices are the person's. */
    @Test fun notificationsSayWhatWorks() {
        open("I-2.1") {
            assertTrue("${speech()}", says("Do not disturb is on") && says("Turn off") && says("Midgard Crew · Notify me for"))
            assertTrue("${speech()}", stops().any { it.speech().firstOrNull() == "Mentions" && it.config.getOrNull(SemanticsProperties.Selected) == true })
        }
        show({ NotificationSettingsScreen(notifications.copy(doNotDisturb = false, blockedBySystem = true)) { asked += it } }) {
            assertTrue("${speech()}", says("Blocked by the system.") && says("Dilla works without them"))
            stops().first { it.speech().firstOrNull() == "Settings" }.press()
            stops().last { it.speech().firstOrNull() == "Nothing" }.press()
            assertEquals(listOf<Any>(NotificationSettingsAction.SystemSettings, NotificationSettingsAction.Direct(NotifyChoice.Nothing)), asked)
        }
    }

    /** Link previews stay off until the person turns them on: the page says what turning them on does. */
    @Test fun previewsStayOffUntilChosen() = show({ PrivacyScreen(privacy) { asked += it } }) {
        assertTrue("${speech()}", says("Preview links I write") && says("Off") && says("Blocked people can’t ring you"))
        assertTrue("${speech()}", says("Tor · @tor") && speech().count { it == "Unblock" } == 2)
        stops().first { it.speech().firstOrNull() == "Preview links I write" }.press()
        assertEquals(listOf<Any>(PrivacyAction.Previews(true)), asked)
    }

    /** Old messages may not come back: freeing them asks first. Pictures are fetched again, and go at once. */
    @Test fun freeingOldMessagesAsksFirst() {
        show({ StorageScreen(storage) { asked += it } }) {
            assertTrue("${speech()}", says("412 MB · used by Dilla on this phone") && says("chat.midgard.example · 380 MB"))
            stops().filter { it.speech().firstOrNull() == "Free" }.forEach { it.press() }
            assertEquals(listOf<Any>(StorageAction.FreePictures, StorageAction.FreeOld), asked)
        }
        asked.clear()
        show({ StorageScreen(storage.copy(askOld = true)) { asked += it } }) {
            assertTrue("${speech()}", says("They may not come back: only your own backup holds them."))
            button("Free").fetchSemanticsNode().press()
            assertEquals(listOf<Any>(StorageAction.FreeOldForGood), asked)
        }
    }

    @Test fun safetyNumbersSayEachState() = show({ SafetyNumbersScreen(safetyNumbers) { asked += it } }) {
        for (row in listOf("Mira · Safety number changed", "Björn · Verified", "Sam · Not compared yet", "Kari · First seen here — not verified")) assertTrue("$row in ${speech()}", says(row))
        assertEquals("all but the verified one", 4, speech().count { it == "Compare" })
        stops().first { it.speech().firstOrNull() == "Compare" }.press()
        assertEquals(listOf<Any>(SafetyNumbersAction.Compare(idOf(Cast.mira.id))), asked)
    }

    @Test fun aboutSaysWhetherTheHostCanBeReached() {
        show({ AboutScreen(about) {} }) { assertTrue("${speech()}", says("Version · 1.0 (412)") && says("chat.midgard.example · connected") && says("The host has given no contact.")) }
        show({ AboutScreen(about.copy(contact = Cast.Secrets.contact)) {} }) { assertTrue("${speech()}", says("Contact the host · host@midgard.example") && !says("given no contact")) }
    }
}
