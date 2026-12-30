package chat.dilla.gallery

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.performClick
import chat.dilla.home.VoicePerson
import chat.dilla.model.DockAction
import chat.dilla.model.Mic
import chat.dilla.model.TrustStop
import chat.dilla.voice.Door
import chat.dilla.voice.PreviewAction
import chat.dilla.voice.RoomAction
import chat.dilla.voice.RoomScreen
import chat.dilla.voice.RoomSheet
import chat.dilla.voice.RoomState
import chat.dilla.voice.VoicePreviewScreen
import chat.dilla.voice.VoicePreviewState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Before joining a voice channel, and inside it. */
class VoiceTest : OnPhone(voice) {
    private fun speech() = stops().map { it.speech().joinToString(" · ") }
    private fun says(words: String) = speech().any { words in it }
    private val asked = mutableListOf<Any>()
    private var shownRoom by mutableStateOf(roomOfFive)
    private fun room(state: RoomState, width: Int = 412, height: Int = 915, text: Float = 1f, test: () -> Unit) {
        asked.clear()
        shownRoom = state
        show({ RoomScreen(shownRoom) { asked += it } }, width, height, text, test = test)
    }
    private fun preview(state: VoicePreviewState, test: () -> Unit) {
        asked.clear()
        show({ VoicePreviewScreen(state) { asked += it } }, test = test)
    }

    @Test fun whoIsHereIsSaidBeforeJoining() = preview(preview) {
        assertTrue("${speech()}", says("Mira, Sam and Björn are here") && says("Opening this channel sends nothing. Your microphone turns on when you join.") && says("Sam · sharing a screen") && says("Björn · muted"))
        button("Join voice").performClick()
        assertEquals(listOf<Any>(PreviewAction.Join), asked)
    }
    @Test fun everyDoorSaysWhy() {
        preview(preview.copy(people = emptyList())) { assertTrue("${speech()}", says("Nobody is here yet")) }
        preview(preview.copy(door = Door.Full(12, 12))) { assertTrue("${speech()}", says("This voice is full.") && says("12 of 12 are here. A place opens when someone leaves.") && isOff("Join voice")) }
        preview(preview.copy(door = Door.HeldBack(TrustStop.PersonChanged("Mira")))) {
            assertTrue("${speech()}", says("Mira’s safety number changed. Compare safety numbers in Privacy before joining.") && isOff("Join voice"))
            button("Compare").performClick()
            assertEquals(listOf<Any>(PreviewAction.Compare), asked)
        }
        preview(preview.copy(door = Door.HeldBack(TrustStop.LeafFailed))) { assertTrue("${speech()}", says("A device in this voice failed the identity check. Joining is paused until it is removed.") && speech().none { it == "Compare" } && isOff("Join voice")) }
        preview(preview.copy(door = Door.NetworkBlocks(Cast.Hosts.midgard))) {
            assertTrue("${speech()}", says("Calls can’t get through on this network") && says("Whether one gets through depends on how chat.midgard.example is set up."))
            button("Try again").performClick()
            button("Contact the host").performClick()
            assertEquals(listOf<Any>(PreviewAction.TryAgain, PreviewAction.ContactHost), asked)
        }
        preview(preview.copy(door = Door.Gone)) { assertTrue("${speech()}", says("That voice channel is gone, or you can no longer see it.") && says("Back to Midgard Crew")) }
        preview(preview.copy(door = Door.Open(failed = true))) { assertTrue("${speech()}", says("Could not join voice. Try again.")) }
        preview(preview.copy(door = Door.Open(leaves = "Harbour"))) { assertTrue("${speech()}", says("Join voice · leaves Harbour")) }
    }

