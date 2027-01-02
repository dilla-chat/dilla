package chat.dilla.app

import chat.dilla.home.HomeAction
import chat.dilla.home.HomeRow
import chat.dilla.home.HomeRows
import chat.dilla.model.CallBarAction
import chat.dilla.model.CallBarState
import chat.dilla.model.DockAction
import chat.dilla.model.Mic
import chat.dilla.model.OutputKind
import chat.dilla.voice.Door
import chat.dilla.voice.PreviewAction
import chat.dilla.voice.RoomAction
import chat.dilla.voice.RoomEnd
import chat.dilla.voice.RoomSheet
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

private const val LOUNGE = "0123456789abcdef0123456789abcdef"
private const val OTHER_ROOM = "fedcba9876543210fedcba9876543210"

/** The call's controls, invented: what was asked, in order. A join is answered when the test answers it. */
private class FakeCall : PhoneCall {
    val asked = mutableListOf<String>()
    override var isLive = false
    override val changes = MutableStateFlow(0L)
    val routes = MutableStateFlow(Routes(emptyList(), null))
    override val routeState: StateFlow<Routes> = routes
    var answer: ((String?) -> Unit)? = null
    override fun join(channelId: String, answer: (String?) -> Unit) { asked += "join $channelId"; isLive = true; this.answer = answer }
    /** With an engine behind it, a mute is asked of it and answered as the holder does, taken or not. */
    var engine: FakeVoice? = null
    override fun setMuted(on: Boolean, answered: () -> Unit) {
        asked += "mute $on"
        val voice = engine ?: return
        runCatching { voice.voiceMute(on) }
        answered()
        changes.value += 1
    }
    override fun setDeafened(on: Boolean, answered: () -> Unit) { asked += "deafen $on" }
    override fun leave() { asked += "leave"; isLive = false }
    var holdStays = false
    override fun resume(refused: () -> Unit) { asked += "resume"; if (holdStays) refused() }
    override fun pickOutput(outputId: String) { asked += "pick $outputId" }
}

/** The voice pages' models over an invented engine and call. */
@OptIn(ExperimentalCoroutinesApi::class)
class VoiceModelsTest {
    private val engine = FakeEngine()
    private val client = engine.client
    private val voice = client.voice
    private val session = started(engine)
    private val nav = Navigator(Page.Home)
    private val call = FakeCall()
    private val desk = CallDesk()
    private val calling = Calling(call, desk)
    private fun TestScope.io() = StandardTestDispatcher(testScheduler)
    @After fun end() = session.stop()

    private val me = VoicePersonView(PersonView("u1", "Ada", "ada", isBot = false), isYou = true)
    private val sam = VoicePersonView(PersonView("u2", "Sam", "sam", isBot = false))
    private fun room(mic: MicView = MicView.On, deafened: Boolean = false, end: VoiceEnd? = null, channel: String = LOUNGE) = RoomView(
        channel, "Lounge", "Midgard Crew", if (end == null) CallPhase.Live else CallPhase.Ended, connected = end == null, listOf(me, sam), ping = 24,
        DockView(mic, deafened), banner = null, end = end, paused = false,
    )

    /** The engine has something new, and the pages have read it. */
    private fun TestScope.changed() {
        val before = session.changes.value
        client.changed = true
        waitFor { session.changes.value > before }
        runCurrent()
    }

    /** A call that lives, as the room says it. */
    private fun live(view: RoomView = room()) { call.isLive = true; voice.room = view }

    private fun TestScope.preview(): VoicePreviewModel {
        val page = Page.VoicePreview(LOUNGE, previewOf(hostOf(session.host), voice.preview))
        nav.go(page)
        return VoicePreviewModel(session, page, calling, nav, backgroundScope, io()).also { runCurrent() }
    }

    private fun TestScope.roomPage(): RoomModel {
        val page = Page.VoiceRoom(LOUNGE)
        nav.go(page)
        return RoomModel(session, page, calling, nav, backgroundScope, io()).also { runCurrent() }
    }

    private fun TestScope.home(): HomeModel {
        client.homeView = HomeView(
            loaded = true, listOf(ServerView("s1", "Midgard Crew", Badge(0, 0), listOf(ChannelView(LOUNGE, "Lounge", ChannelKind.Voice, null, 0, false, Badge(0, 0))))),
            Badge(0, 0), listOf(VoiceRowView(LOUNGE, "s1", "Lounge", listOf(sam), count = 1)),
        )
        return HomeModel(session, nav, backgroundScope, io(), calling).also { runCurrent() }
    }

