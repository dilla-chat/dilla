package chat.dilla.gallery

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationRow
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationState
import chat.dilla.conversation.Place
import chat.dilla.gallery.Shown
import chat.dilla.gallery.Walk
import chat.dilla.home.CallLost
import chat.dilla.home.HomeAction
import chat.dilla.home.HomeRow
import chat.dilla.home.HomeRows
import chat.dilla.home.HomeScreen
import chat.dilla.home.HomeState
import chat.dilla.home.VoicePerson
import chat.dilla.model.CallBar
import chat.dilla.model.CallBarAction
import chat.dilla.model.CallBarState
import chat.dilla.model.CallPlace
import chat.dilla.model.DockAction
import chat.dilla.model.DockState
import chat.dilla.model.FieldPlace
import chat.dilla.model.FieldState
import chat.dilla.model.Mic
import chat.dilla.model.Output
import chat.dilla.model.OutputKind
import chat.dilla.model.Presence
import chat.dilla.model.ShareFrame
import chat.dilla.model.StageAction
import chat.dilla.model.StageTileState
import chat.dilla.model.TilePhase
import chat.dilla.model.TrustStop
import chat.dilla.model.VoiceLead
import chat.dilla.voice.Door
import chat.dilla.voice.PreviewAction
import chat.dilla.voice.RoomAction
import chat.dilla.voice.RoomBanner
import chat.dilla.voice.RoomEnd
import chat.dilla.voice.RoomScreen
import chat.dilla.voice.RoomSheet
import chat.dilla.voice.RoomState
import chat.dilla.voice.Stage
import chat.dilla.voice.VoicePreviewScreen
import chat.dilla.voice.VoicePreviewState

private val mira = VoicePerson(Cast.mira.person(), speaking = true)
private val sam = VoicePerson(Cast.sam.person(), idle = true)
private val samLive = VoicePerson(Cast.sam.person(), live = true)
private val bjorn = VoicePerson(Cast.bjorn.person(Presence.Idle), microphoneOff = true)
private val lin = VoicePerson(Cast.lin.person(), microphoneOff = true, soundOff = true)
private val ada = VoicePerson(Cast.ada.person(), isYou = true)
private val lounge = idOf("lounge")

/** A shared screen and a camera, as the boards draw them. */
internal val samsScreen = StageTileState("sam", Cast.sam.name, ShareFrame("stage"), isCamera = false, Cast.Technical.quality, lowered = false, watchers = 3, TilePhase.Live, hasSound = true)
internal val linsScreen = samsScreen.copy(id = "lin", by = Cast.lin.name, picture = ShareFrame("lin"), watchers = 0)
internal val mirasCamera = StageTileState("mira", Cast.mira.name, ShareFrame("camera"), isCamera = true, CAMERA, lowered = false, watchers = 2, TilePhase.Live, hasSound = false)
private const val CAMERA = "720p30"
/** Watching Sam's screen, upright. */
internal val watching = Stage.Watching(listOf(samsScreen), samsScreen.id, volume = 80)

/** The boards draw every button: the app offers each once it has the page it leads to. */
private val allLeads = VoiceLead.entries.toSet()

/** The preview of the board VoicePreview. */
internal val preview = VoicePreviewState(lounge, Cast.Rooms.lounge, Cast.midgard.name, listOf(mira, samLive, bjorn), Door.Open(), offers = allLeads)

/** The fourteen of the board: who speaks, who is muted, deafened or idle, and the person last. */
private val fourteen = listOf(
    mira, VoicePerson(Cast.sam.person()), bjorn, lin.copy(microphoneOff = false),
    VoicePerson(Cast.kari.person(), idle = true), VoicePerson(Cast.edda.person()), VoicePerson(Cast.finn.person(), speaking = true), VoicePerson(Cast.greta.person(), microphoneOff = true),
    VoicePerson(Cast.hugo.person()), VoicePerson(Cast.idun.person()), VoicePerson(Cast.joar.person(), microphoneOff = true), VoicePerson(Cast.liv.person()),
    VoicePerson(Cast.nils.person(), idle = true), ada,
)
private val dock = DockState(Mic.On, deafened = false, OutputKind.Speaker)
private fun room(vararg people: VoicePerson) = RoomState(lounge, Cast.Rooms.lounge, Cast.midgard.name, people.toList(), ping = PING, connected = true, dock = dock, offers = allLeads)
private const val PING = 24
/** The five of the board Room5. */
internal val roomOfFive = room(mira, VoicePerson(Cast.sam.person(), idle = true), bjorn, lin, ada)
private val outputs = listOf("speaker" to OutputKind.Speaker, "ear" to OutputKind.Earpiece, "buds" to OutputKind.Bluetooth).map { (id, kind) -> Output(id, kind, Cast.Devices.earbuds.takeIf { kind == OutputKind.Bluetooth }, id == "speaker") }
internal val bjornsMenu = RoomSheet.PersonMenu(bjorn, volume = 100, mutedForMe = false)