    /** In every state, at the largest text, on a small phone and on its side. */
    @Test fun leaveIsAlwaysThere() {
        for ((width, height, text) in listOf(Triple(412, 915, 1f), Triple(360, 640, 2f), Triple(915, 412, 1f), Triple(640, 360, 2f))) for (state in listOf(roomOfFive, roomOfFive.copy(people = roomOfFive.people.take(1)), roomOfFive.copy(people = roomOfFive.people + roomOfFive.people.map { it.copy(person = it.person.copy(id = idOf(it.person.id.id + "2"))) }))) room(state, width, height, text) {
            val leave = stops().singleOrNull { it.speech().firstOrNull() == "Leave" } ?: error("$width x $height at $text, ${state.sheet}: ${speech()}")
            assertTrue("$width x $height at $text: ${leave.boundsInRoot}", leave.boundsInRoot.bottom <= height * leave.density + 1 && leave.boundsInRoot.height > 0)
        }
    }
    @Test fun theRoomIsAListAtLargeText() {
        for (text in listOf(1f, 1.5f)) room(roomOfFive, text = text) {
            val mira = stops().first { it.speech().firstOrNull()?.startsWith("Mira") == true }.boundsInRoot
            val bjorn = stops().first { it.speech().firstOrNull()?.startsWith("Björn") == true }.boundsInRoot
            assertEquals("at $text", text >= 1.5f, bjorn.top >= mira.bottom - 1 && bjorn.left <= mira.left + 1)
        }
    }
    @Test fun mutedReadsMutedEverywhere() = room(roomOfFive.copy(dock = roomOfFive.dock.copy(mic = Mic.Muted), people = roomOfFive.people.map { if (it.isYou) it.copy(microphoneOff = true) else it })) {
        assertTrue("${speech()}", says("Björn · muted") && says("Lin · deafened") && says("Unmute") && says("Ada · you · muted"))
        button("Unmute").performClick()
        assertEquals(listOf<Any>(RoomAction.Dock(DockAction.Unmute)), asked)
    }
    /** User volume and Mute for me are for somebody else in the call. */
    @Test fun aPersonsMenuIsForOthers() {
        room(roomOfFive.copy(sheet = bjornsMenu)) {
            assertTrue("${speech()}", says("User volume") && says("Mute for me") && says("Profile") && says("Message") && says("Block"))
            button("Mute for me").performClick()
            assertEquals(listOf<Any>(RoomAction.MuteForMe(bjornsMenu.person.person.id, true)), asked)
        }
        room(roomOfFive.copy(sheet = RoomSheet.PersonMenu(roomOfFive.people.last(), 100, false))) {
            assertTrue("${speech()}", !says("User volume") && !says("Mute for me") && says("Profile") && speech().none { it == "Block" })
        }
    }
    @Test fun theRoomSaysWhoIsHereAndHowItIsConnected() = room(roomOfFive) {
        assertTrue("${speech()}", says("Lounge · Voice connected · 24 ms") && says("5 here") && says("Sam · idle"))
    }
    @Test fun aloneTheRoomSaysSo() = room(roomOfFive.copy(people = roomOfFive.people.filter { it.isYou })) { assertTrue("${speech()}", says("Nobody else is here yet.")) }
    @Test fun aTapOnSomebodyOpensTheirMenu() = room(roomOfFive) {
        stops().first { it.speech().firstOrNull()?.startsWith("Björn") == true }.press()
        compose.waitForIdle()
        assertEquals(listOf<Any>(RoomAction.OpenPerson(bjornsMenu.person.person.id)), asked)
    }
    @Test fun theSoundGoesWhereItIsPut() = room(roomOfFive) {
        button("Speaker").performClick()
        assertEquals(listOf<Any>(RoomAction.Dock(DockAction.ChooseOutput)), asked)
    }

    /** Connected, connected before a ping is known, and not connected: three, and none for another. */
    @Test fun theHeaderSaysOnlyWhatIsKnown() {
        room(roomOfFive) { assertTrue("${speech()}", says("Lounge · Voice connected · 24 ms · 5 here")) }
        room(roomOfFive.copy(ping = null)) { assertTrue("${speech()}", says("Lounge · Voice connected · 5 here") && !says("Not connected")) }
        room(roomOfFive.copy(ping = null, connected = false)) { assertTrue("${speech()}", says("Lounge · Not connected · 5 here")) }
    }
    /** Somebody who left the call while their menu was open is somebody in no call. */
    @Test fun whoLeftTheCallHasNoVolume() = room(roomOfFive.copy(people = roomOfFive.people.filterNot { it.person.name == "Björn" }, sheet = bjornsMenu)) {
        assertTrue("${speech()}", !says("User volume") && !says("Mute for me") && says("Profile") && says("Message") && says("Block"))
    }
    /** Before the voice list has come nobody is said to be there, nor anybody. */
    @Test fun whoIsHereIsNotGuessed() = preview(preview.copy(people = null)) {
        assertTrue("${speech()}", !says("Nobody is here yet") && !says("are here") && !says("is here") && says("Join voice"))
    }
    /** One's own face says what the dock says: the two cannot differ. */
    @Test fun theOwnFaceFollowsTheDock() {
        room(roomOfFive.copy(dock = roomOfFive.dock.copy(mic = Mic.Muted))) { assertTrue("${speech()}", says("Ada · you · muted")) }
        room(roomOfFive.copy(dock = roomOfFive.dock.copy(deafened = true))) { assertTrue("${speech()}", says("Ada · you · deafened")) }
    }
}