    @Test fun joinSaysJoiningAndTheRoomComesOnceTheCallHasOne() = runTest {
        val model = preview()
        model.send(PreviewAction.Join)
        assertEquals(Door.Joining, model.state.value.door)
        assertEquals(listOf("join $LOUNGE"), call.asked)
        model.send(PreviewAction.Join)
        assertEquals("one join", 1, call.asked.size)
        voice.room = room()
        changed()
        assertEquals(Page.VoiceRoom(LOUNGE), nav.top)
    }

    @Test fun aRefusedJoinLeavesTheDoorOpen() = runTest {
        val model = preview()
        model.send(PreviewAction.Join)
        call.isLive = false
        call.answer!!("E_NETWORK")
        changed()
        assertEquals(Door.Open(), model.state.value.door)
    }

    @Test fun aRoomThatIsGoneSaysSo() = runTest {
        val model = preview()
        voice.preview = voice.preview.copy(door = VoiceDoor.Gone)
        model.send(PreviewAction.TryAgain)
        runCurrent()
        assertEquals(Door.Gone, model.state.value.door)
    }

    @Test fun homeListsWhoIsInARoomAndOpeningItSendsNothing() = runTest {
        val model = home()
        val row = (model.state.value.rows as HomeRows.Ready).rows.filterIsInstance<HomeRow.Voice>().single()
        assertEquals(1, row.count)
        assertEquals(listOf("Sam"), row.people.map { it.person.name })
        assertEquals(1, model.state.value.server!!.inVoice)
        model.send(HomeAction.OpenVoice(row.id))
        runCurrent()
        assertEquals(LOUNGE, (nav.top as Page.VoicePreview).channelId)
        assertEquals(listOf("preview"), voice.asked.toList())
        assertEquals(emptyList<String>(), call.asked)
    }

    @Test fun theRoomOfTheCallOpensFromHomeAndItsBarMutesAndLeaves() = runTest {
        live()
        val model = home()
        assertEquals(CallBarState.Connected, model.state.value.callBar!!.state)
        model.send(HomeAction.OnCall(CallBarAction.Mute))
        model.send(HomeAction.OpenVoice((model.state.value.rows as HomeRows.Ready).rows.filterIsInstance<HomeRow.Voice>().single().id))
        assertEquals(Page.VoiceRoom(LOUNGE), nav.top)
        nav.back()
        model.send(HomeAction.OnCall(CallBarAction.Leave))
        runCurrent()
        assertEquals(listOf("mute true", "leave"), call.asked)
        changed()
        assertNull("the room that was left does not come back", model.state.value.callBar)
    }

    @Test fun aCallThatWasLostIsOfferedAgainOnHome() = runTest {
        live(room(end = VoiceEnd.Lost))
        call.isLive = false
        val model = home()
        assertNull(model.state.value.callBar)
        assertEquals("Lounge", model.state.value.callLost!!.room)
        model.send(HomeAction.Rejoin)
        runCurrent()
        assertEquals(listOf("join $LOUNGE"), call.asked)
        changed()
        assertNull(model.state.value.callLost)
    }

    @Test fun aSecondPressTurnsTheFirstAroundBeforeTheRoomShowsIt() = runTest {
        live()
        val model = roomPage()
        model.send(RoomAction.Dock(DockAction.Mute))
        // The button still says Mute: the room has not shown the first press yet.
        model.send(RoomAction.Dock(DockAction.Mute))
        model.send(RoomAction.Dock(DockAction.Deafen))
        model.send(RoomAction.Dock(DockAction.Deafen))
        assertEquals(listOf("mute true", "mute false", "deafen true", "deafen false"), call.asked)
        // Once the room shows the same, the next press is read off the room again.
        voice.room = room()
        changed()
        model.send(RoomAction.Dock(DockAction.Mute))
        assertEquals("mute true", call.asked.last())
    }

    @Test fun aRefusedResumeIsCountedAndStaysCounted() = runTest {
        live(room().copy(banner = VoiceBanner.OnHoldForPhoneCall, paused = true))
        call.holdStays = true
        val model = roomPage()
        model.send(RoomAction.Resume)
        assertEquals(1, model.state.value.resumeRefused)
        changed()
        model.send(RoomAction.Resume)
        assertEquals(2, model.state.value.resumeRefused)
    }

    @Test fun aRefusedMuteIsForgottenOnceTheRoomIsReadAgainInTheRoomAndOnHome() = runTest {
        live()
        voice.muteFails = "E_TIMEOUT"
        call.engine = voice
        val model = roomPage()
        model.send(RoomAction.Dock(DockAction.Mute))
        runCurrent()
        model.send(RoomAction.Dock(DockAction.Mute))
        assertEquals("the room", listOf("mute true", "mute true"), call.asked)
        runCurrent()
        val home = home()
        home.send(HomeAction.OnCall(CallBarAction.Mute))
        runCurrent()
        home.send(HomeAction.OnCall(CallBarAction.Mute))
        assertEquals("the bar", List(4) { "mute true" }, call.asked)
    }