private fun afterOn(state: VoicePreviewState, action: PreviewAction): VoicePreviewState = if (action == PreviewAction.Join && state.door is Door.Open) state.copy(door = Door.Joining) else state
private fun afterOn(state: RoomState, action: RoomAction): RoomState = when (action) {
    is RoomAction.Dock -> when (action.action) {
        DockAction.Mute -> state.copy(dock = state.dock.copy(mic = Mic.Muted))
        DockAction.Unmute -> state.copy(dock = state.dock.copy(mic = Mic.On))
        DockAction.Deafen -> state.copy(dock = state.dock.copy(deafened = true))
        DockAction.Undeafen -> state.copy(dock = state.dock.copy(deafened = false))
        DockAction.ChooseOutput -> state.copy(sheet = RoomSheet.Outputs(outputs))
        else -> state
    }
    is RoomAction.PickOutput -> state.copy(sheet = null, dock = state.dock.copy(output = outputs.single { it.id == action.id }.kind))
    is RoomAction.OpenPerson -> state.copy(sheet = state.people.single { it.person.id == action.id }.let { RoomSheet.PersonMenu(it, volume = 100, mutedForMe = false) })
    is RoomAction.Volume -> state.copy(sheet = (state.sheet as? RoomSheet.PersonMenu)?.copy(volume = action.percent))
    is RoomAction.MuteForMe -> state.copy(sheet = (state.sheet as? RoomSheet.PersonMenu)?.copy(mutedForMe = action.on))
    RoomAction.Back -> state
    is RoomAction.OnStage -> when (action.action) {
        StageAction.ToggleControls -> state.copy(stage = (state.stage as? Stage.Watching)?.let { it.copy(controls = !it.controls) } ?: state.stage)
        StageAction.Stop -> state.copy(stage = Stage.None)
        is StageAction.Volume -> state.copy(stage = (state.stage as? Stage.Watching)?.copy(volume = (action.action as StageAction.Volume).percent) ?: state.stage)
        else -> state
    }
    is RoomAction.Pick -> state.copy(stage = (state.stage as? Stage.Watching)?.copy(onStage = action.id) ?: state.stage)
    is RoomAction.Zoom -> state.copy(stage = (state.stage as? Stage.Watching)?.copy(zoom = action.level) ?: state.stage)
    RoomAction.Watch -> state.copy(banner = null, stage = watching)
    RoomAction.Resume -> state.copy(banner = null, paused = false)
    else -> state.copy(sheet = null)
}
private fun preview(id: String, state: VoicePreviewState) = fixture(id, state, next = ::afterOn) { shown, send -> VoicePreviewScreen(shown, send) }
private fun room(id: String, state: RoomState, sideways: Boolean = false) = fixture(id, state, sideways, next = ::afterOn) { shown, send -> RoomScreen(shown, send) }

