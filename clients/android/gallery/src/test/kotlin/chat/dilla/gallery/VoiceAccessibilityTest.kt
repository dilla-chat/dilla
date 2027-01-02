package chat.dilla.gallery

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.performClick
import chat.dilla.components.CallBarView
import chat.dilla.model.CallBar
import chat.dilla.model.CallBarState
import chat.dilla.model.CallPlace
import chat.dilla.model.Mic
import chat.dilla.model.TrustStop
import chat.dilla.voice.Door
import chat.dilla.voice.RoomAction
import chat.dilla.voice.RoomBanner
import chat.dilla.voice.RoomEnd
import chat.dilla.voice.RoomScreen
import chat.dilla.voice.RoomState
import chat.dilla.voice.VoicePreviewScreen
import chat.dilla.voice.VoicePreviewState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** What TalkBack is given in the voice pages: one node a person, states on the toggles, quiet changes, and no button that leads nowhere. */
class VoiceAccessibilityTest : OnPhone(voice) {
    private val asked = mutableListOf<RoomAction>()
    private var shown by mutableStateOf(roomOfFive)
    private fun room(state: RoomState, test: () -> Unit) {
        asked.clear()
        shown = state
        show({ RoomScreen(shown) { asked += it } }, test = test)
    }
    private fun preview(state: VoicePreviewState, test: () -> Unit) = show({ VoicePreviewScreen(state) {} }, test = test)

    private fun speech() = stops().map { it.speech().joinToString(" · ") }
    private fun named(name: String): SemanticsNode = stops().single { it.config.getOrNull(SemanticsProperties.ContentDescription)?.joinToString() == name }
    private val SemanticsNode.state: String? get() = config.getOrNull(SemanticsProperties.StateDescription)
    private fun change(to: RoomState) {
        compose.runOnIdle { shown = to }
        compose.waitForIdle()
    }

    @Test fun eachPersonIsOneNodeAndHowTheyAreIsItsState() = room(roomOfFive) {
        assertEquals("speaking", named("Mira").state)
        assertEquals("muted", named("Björn").state)
        assertEquals("deafened", named("Lin").state)
        assertEquals("you", named("Ada").state)
    }

    @Test fun whoSpeaksChangesTheStateAloneAndIsToldToNobody() = room(roomOfFive) {
        assertEquals("speaking", named("Mira").state)
        change(roomOfFive.copy(people = roomOfFive.people.map { if (it.person.name == "Mira") it.copy(speaking = false) else it }))
        assertEquals(null, named("Mira").state)
        assertEquals("the same name", "Mira", named("Mira").config.getOrNull(SemanticsProperties.ContentDescription)?.joinToString())
        assertEquals(null, named("Mira").config.getOrNull(SemanticsProperties.LiveRegion))
        assertTrue(parts().none { it.config.getOrNull(SemanticsProperties.LiveRegion) != null && it.config.getOrNull(SemanticsProperties.Text).orEmpty().any { text -> "Mira" in text.text } })
    }

    @Test fun aModeratorsMuteIsSaidOfThePersonAndTheButtonIsOff() = room(
        roomOfFive.copy(dock = roomOfFive.dock.copy(mic = Mic.MutedByModerator), people = roomOfFive.people.map { if (it.person.name == "Björn") it.copy(mutedByModerator = true) else it }),
    ) {
        assertEquals("muted by a moderator", named("Björn").state)
        assertEquals("you · muted by a moderator", named("Ada").state)
        assertTrue("${speech()}", androidx.compose.ui.semantics.SemanticsProperties.Disabled in named("Muted by a moderator").config)
    }

    @Test fun muteAndDeafenSayHowThingsAre() = room(roomOfFive) {
        assertEquals("microphone on", named("Mute").state)
        assertEquals("Off", named("Deafen").state)
        change(roomOfFive.copy(dock = roomOfFive.dock.copy(mic = Mic.Muted, deafened = true)))
        assertEquals("muted", named("Unmute").state)
        assertEquals("deafened", named("Undeafen").state)
    }

    @Test fun underAModeratorsDeafenTheHeadsetIsNoButton() = room(roomOfFive.copy(dock = roomOfFive.dock.copy(deafened = true, deafenedByModerator = true))) {
        assertTrue("${speech()}", isOff("Undeafen"))
    }

    @Test fun whatIsNotThePersonsToSwitchIsOff() {
        room(roomOfFive.copy(dock = roomOfFive.dock.copy(mic = Mic.Muted, deafened = true, deafenedByModerator = true))) {
            assertTrue("${speech()}", SemanticsProperties.Disabled in named("Unmute").config)
        }
        // Without a microphone the button stays: it says why.
        room(roomOfFive.copy(dock = roomOfFive.dock.copy(mic = Mic.Off))) { assertTrue("${speech()}", SemanticsProperties.Disabled !in named("Mic off").config) }
        for (locked in listOf(true, false)) show({ CallBarView(CallBar(CallPlace.Room("Lounge", "Midgard Crew"), null, CallBarState.Muted, micLocked = locked), {}) }) {
            assertEquals("$locked", locked, SemanticsProperties.Disabled in named("Unmute").config)
        }
    }