    @Test fun aPressIsDrawnAtOnceOnTheDockAndTheBar() = runTest {
        live()
        val model = roomPage()
        model.send(RoomAction.Dock(DockAction.Deafen))
        assertEquals(Mic.Muted to true, model.state.value.dock.let { it.mic to it.deafened })
        val home = home()
        assertEquals(CallBarState.Muted, home.state.value.callBar!!.state)
        home.send(HomeAction.OnCall(CallBarAction.Mute))
        assertEquals("the bar drew Unmute, and it asks that", "mute false", call.asked.last())
        runCurrent()
        assertEquals(CallBarState.Connected, home.state.value.callBar!!.state)
    }

    @Test fun aMicrophoneThatIsNotThePersonsIsLockedOnTheBarToo() = runTest {
        live(room(mic = MicView.MutedByModerator))
        assertTrue(home().state.value.callBar!!.micLocked)
    }

    @Test fun aModeratorsMuteAsksNothing() = runTest {
        live(room(mic = MicView.MutedByModerator))
        val model = roomPage()
        assertEquals(Mic.MutedByModerator, model.state.value.dock.mic)
        model.send(RoomAction.Dock(DockAction.Mute))
        model.send(RoomAction.Dock(DockAction.Unmute))
        assertEquals(emptyList<String>(), call.asked)
    }

    @Test fun theOutputsAreThePhonesAndThePickGoesToIt() = runTest {
        live()
        call.routes.value = routesOf(listOf(Endpoint("s", EndpointKind.Speaker, ""), Endpoint("e", EndpointKind.Earpiece, "")), Endpoint("e", EndpointKind.Earpiece, ""), BluetoothPermission.Allowed)
        val model = roomPage()
        assertEquals(OutputKind.Earpiece, model.state.value.dock.output)
        model.send(RoomAction.Dock(DockAction.ChooseOutput))
        assertEquals(listOf("s", "e"), (model.state.value.sheet as RoomSheet.Outputs).outputs.map { it.id })
        model.send(RoomAction.PickOutput("s"))
        assertNull(model.state.value.sheet)
        call.routes.value = call.routes.value.copy(inUse = OutputKind.Speaker)
        runCurrent()
        assertEquals(OutputKind.Speaker, model.state.value.dock.output)
        assertEquals(listOf("pick s"), call.asked)
    }

    @Test fun aPersonsVolumeAndMuteAreForThisPhone() = runTest {
        live()
        val model = roomPage()
        val id = model.state.value.people.last().person.id
        model.send(RoomAction.OpenPerson(id))
        model.send(RoomAction.Volume(id, 250))
        runCurrent()
        model.send(RoomAction.MuteForMe(id, true))
        runCurrent()
        assertEquals(listOf("volume u2 200", "forme u2 true"), voice.asked.toList())
        model.send(RoomAction.CloseSheet)
        model.send(RoomAction.OpenPerson(id))
        val sheet = model.state.value.sheet as RoomSheet.PersonMenu
        assertEquals(200 to true, sheet.volume to sheet.mutedForMe)
    }

    @Test fun backKeepsTheCallAndLeaveEndsIt() = runTest {
        live()
        val model = roomPage()
        model.send(RoomAction.Back)
        assertEquals(Page.Home, nav.top)
        assertEquals(emptyList<String>(), call.asked)
        val again = roomPage()
        again.send(RoomAction.Dock(DockAction.Leave))
        assertEquals(Page.Home, nav.top)
        assertEquals(listOf("leave"), call.asked)
    }

    @Test fun anEndStaysUntilItIsClosed() = runTest {
        live()
        val model = roomPage()
        voice.room = room(end = VoiceEnd.Lost)
        call.isLive = false
        changed()
        assertEquals(RoomEnd.Lost, model.state.value.end)
        voice.room = null
        changed()
        assertEquals("the end stays", Page.VoiceRoom(LOUNGE), nav.top)
        model.send(RoomAction.Close)
        assertEquals(Page.Home, nav.top)
    }

    @Test fun anOldEndIsIgnoredOnceRejoinWasPressed() = runTest {
        live(room(end = VoiceEnd.Lost))
        val model = roomPage()
        call.isLive = false
        model.send(RoomAction.Rejoin)
        changed()
        assertEquals(Page.VoiceRoom(LOUNGE), nav.top)
        voice.room = room()
        changed()
        assertNull(model.state.value.end)
    }

    @Test fun anotherRoomsCallTakesThisRoomAway() = runTest {
        live()
        roomPage()
        voice.room = room(channel = OTHER_ROOM)
        changed()
        assertEquals(Page.Home, nav.top)
        assertTrue(call.asked.isEmpty())
    }
}