private val built = listOf(
    preview("VoicePreview", preview),
    preview("J-1.1", preview.copy(people = emptyList())),
    preview("J-1.2", preview.copy(people = listOf(mira, VoicePerson(Cast.sam.person()), VoicePerson(Cast.bjorn.person())), door = Door.Full(12, 12))),
    preview("J-2.1", preview.copy(people = listOf(mira, VoicePerson(Cast.bjorn.person())), door = Door.HeldBack(TrustStop.PersonChanged(Cast.mira.name)))),
    preview("J-2.2", preview.copy(people = listOf(mira, VoicePerson(Cast.bjorn.person())), door = Door.NetworkBlocks(Cast.Hosts.midgard))),
    room("VoiceRoom:people=1", room(ada)),
    room("VoiceRoom:people=2", room(mira, ada)),
    room("VoiceRoom:people=3", room(mira, bjorn, ada)),
    room("VoiceRoom:people=4", room(mira, VoicePerson(Cast.sam.person()), bjorn, ada)),
    room("VoiceRoom:people=5", roomOfFive),
    room("VoiceRoom:people=14", room(*fourteen.toTypedArray())),
    room("Room1", room(ada)),
    room("Room2", room(mira, ada)),
    room("Room5", roomOfFive),
    room("Room14", room(*fourteen.toTypedArray())),
    room("RoomV1", roomOfFive),
    room("VoiceRoom:tools=none", roomOfFive),
    room("VoiceRoom:sheet=none", room(mira, VoicePerson(Cast.sam.person()), bjorn, ada)),
    room("VoiceRoom:sheet=output", roomOfFive.copy(sheet = RoomSheet.Outputs(outputs))),
    room("VoiceRoom:sheet=person", roomOfFive.copy(sheet = bjornsMenu)),
    room("RoomOutput", roomOfFive.copy(sheet = RoomSheet.Outputs(outputs))),
    room("RoomPerson", roomOfFive.copy(sheet = bjornsMenu)),
    room("410-2.2", room(mira, samLive, bjorn, ada)),
) + listOf(
    "sharing" to RoomBanner.SharingRuns(Cast.sam.name, QUALITY, 3), "started" to RoomBanner.ShareStarted(Cast.sam.name, QUALITY), "data" to RoomBanner.ShareOnMobileData(Cast.sam.name),
    "ended" to RoomBanner.ShareEnded(Cast.sam.name), "left" to RoomBanner.SharerLeft(Cast.sam.name), "weak" to RoomBanner.Weak(WEAK), "rejoin" to RoomBanner.Rejoining,
    "modmuted" to RoomBanner.MutedByModerator, "nomic" to RoomBanner.NoMicrophone, "micblocked" to RoomBanner.MicrophoneBlocked,
    "paused" to RoomBanner.PausedSafetyNumber(Cast.mira.name), "unchecked" to RoomBanner.PausedUncheckedDevice, "phonecall" to RoomBanner.OnHoldForPhoneCall,
).map { (name, banner) -> room("VoiceRoom:banner=$name", ofFour.with(banner)) } + listOf(
    room("VoiceRoom:banner=moved", moved),
    room("RoomStarted", ofFour.with(RoomBanner.ShareStarted(Cast.sam.name, QUALITY))),
    room("RoomData", ofFour.with(RoomBanner.ShareOnMobileData(Cast.sam.name))),
    room("RoomWatch", watchingFour),
    room("VoiceRoom:stage=none", ofFour),
    room("VoiceRoom:stage=share", watchingFour),
    room("VoiceRoom:stage=two", room(mira, samLive, bjorn, lin.copy(live = true), ada).copy(stage = watching.copy(tiles = listOf(samsScreen, linsScreen)))),
    room("VoiceRoom:stage=sharecam", ofFourWatching(watching.copy(tiles = listOf(samsScreen, mirasCamera)))),
    room("VoiceRoom:stage=cam", ofFourWatching(Stage.Watching(listOf(mirasCamera), mirasCamera.id, 80))),
    room("RoomTwo", room(mira, samLive, bjorn, lin.copy(live = true), ada).copy(stage = watching.copy(tiles = listOf(samsScreen, linsScreen)))),
    room("RoomShareCam", ofFourWatching(watching.copy(tiles = listOf(samsScreen, mirasCamera)))),
    room("RoomCam", ofFourWatching(Stage.Watching(listOf(mirasCamera), mirasCamera.id, 80))),
    room("VoiceRoom:pic=ok", watchingFour),
    room("VoiceRoom:pic=starting", ofFourWatching(Stage.Watching(listOf(samsScreen.copy(phase = TilePhase.Starting)), samsScreen.id, 80))),
    room("VoiceRoom:pic=nosound", ofFourWatching(Stage.Watching(listOf(samsScreen.copy(hasSound = false)), samsScreen.id, 80))),
    room("VoiceRoom:pic=upright", ofFourWatching(Stage.Watching(listOf(mirasCamera), mirasCamera.id, 80))),
    room("L-1.1", ofFourWatching(Stage.Watching(listOf(samsScreen.copy(phase = TilePhase.Starting)), samsScreen.id, 80))),
    room("L-1.2", ofFourWatching(Stage.Watching(listOf(samsScreen.copy(hasSound = false)), samsScreen.id, 80))),
    room("L-2.1", ofFourWatching(Stage.Watching(listOf(mirasCamera), mirasCamera.id, 80))),
    room("VoiceRoom:selfcam=off", ofFour),
    room("RoomWeak", watchingFour.copy(banner = RoomBanner.Weak(WEAK), stage = watching.copy(tiles = listOf(samsScreen.copy(quality = CAMERA, lowered = true))))),
    room("RoomRejoin", watchingFour.copy(banner = RoomBanner.Rejoining)),
    room("RoomWide:zoom=1", watchingFour, sideways = true),
    room("RoomWide:zoom=2", ofFourWatching(watching.copy(zoom = 2)), sideways = true),
    room("RoomWide:chat=off", watchingFour, sideways = true),
    room("RoomWide:controls=on", watchingFour, sideways = true),
    room("RoomWide:controls=off", ofFourWatching(watching.copy(controls = false)), sideways = true),
    room("RoomWide:mic=on", watchingFour, sideways = true),
    room("RoomWide:mic=off", watchingFour.copy(dock = dock.copy(mic = Mic.Muted)), sideways = true),
    room("RoomWideZoom", ofFourWatching(watching.copy(zoom = 2, controls = false)).copy(dock = dock.copy(mic = Mic.Muted)), sideways = true),
    room("RoomMoved", moved),
    room("RoomEnded", ofFour.with(RoomBanner.ShareEnded(Cast.sam.name))),
    room("RoomLeft", room(mira, bjorn, ada).with(RoomBanner.SharerLeft(Cast.sam.name))),
    room("J-3.1", ofFour.with(RoomBanner.MutedByModerator)),
    room("J-3.2", ofFour.with(RoomBanner.NoMicrophone)),
    room("J-3.3", ofFour.with(RoomBanner.PausedSafetyNumber(Cast.mira.name))),
    room("J-4.1", ofFour.with(RoomBanner.PausedUncheckedDevice)),
    room("J-4.2", ofFour.with(RoomBanner.OnHoldForPhoneCall)),
    room("J-4.3", ofFour.copy(end = RoomEnd.Lost)),
    room("J-5.1", ofFour.copy(end = RoomEnd.Closed)),
    room("J-5.2", ofFour.copy(end = RoomEnd.TakenOver(Cast.Devices.laptop))),
    room("J-5.3", ofFour.copy(end = RoomEnd.Disconnected)),
    room("VoiceRoom:banner=none", ofFour),
    room("VoiceRoom:ended=none", ofFour),
) + listOf("lost" to RoomEnd.Lost, "closed" to RoomEnd.Closed, "takenover" to RoomEnd.TakenOver(Cast.Devices.laptop), "disconnected" to RoomEnd.Disconnected, "removed" to RoomEnd.Removed)
    .map { (name, end) -> room("VoiceRoom:ended=$name", ofFour.copy(end = end)) }