    @Test fun aRouteWithNoNameStillHasAWord() {
        val other = chat.dilla.model.Output("u", chat.dilla.model.OutputKind.Other, null, inUse = true)
        room(roomOfFive.copy(dock = roomOfFive.dock.copy(output = chat.dilla.model.OutputKind.Other), sheet = chat.dilla.voice.RoomSheet.Outputs(listOf(other)))) {
            assertTrue("${speech()}", speech().any { it.startsWith("Sound output") && "in use" in it })
        }
        room(roomOfFive.copy(dock = roomOfFive.dock.copy(output = chat.dilla.model.OutputKind.Other))) { assertTrue("${speech()}", speech().none { "Headset" in it } && "Sound output" in speech()) }
    }

    @Test fun aRefusedResumeIsTold() {
        val held = roomOfFive.copy(banner = RoomBanner.OnHoldForPhoneCall, paused = true)
        room(held) {
            fun told() = parts().filter { it.config.getOrNull(SemanticsProperties.LiveRegion) == LiveRegionMode.Polite && it.size.height <= it.density }
                .joinToString("") { it.config.getOrNull(SemanticsProperties.Text).orEmpty().joinToString() }
            assertEquals("", told())
            change(held.copy(resumeRefused = 1))
            assertEquals("On hold during your phone call", told())
        }
    }

    @Test fun theCountAtTheHeadersEndKeepsOffTheEdge() = room(roomOfFive) {
        val count = parts().single { node -> node.config.getOrNull(SemanticsProperties.Text).orEmpty().any { it.text == "5 here" } }
        assertTrue("${count.boundsInRoot}", count.boundsInRoot.right <= (412 - 12) * count.density)
    }

    @Test fun theOutputsAreOneGroupOfRadioButtons() {
        show({ RoomScreen(outputsSheet) {} }) {
            val rows = stops().filter { it.config.getOrNull(SemanticsProperties.Role) == Role.RadioButton }
            assertEquals("${speech()}", 3, rows.size)
            assertEquals(listOf(true, false, false), rows.map { it.config.getOrNull(SemanticsProperties.Selected) })
            assertTrue(rows.all { row -> generateSequence(row.parent) { it.parent }.any { SemanticsProperties.SelectableGroup in it.config } })
        }
    }

    @Test fun aBannerIsAPoliteLiveRegion() = room(roomOfFive.copy(banner = RoomBanner.Weak(180))) {
        val banner = parts().filter { it.config.getOrNull(SemanticsProperties.LiveRegion) == LiveRegionMode.Polite && it.speech().any { words -> "Weak connection" in words } }
        assertTrue("${speech()}", banner.isNotEmpty())
    }

    @Test fun anEndTakesTheFocusToItsHeading() = room(roomOfFive) {
        change(roomOfFive.copy(end = RoomEnd.Lost))
        val focused = parts().filter { it.config.getOrNull(SemanticsProperties.Focused) == true }
        assertEquals(1, focused.size)
        assertTrue(SemanticsProperties.Heading in focused.single().config)
    }

    @Test fun theHoldsBannerOffersToGoOn() = room(roomOfFive.copy(banner = RoomBanner.OnHoldForPhoneCall, paused = true)) {
        button("Continue").performClick()
        // Again, while the phone settles: the button stays as long as the hold does (later than a double tap).
        org.robolectric.shadows.ShadowSystemClock.advanceBy(java.time.Duration.ofSeconds(1))
        button("Continue").performClick()
        assertEquals(listOf<RoomAction>(RoomAction.Resume, RoomAction.Resume), asked)
    }

    /** What has no page yet is not drawn: no button that does nothing. */
    @Test fun aButtonWhosePageIsNotThereIsNotDrawn() {
        preview(preview.copy(door = Door.HeldBack(TrustStop.PersonChanged("Mira")), offers = emptySet())) { assertTrue("${speech()}", speech().none { it == "Compare" }) }
        preview(preview.copy(door = Door.NetworkBlocks("chat.example.org"), offers = emptySet())) { assertTrue("${speech()}", speech().none { it == "Contact the host" } && speech().any { "Try again" in it }) }
        room(roomOfFive.copy(sheet = bjornsMenu, offers = emptySet())) {
            assertTrue("${speech()}", speech().none { it == "Profile" || it == "Message" || it == "Block" } && speech().any { "Mute for me" in it })
        }
        room(roomOfFive.copy(banner = RoomBanner.Moved("Lounge"), offers = emptySet())) { assertTrue("${speech()}", speech().none { "Back to Lounge" == it }) }
        room(roomOfFive.copy(banner = RoomBanner.PausedSafetyNumber("Mira"), paused = true, offers = emptySet())) { assertTrue("${speech()}", speech().none { it == "Compare" }) }
    }

    private val outputsSheet = roomOfFive.copy(sheet = chat.dilla.voice.RoomSheet.Outputs(listOf(
        chat.dilla.model.Output("s", chat.dilla.model.OutputKind.Speaker, null, inUse = true),
        chat.dilla.model.Output("e", chat.dilla.model.OutputKind.Earpiece, null, inUse = false),
        chat.dilla.model.Output("u", chat.dilla.model.OutputKind.Other, "USB audio", inUse = false),
    )))
}
