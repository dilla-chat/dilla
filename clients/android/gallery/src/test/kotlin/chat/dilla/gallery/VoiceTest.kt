package chat.dilla.gallery

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.performClick
import chat.dilla.home.VoicePerson
import chat.dilla.model.DockAction
import chat.dilla.model.Mic
import chat.dilla.model.TrustStop
import chat.dilla.voice.Door
import chat.dilla.voice.PreviewAction
import chat.dilla.voice.RoomAction
import chat.dilla.voice.RoomBanner
import chat.dilla.voice.RoomEnd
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
    /** All fourteen, each with the board's words, and the header as the board has it. */
    @Test fun everyBannerHasItsWords() {
        val banners = listOf(
            RoomBanner.SharingRuns("Sam", "1080p60", 3) to listOf("Sam is sharing a screen · 1080p60 · 3 watching", "Watch"),
            RoomBanner.ShareStarted("Sam", "1080p60") to listOf("Sam started sharing a screen · 1080p60", "Watch"),
            RoomBanner.ShareOnMobileData("Sam") to listOf("Sam is sharing a screen · Watching uses mobile data", "Watch"),
            RoomBanner.ShareEnded("Sam") to listOf("Sam stopped sharing."),
            RoomBanner.SharerLeft("Sam") to listOf("Sam left Lounge, so the share has ended."),
            RoomBanner.Weak(180) to listOf("Weak connection · Voice comes first. The picture is shown in lower quality.", "Lounge · Weak connection · 180 ms"),
            RoomBanner.Rejoining to listOf("Rejoining Lounge. This can take up to 30 seconds.", "Lounge · Connecting…"),
            RoomBanner.Moved("Lounge") to listOf("A moderator moved you to Lounge.", "Back to Lounge"),
            RoomBanner.MutedByModerator to listOf("Muted by a moderator · You can listen. Only a moderator can unmute you."),
            RoomBanner.NoMicrophone to listOf("No microphone found. You can listen."),
            RoomBanner.MicrophoneBlocked to listOf("The microphone is blocked. You can listen; allow Dilla to use the microphone in the system settings to talk.", "Settings"),
            RoomBanner.PausedSafetyNumber("Mira") to listOf("Mira’s safety number changed, so this call is paused for you: nothing you say is sent and nothing is played. Compare safety numbers in Privacy to continue, or wait until Mira leaves.", "Compare", "Lounge · Call paused"),
            RoomBanner.PausedUncheckedDevice to listOf("A device in this call could not be checked yet, so this call is paused for you: nothing you say is sent and nothing is played. It continues once the check is done.", "Lounge · Call paused"),
            RoomBanner.OnHoldForPhoneCall to listOf("On hold during your phone call · Nothing you say is sent and nothing is played here until it ends.", "Lounge · Call paused"),
        )
        assertEquals(14, banners.size)
        for ((banner, words) in banners) room(roomOfFive.copy(banner = banner, paused = banner.pauses)) {
            for (word in words) assertTrue("$banner: $word in ${speech()}", says(word))
            val leave = stops().single { it.speech().firstOrNull() == "Leave" }
            assertTrue("$banner keeps Leave", leave.boundsInRoot.height > 0)
        }
    }
    @Test fun aBannersButtonDoesWhatItSays() {
        for ((banner, button, action) in listOf(
            Triple(RoomBanner.SharingRuns("Sam", "1080p60", 3), "Watch", RoomAction.Watch), Triple(RoomBanner.Moved("Lounge"), "Back to Lounge", RoomAction.GoBack),
            Triple(RoomBanner.MicrophoneBlocked, "Settings", RoomAction.OpenSettings), Triple(RoomBanner.PausedSafetyNumber("Mira"), "Compare", RoomAction.Compare),
        )) room(roomOfFive.copy(banner = banner)) {
            button(button).performClick()
            assertEquals(listOf<Any>(action), asked)
        }
    }
    /** The call is over for this phone: why, what can be done, and no dock. */
    @Test fun everyEndSaysWhy() {
        for ((end, words) in listOf(
            RoomEnd.Lost to listOf("The connection was lost", "This phone is no longer in Lounge and sends nothing. The others may still be there.", "Rejoin Lounge", "Close"),
            RoomEnd.Closed to listOf("This call has ended", "Lounge was closed for everyone.", "Close"),
            RoomEnd.TakenOver("Ada’s MacBook") to listOf("Voice moved to your other device.", "This phone left Lounge. You are still in the call on Ada’s MacBook.", "Move it back to this phone", "Close"),
            RoomEnd.Disconnected to listOf("A moderator disconnected you.", "You are no longer in Lounge.", "Close"),
            RoomEnd.Removed to listOf("You are no longer in Midgard Crew.", "The call ended for you with it.", "Dismiss"),
        )) room(roomOfFive.copy(end = end)) {
            for (word in words) assertTrue("$end: $word in ${speech()}", says(word))
            assertTrue("$end: ${speech()}", says("Lounge · Not connected") && speech().none { it == "Leave" || it == "Mute" || Regex("\\d+ here").containsMatchIn(it) } && !says("Mira"))
        }
        room(roomOfFive.copy(end = RoomEnd.Lost)) {
            button("Rejoin Lounge").performClick()
            button("Close").performClick()
            assertEquals(listOf<Any>(RoomAction.Rejoin, RoomAction.Close), asked)
        }
    }
    /** Who comes and goes is told while there are five at most; with more, only on request. Never who speaks or is muted. */
    @Test fun fiveJoiningAreSpokenAndASixthIsNot() {
        val alone = roomOfFive.copy(people = roomOfFive.people.filter { it.isYou })
        val others = roomOfFive.people.filterNot { it.isYou } + VoicePerson(Cast.edda.person())
        room(alone) {
            var now = alone
            for ((at, person) in others.withIndex()) {
                now = now.copy(people = now.people + person)
                compose.runOnIdle { shownRoom = now }
                compose.waitForIdle()
                val told = heard()
                if (now.people.size <= 5) assertEquals("joining ${now.people.size}", "${person.person.name} joined.", told) else assertTrue("the sixth is not told: $told", "${person.person.name} joined." != told)
                compose.mainClock.advanceTimeBy(10_000)
            }
            compose.runOnIdle { shownRoom = now.copy(people = now.people.map { if (it.person.name == "Mira") it.copy(speaking = false, microphoneOff = true) else it }) }
            compose.waitForIdle()
            assertTrue("a change of who speaks or is muted is not told", heard().isEmpty() || "Mira" !in heard())
        }
        room(roomOfFive) {
            compose.runOnIdle { shownRoom = roomOfFive.copy(people = roomOfFive.people.filterNot { it.person.name == "Sam" }) }
            compose.waitForIdle()
            assertEquals("Sam left.", heard())
        }
    }
    /** One's own microphone is told as it changes, as T-413 says. */
    @Test fun theMicrophoneIsToldAsItChanges() = room(roomOfFive) {
        compose.runOnIdle { shownRoom = roomOfFive.copy(dock = roomOfFive.dock.copy(mic = Mic.Muted)) }
        compose.waitForIdle()
        assertEquals("Microphone muted.", heard())
        compose.mainClock.advanceTimeBy(10_000)
        compose.runOnIdle { shownRoom = roomOfFive }
        compose.waitForIdle()
        assertEquals("Microphone on.", heard())
    }
    /** What the room's live region says now. */
    private fun heard(): String = parts().filter { it.config.getOrNull(androidx.compose.ui.semantics.SemanticsProperties.LiveRegion) != null && it.size.height <= it.density }.joinToString("") { it.config.getOrNull(androidx.compose.ui.semantics.SemanticsProperties.Text).orEmpty().joinToString() }

    /** An end whose reason the engine does not give claims none, and offers only Close. */
    @Test fun anEndWithoutAReasonClaimsNone() = room(roomOfFive.copy(end = RoomEnd.Over)) {
        assertTrue("${speech()}", says("This call has ended") && says("This phone is no longer in Lounge and sends nothing. The others may still be there.") && !says("connection was lost") && !says("Rejoin") && says("Close"))
    }
    /** Not connected, rejoining or paused, the room tells nobody; the first list after that is where it begins again. */
    @Test fun nothingIsToldWhileTheCallIsNotWhole() {
        val rejoining = roomOfFive.copy(banner = RoomBanner.Rejoining)
        room(roomOfFive) {
            compose.runOnIdle { shownRoom = rejoining }
            compose.waitForIdle()
            compose.runOnIdle { shownRoom = rejoining.copy(people = rejoining.people + VoicePerson(Cast.edda.person())) }
            compose.waitForIdle()
            assertEquals("", heard())
            compose.runOnIdle { shownRoom = rejoining.copy(banner = null, people = rejoining.people.filterNot { it.person.name == "Lin" } + VoicePerson(Cast.edda.person())) }
            compose.waitForIdle()
            assertEquals("nobody is told to have joined or left after a rejoin", "", heard())
        }
        val paused = roomOfFive.copy(banner = RoomBanner.OnHoldForPhoneCall, paused = true)
        room(paused) {
            compose.runOnIdle { shownRoom = paused.copy(people = paused.people.filterNot { it.person.name == "Sam" }) }
            compose.waitForIdle()
            assertEquals("", heard())
        }
    }
    /** A microphone that is lost or refused says only its banner. */
    @Test fun aLostMicrophoneSaysOnlyItsBanner() {
        for (banner in listOf(RoomBanner.NoMicrophone, RoomBanner.MicrophoneBlocked)) room(roomOfFive) {
            compose.runOnIdle { shownRoom = roomOfFive.copy(banner = banner, dock = roomOfFive.dock.copy(mic = Mic.Off)) }
            compose.waitForIdle()
            assertTrue("$banner: ${heard()}", "Microphone muted." !in heard())
        }
    }

    private val RoomBanner.pauses get() = this is RoomBanner.PausedSafetyNumber || this == RoomBanner.PausedUncheckedDevice || this == RoomBanner.OnHoldForPhoneCall
    private fun watchingRoom(stage: chat.dilla.voice.Stage.Watching = watching) = roomOfFive.copy(stage = stage)

    /** Nothing is watched until a tap: a share that starts is only offered. */
    @Test fun watchingNeverStartsByItself() {
        for (banner in listOf(RoomBanner.SharingRuns("Sam", "1080p60", 3), RoomBanner.ShareStarted("Sam", "1080p60"), RoomBanner.ShareOnMobileData("Sam"))) room(roomOfFive.copy(banner = banner)) {
            compose.mainClock.advanceTimeBy(10_000)
            compose.waitForIdle()
            assertEquals("$banner", emptyList<Any>(), asked.filter { it == RoomAction.Watch || it is RoomAction.OnStage })
            button("Watch").performClick()
            assertEquals(listOf<Any>(RoomAction.Watch), asked)
        }
    }
    @Test fun theStageHasItsVolumeAndTheWayOut() = room(watchingRoom()) {
        assertTrue("${speech()}", says("Stream volume") && says("Stop watching") && says("3 watching"))
        button("Stop watching").performClick()
        assertEquals(listOf<Any>(RoomAction.OnStage(chat.dilla.model.StageAction.Stop)), asked)
        val leave = stops().single { it.speech().firstOrNull() == "Leave" }
        assertTrue("Leave stays while watching", leave.boundsInRoot.height > 0)
    }
    /** Two to choose from: the one on the stage, and the other to tap. */
    @Test fun anotherShareIsPickedByATap() = room(watchingRoom(watching.copy(tiles = listOf(samsScreen, linsScreen)))) {
        assertTrue("${speech()}", says("Sam · screen · on the stage") && says("Lin · screen · tap to watch"))
        button("Lin · screen").performClick()
        assertEquals(listOf<Any>(RoomAction.Pick("lin")), asked)
    }
    @Test fun whatHasNoSoundSaysSo() {
        room(watchingRoom(watching.copy(tiles = listOf(samsScreen.copy(hasSound = false))))) { assertTrue("${speech()}", says("This share has no sound.") && !says("Stream volume")) }
        room(watchingRoom(chat.dilla.voice.Stage.Watching(listOf(mirasCamera), mirasCamera.id, 80))) { assertTrue("${speech()}", says("A camera has no sound of its own.")) }
    }
    /** On its side the picture fills the phone; hidden, its controls are still found by a reader, and zoom has buttons. */
    @Test fun hiddenControlsCanBeFoundByAScreenReader() = room(watchingRoom(watching.copy(controls = false)), 915, 412) {
        assertTrue("${speech()}", says("Show or hide the controls on the picture") && !says("Stop watching"))
        stops().first { it.speech().firstOrNull() == "Show or hide the controls on the picture" }.press()
        compose.waitForIdle()
        assertEquals(listOf<Any>(RoomAction.OnStage(chat.dilla.model.StageAction.ToggleControls)), asked)
    }
    @Test fun zoomHasButtonsForAScreenReader() {
        room(watchingRoom(), 915, 412) {
            assertTrue("${speech()}", says("Zoom in") && says("Stop watching") && says("Back to the room, upright") && says("Make it small and keep watching") && says("Mute"))
            stops().first { it.speech().firstOrNull() == "Zoom in" }.press()
            compose.waitForIdle()
            assertEquals(listOf<Any>(RoomAction.Zoom(2)), asked)
        }
        room(watchingRoom(watching.copy(zoom = 2)), 915, 412) {
            stops().first { it.speech().firstOrNull() == "Zoom out" }.press()
            compose.waitForIdle()
            assertEquals(listOf<Any>(RoomAction.Zoom(1)), asked)
        }
    }
    /** Muted and watching upright, then turned: the picture fills the phone, and both hold. */
    @Test fun turningThePhoneKeepsTheShareAndTheMute() = gallery("id" to "RoomWatch") { scenario ->
        button("Mute").performClick()
        compose.waitForIdle()
        org.robolectric.RuntimeEnvironment.setQualifiers("+land")
        scenario.recreate()
        compose.waitForIdle()
        assertTrue("${speech()}", says("Stop watching") && says("Unmute") && says("Zoom in"))
    }
    /** Who watches is never told: the count changes, and nothing is said. */
    @Test fun whoWatchesIsNeverTold() = room(watchingRoom()) {
        compose.runOnIdle { shownRoom = watchingRoom(watching.copy(tiles = listOf(samsScreen.copy(watchers = 4)))) }
        compose.waitForIdle()
        assertEquals("", heard())
        assertTrue("printed without names", "Sam" !in "${watchingRoom()}")
    }

    /** While a share is watched the system keeps no picture of it among the recent apps; after, it does again. */
    @Test fun aWatchedShareIsCoveredAmongTheRecentApps() {
        val told = mutableListOf<Boolean>()
        shownRoom = watchingRoom()
        show({ androidx.compose.runtime.CompositionLocalProvider(chat.dilla.design.LocalWatchCover provides androidx.compose.runtime.remember { chat.dilla.design.WatchCover { told += it } }) { RoomScreen(shownRoom) {} } }) {
            assertEquals(listOf(true), told)
            compose.runOnIdle { shownRoom = roomOfFive }
            compose.waitForIdle()
            assertEquals(listOf(true, false), told)
        }
    }
    /** Before Android 13 the window is kept from captures while watching, and only then; from 13 on it is not. */
    @Test fun theCoverOfOlderPhonesIsOnlyWhileWatching() = show({}) {
        val activity = compose.runOnUiThread { (content.context as android.content.ContextWrapper).let { var c: android.content.Context = it; while (c !is android.app.Activity && c is android.content.ContextWrapper) c = c.baseContext; c as android.app.Activity } }
        fun secure() = compose.runOnUiThread { activity.window.attributes.flags and android.view.WindowManager.LayoutParams.FLAG_SECURE != 0 }
        compose.runOnUiThread { chat.dilla.design.recentsCover(activity, sdk = 32)(true) }
        assertTrue(secure())
        compose.runOnUiThread { chat.dilla.design.recentsCover(activity, sdk = 32)(false) }
        assertTrue(!secure())
        compose.runOnUiThread { chat.dilla.design.recentsCover(activity, sdk = 36)(true) }
        assertTrue("not the window: screenshots stay the person's", !secure())
    }
    /** Only the stage is watched: beside it, the others show who and what, and no picture of their own. */
    @Test fun onlyTheStageIsWatched() {
        val drawn = mutableListOf<String>()
        val recorder = object : chat.dilla.design.PictureSource {
            @androidx.compose.runtime.Composable override fun Picture(picture: chat.dilla.model.PictureRef, modifier: androidx.compose.ui.Modifier, whole: Boolean) { androidx.compose.runtime.SideEffect { drawn += picture.id } }
        }
        shownRoom = watchingRoom(watching.copy(tiles = listOf(samsScreen, linsScreen, mirasCamera)))
        show({ chat.dilla.design.DillaTheme(chat.dilla.design.LookSettings(1f, contrast = false, reducedMotion = false), recorder) { RoomScreen(shownRoom) { asked += it } } }) {
            assertEquals(setOf("stage"), drawn.toSet())
            assertTrue("${speech()}", says("Lin · screen · tap to watch") && says("Mira · camera · tap to watch"))
        }
    }
    /** One's own press is told also while the call is paused; a microphone that goes away is never told as muted. */
    @Test fun theOwnPressIsToldAndALostMicrophoneIsNot() {
        val paused = roomOfFive.copy(banner = RoomBanner.OnHoldForPhoneCall, paused = true)
        room(paused) {
            compose.runOnIdle { shownRoom = paused.copy(dock = paused.dock.copy(mic = Mic.Muted)) }
            compose.waitForIdle()
            assertEquals("Microphone muted.", heard())
        }
        room(roomOfFive) {
            compose.runOnIdle { shownRoom = roomOfFive.copy(dock = roomOfFive.dock.copy(mic = Mic.Off)) }
            compose.waitForIdle()
            assertTrue("the dock goes before its banner comes: ${heard()}", "Microphone muted." !in heard())
        }
    }

    /** The small picture holds the cover as the stage does: it stays while only the small one is shown, and goes with it. */
    @Test fun theSmallPictureIsCoveredToo() {
        val told = mutableListOf<Boolean>()
        var stage by mutableStateOf(true)
        var small by mutableStateOf(false)
        show({ androidx.compose.runtime.CompositionLocalProvider(chat.dilla.design.LocalWatchCover provides androidx.compose.runtime.remember { chat.dilla.design.WatchCover { told += it } }) {
            if (stage) chat.dilla.components.StageTile(samsScreen, controls = true, {})
            if (small) chat.dilla.components.FloatingPicture(samsScreen, {}, {})
        } }) {
            compose.runOnIdle { small = true; stage = false }
            compose.waitForIdle()
            assertEquals("still on while only the small picture is shown", listOf(true), told)
            compose.runOnIdle { small = false }
            compose.waitForIdle()
            assertEquals(listOf(true, false), told)
        }
    }
    /** No view draws a share's frames itself: all go through the one that holds the cover. */
    @Test fun everySharesFramesGoThroughTheCover() {
        val screens = java.io.File("../screens/src/main/kotlin/chat/dilla")
        for (name in listOf("components/StageTile.kt", "components/FloatingPicture.kt", "voice/VoiceScreens.kt")) {
            val code = screens.resolve(name).readText()
            assertTrue(name, "pictures.Picture(" !in code)
        }
    }

    /** Watching on its side, a pause or a lost connection is not hidden behind the picture: the room says it, with its button. */
    @Test fun aPauseIsShownWhileWatchingSideways() {
        for ((state, words) in listOf(
            watchingRoom().copy(banner = RoomBanner.PausedSafetyNumber("Mira"), paused = true) to listOf("Mira’s safety number changed, so this call is paused for you: nothing you say is sent and nothing is played. Compare safety numbers in Privacy to continue, or wait until Mira leaves.", "Compare", "Lounge · Call paused"),
            watchingRoom().copy(banner = RoomBanner.PausedUncheckedDevice, paused = true) to listOf("A device in this call could not be checked yet, so this call is paused for you: nothing you say is sent and nothing is played. It continues once the check is done.", "Lounge · Call paused"),
            watchingRoom(watching.copy(controls = false)).copy(banner = RoomBanner.PausedUncheckedDevice, paused = true) to listOf("Lounge · Call paused"),
            watchingRoom().copy(connected = false) to listOf("Lounge · Not connected"),
        )) room(state, width = 915, height = 412) {
            for (word in words) assertTrue("${state.banner}: $word in ${speech()}", says(word))
        }
        room(watchingRoom().copy(banner = RoomBanner.PausedSafetyNumber("Mira"), paused = true), width = 915, height = 412) {
            button("Compare").performClick()
            assertEquals(listOf<Any>(RoomAction.Compare), asked)
        }
    }

    /** Before Android 13 a secret page and a watched share both keep the window from captures: the one going never lifts it under the other. */
    @Test fun aSecretPageAndAShareShareTheCover() {
        var page by mutableStateOf("stage")
        show({
            val activity = checkNotNull(androidx.activity.compose.LocalActivity.current)
            androidx.compose.runtime.CompositionLocalProvider(
                chat.dilla.design.LocalSecretPages provides androidx.compose.runtime.remember { chat.dilla.design.SecretPages { chat.dilla.design.SecureWindow.hold(activity.window, chat.dilla.design.SecureWindow.Reason.SecretPage, it) } },
                chat.dilla.design.LocalWatchCover provides androidx.compose.runtime.remember { chat.dilla.design.WatchCover(cover = chat.dilla.design.recentsCover(activity, sdk = 32)) },
            ) {
                when (page) {
                    "stage" -> chat.dilla.components.StageTile(samsScreen, controls = true, {})
                    "secret" -> chat.dilla.design.SecretPage()
                    "both" -> { chat.dilla.design.SecretPage(); chat.dilla.components.FloatingPicture(samsScreen, {}, {}) }
                }
            }
        }) {
            val activity = compose.runOnUiThread { var c: android.content.Context = content.context; while (c !is android.app.Activity && c is android.content.ContextWrapper) c = c.baseContext; c as android.app.Activity }
            fun secure() = compose.runOnUiThread { activity.window.attributes.flags and android.view.WindowManager.LayoutParams.FLAG_SECURE != 0 }
            assertTrue("watching", secure())
            compose.runOnIdle { page = "secret" }
            compose.waitForIdle()
            assertTrue("from the stage to a secret page", secure())
            compose.runOnIdle { page = "both" }
            compose.waitForIdle()
            compose.runOnIdle { page = "secret" }
            compose.waitForIdle()
            assertTrue("the small picture goes over an open secret page", secure())
            compose.runOnIdle { page = "none" }
            compose.waitForIdle()
            assertTrue("nothing left", !secure())
        }
    }

    /** A share's frame is a type of its own: nothing hands it to the ordinary picture source, so only the one that holds the cover draws it. */
    @Test fun aSharesFrameIsNoOrdinaryPicture() {
        val field = chat.dilla.model.StageTileState::class.java.getDeclaredField("picture").type
        assertTrue("$field", field != chat.dilla.model.PictureRef::class.java)
        val open = field.methods.filter { it.returnType == chat.dilla.model.PictureRef::class.java && '$' !in it.name }
        assertTrue("$open", open.isEmpty())
    }
    /** Whether the call is paused is the room's own, not what the banner happens to be: another banner does not hide it, upright or on its side. */
    @Test fun aPauseIsTheRoomsNotTheBanners() {
        val paused = roomOfFive.copy(paused = true, banner = RoomBanner.Weak(240))
        room(paused) { assertTrue("${speech()}", says("Lounge · Call paused")) }
        room(watchingRoom().copy(paused = true, banner = RoomBanner.SharingRuns("Sam", "1080p60", 3)), width = 915, height = 412) { assertTrue("${speech()}", says("Lounge · Call paused")) }
        room(paused) {
            compose.runOnIdle { shownRoom = paused.copy(dock = paused.dock.copy(mic = Mic.Muted)) }
            compose.waitForIdle()
            assertEquals("Microphone muted.", heard())
        }
    }

    /** The owner of the flag keeps no window alive: a window that is let go is collected, with its entry. */
    @Test fun aWindowLetGoIsCollected() = show({}) {
        val gone = compose.runOnUiThread {
            val window = Class.forName("com.android.internal.policy.PhoneWindow").getConstructor(android.content.Context::class.java).newInstance(content.context) as android.view.Window
            chat.dilla.design.SecureWindow.hold(window, chat.dilla.design.SecureWindow.Reason.SecretPage, true)
            java.lang.ref.WeakReference(window)
        }
        repeat(20) { if (gone.get() != null) { System.gc(); Thread.sleep(20) } }
        assertTrue("the window is still held", gone.get() == null)
    }
}