private const val QUALITY = "1080p60"
private const val WEAK = 180
private val ofFour get() = room(mira, VoicePerson(Cast.sam.person()), bjorn, ada)
private fun ofFourWatching(stage: Stage.Watching) = room(mira, samLive, bjorn, ada).copy(stage = stage)
private val watchingFour get() = ofFourWatching(watching)
/** As the view-model gives it: a banner of a pause comes with the pause. */
private fun RoomState.with(banner: RoomBanner) = copy(banner = banner, paused = paused || banner.pauses)
private val RoomBanner.pauses get() = this is RoomBanner.PausedSafetyNumber || this == RoomBanner.PausedUncheckedDevice || this == RoomBanner.OnHoldForPhoneCall
private val moved get() = RoomState(idOf("afk"), Cast.Rooms.afk, Cast.midgard.name, listOf(VoicePerson(Cast.kari.person(), idle = true), ada), ping = PING, connected = true, dock = dock, banner = RoomBanner.Moved(Cast.Rooms.lounge), offers = allLeads)

/** Home while in Lounge: the person among those there, and the call's bar. */
private val loungeBar = CallBar(CallPlace.Room(Cast.Rooms.lounge, Cast.midgard.name), time = null, CallBarState.Connected)
private fun HomeState.inLounge() = copy(rows = (rows as HomeRows.Ready).let { ready -> HomeRows.Ready(ready.rows.map { if (it is HomeRow.Voice && it.name == Cast.Rooms.lounge) it.copy(people = it.people + ada, count = it.count + 1) else it }) }, callBar = loungeBar, server = server?.let { head -> head.copy(inVoice = head.inVoice + 1) })
internal val homeInVoice = main.inLounge()
internal val homeWithSmall = homeInVoice.copy(small = samsScreen)
/** The call was lost while the person read elsewhere: Lounge without them, and the way back. */
private fun inVoice(state: HomeState, action: HomeAction): HomeState = when (action) {
    HomeAction.StopWatching -> state.copy(small = null)
    HomeAction.Rejoin -> state.copy(callLost = null).inLounge()
    HomeAction.OnCall(CallBarAction.Mute) -> state.copy(callBar = state.callBar?.copy(state = CallBarState.Muted))
    HomeAction.OnCall(CallBarAction.Unmute) -> state.copy(callBar = state.callBar?.copy(state = CallBarState.Connected))
    else -> afterOn(state, action)
}
private fun writing(state: ConversationState, action: ConversationAction): ConversationState = when (action) {
    ConversationAction.OnCall(CallBarAction.Mute) -> state.copy(callBar = state.callBar?.copy(state = CallBarState.Muted))
    ConversationAction.OnCall(CallBarAction.Unmute) -> state.copy(callBar = state.callBar?.copy(state = CallBarState.Connected))
    else -> state
}
private fun home(id: String, state: HomeState) = fixture(id, state, next = ::inVoice) { shown, send -> HomeScreen(shown, send) }
internal val channelInVoice = channel.copy(callBar = loungeBar)
/** A DM with Mira while in Lounge, writing. */
internal val writingInVoice = channel.copy(
    id = Cast.mira.person().id, place = Place.Dm(Cast.mira.person(), "@${Cast.mira.handle} · online"), typing = null,
    content = Content.Rows(listOf(ConversationRow.Day("today", "Today")) + listOf(
        Written.message("outbox", Cast.mira.person(), "20:12", Written.text(Cast.Messages.outbox)),
        Written.message("map", Cast.mira.person(), "20:12", Written.text(Cast.Messages.sendTheMap), startsGroup = false),
    ).map { ConversationRow.Message(it) }),
    field = FieldState.Open(Cast.Messages.foundIt.take(FOUND_IT), FieldPlace.Person(Cast.mira.name)), callBar = loungeBar,
)
private const val FOUND_IT = 13
private fun conversation(id: String, state: ConversationState) = fixture(id, state, next = ::writing) { shown, send -> ConversationScreen(shown) { _, action -> send(action) } }

/** Path 5: a voice channel opened from Home, joined, read text elsewhere, come back to, and left. */
@Composable
private fun VoiceWalk() {
    var step by rememberSaveable { mutableStateOf(VoiceStep.Home) }
    var isIn by rememberSaveable { mutableStateOf(false) }
    fun onBar(action: CallBarAction) { if (action == CallBarAction.Open) step = VoiceStep.Room else if (action == CallBarAction.Leave) isIn = false }
    when (step) {
        VoiceStep.Home -> Shown("home", main, ::inVoice) { state, send ->
            HomeScreen(if (isIn) state.inLounge() else state) { action ->
                send(action)
                when (action) {
                    is HomeAction.OpenVoice -> step = if (isIn) VoiceStep.Room else VoiceStep.Preview
                    is HomeAction.OpenChannel -> step = VoiceStep.Channel
                    is HomeAction.OnCall -> onBar(action.action)
                    else -> Unit
                }
            }
        }
        VoiceStep.Preview -> Shown<VoicePreviewState, PreviewAction>("preview", preview, ::afterOn) { state, send ->
            VoicePreviewScreen(state) { send(it); if (it == PreviewAction.Join) { isIn = true; step = VoiceStep.Room } else if (it == PreviewAction.Back) step = VoiceStep.Home }
        }
        VoiceStep.Room -> Shown<RoomState, RoomAction>("room", room(mira, samLive, bjorn, ada), ::afterOn) { state, send ->
            RoomScreen(state) { send(it); if (it == RoomAction.Back) step = VoiceStep.Home else if (it == RoomAction.Dock(DockAction.Leave)) { isIn = false; step = VoiceStep.Home } }
        }
        VoiceStep.Channel -> Shown("channel", channel, ::writing) { state, send ->
            ConversationScreen(if (isIn) state.copy(callBar = loungeBar) else state) { _, action ->
                send(action)
                if (action == ConversationAction.Back) step = VoiceStep.Home else if (action is ConversationAction.OnCall) onBar(action.action)
            }
        }
    }
}
private enum class VoiceStep { Home, Preview, Room, Channel }

/** Path 7: a share watched upright, the phone turned, and left running small. */
@Composable
private fun WatchWalk() {
    var isSmall by rememberSaveable { mutableStateOf(false) }
    if (isSmall) Shown("home", homeWithSmall, ::inVoice) { state, send -> HomeScreen(state) { send(it); if (it == HomeAction.OpenStage) isSmall = false } }
    else Shown<RoomState, RoomAction>("room", watchingFour, ::afterOn) { state, send -> RoomScreen(state) { send(it); if (it == RoomAction.OnStage(StageAction.MakeSmall)) isSmall = true } }
}

internal val voice = Built(
    fixtures = built + listOf(
        home("HomeVoice", homeInVoice), home("HomePip", homeWithSmall), home("J-6.3", main.copy(callLost = CallLost(Cast.Rooms.lounge, dropped = true))),
        conversation("ChannelVoice", channelInVoice), conversation("J-6.2", writingInVoice),
    ),
    walks = listOf(Walk(5) { VoiceWalk() }, Walk(7) { WatchWalk() }),
)
