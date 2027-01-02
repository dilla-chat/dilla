package chat.dilla.app

import chat.dilla.model.CallBar
import chat.dilla.model.DockAction
import chat.dilla.model.DockState
import chat.dilla.model.OutputKind
import chat.dilla.model.RemoteId
import chat.dilla.voice.Door
import chat.dilla.voice.PreviewAction
import chat.dilla.voice.RoomAction
import chat.dilla.voice.RoomSheet
import chat.dilla.voice.RoomState
import chat.dilla.voice.VoicePreviewState
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** The voice call as a page sees it: the call's controls and what the pages share of it. */
class Calling(val call: PhoneCall, val desk: CallDesk) {
    fun output(): OutputKind = call.routeState.value.inUse ?: OutputKind.Speaker
    fun dock(view: DockView): DockState = dockOf(view, output())
    fun read(voices: VoiceCalls): RoomSeen = desk.read { voices.voiceRoom() }
    fun seen(seen: RoomSeen): RoomView? = desk.seen(seen, ::dock)
    fun bar(view: RoomView): CallBar? = callBarOf(view, desk.drawn(dock(view.dock)))
}

/** The running client's voice calls. */
internal fun Session.voices(): VoiceCalls = client() as? VoiceCalls ?: throw EngineException("E_STOPPED")

/** A voice channel before joining it. Opening it sends nothing; the room comes once the call has one. */
class VoicePreviewModel(
    session: Session, private val page: Page.VoicePreview, private val calling: Calling, nav: Navigator, scope: CoroutineScope, io: CoroutineDispatcher,
) : Watching<VoicePreviewState, PreviewAction, Pair<VoicePreviewView, RoomSeen>>(page.first, session, nav, scope, io) {
    /** Join was pressed here and not refused yet. */
    private var asked = false
    private var answered = false

    init {
        watch()
        scope.launch { calling.call.changes.collect { read() } }
    }

    override fun fetch(status: StatusView) = session.voices().let { it.voicePreview(page.channelId) to calling.read(it) }

    override fun publish(seen: Pair<VoicePreviewView, RoomSeen>) {
        val (preview, raw) = seen
        val room = calling.seen(raw)
        if (room != null && room.channelId == page.channelId && room.end == null) {
            if (nav.top == page) nav.replace(Page.VoiceRoom(page.channelId))
            return
        }
        // The join was answered and no call lives: it is over, and the door is the engine's again.
        if (asked && answered && !calling.call.isLive) asked = false
        val next = previewOf(hostOf(session.host), preview)
        now.value = if (asked && next.door is Door.Open) next.copy(door = Door.Joining) else next
    }

    override fun send(action: PreviewAction) {
        when (action) {
            PreviewAction.Back -> nav.back()
            PreviewAction.Join -> if (now.value.door is Door.Open) {
                asked = true
                answered = false
                now.update { it.copy(door = Door.Joining) }
                calling.desk.join(calling.call, page.channelId) { code ->
                    answered = true
                    if (code != null) asked = false
                    read()
                }
            }
            PreviewAction.TryAgain -> read()
            // No page for these yet: their buttons are not drawn (VoiceLead).
            PreviewAction.Compare, PreviewAction.ContactHost -> Unit
        }
    }
}

/** The room of the call. An end stays until it is closed or left. */
class RoomModel(
    session: Session, private val page: Page.VoiceRoom, private val calling: Calling, nav: Navigator, scope: CoroutineScope, io: CoroutineDispatcher,
    /** The system's settings of this app, where the microphone is allowed. */
    private val openSettings: () -> Unit = {},
) : Watching<RoomState, RoomAction, RoomSeen>(firstRoom(session, page, calling), session, nav, scope, io) {
    init {
        watch()
        scope.launch { calling.call.changes.collect { read() } }
        scope.launch {
            calling.call.routeState.collect { routes ->
                now.update { room ->
                    val sheet = if (room.sheet is RoomSheet.Outputs) RoomSheet.Outputs(routes.outputs) else room.sheet
                    room.copy(dock = room.dock.copy(output = routes.inUse ?: OutputKind.Speaker), sheet = sheet)
                }
            }
        }
    }

    override fun fetch(status: StatusView) = calling.read(session.voices())

    override fun publish(seen: RoomSeen) {
        val view = calling.seen(seen)
        if (view == null || view.channelId != page.channelId) {
            // No call of this room any more: a live room goes, one that ended stays until it is closed. A join under way has none yet.
            if (now.value.end == null && (view != null || !calling.call.isLive)) leavePage()
            return
        }
        val room = roomOf(hostOf(session.host), view, calling.output(), now.value.sheet)
        now.value = room.copy(dock = calling.desk.drawn(room.dock), resumeRefused = now.value.resumeRefused)
    }

    private fun leavePage() { if (nav.top == page) nav.back() }

    override fun send(action: RoomAction) {
        val room = now.value
        when (action) {
            RoomAction.Back -> leavePage()
            is RoomAction.Dock -> dock(action.action, room)
            is RoomAction.PickOutput -> { calling.call.pickOutput(action.id); now.update { it.copy(sheet = null) } }
            is RoomAction.OpenPerson -> room.people.firstOrNull { it.person.id == action.id }?.let { person ->
                val mine = calling.desk.tuned(action.id.id)
                now.update { it.copy(sheet = RoomSheet.PersonMenu(person, mine.volume, mine.mutedForMe)) }
            }
            is RoomAction.Volume -> tune(action.id, calling.desk.tuned(action.id.id).copy(volume = action.percent.coerceIn(0, MOST_VOLUME))) { voicePersonVolume(action.id.id, it.volume) }
            is RoomAction.MuteForMe -> tune(action.id, calling.desk.tuned(action.id.id).copy(mutedForMe = action.on)) { voiceMuteForMe(action.id.id, it.mutedForMe) }
            RoomAction.CloseSheet -> now.update { it.copy(sheet = null) }
            RoomAction.Resume -> calling.call.resume { now.update { it.copy(resumeRefused = it.resumeRefused + 1) } }
            RoomAction.OpenSettings -> openSettings()
            RoomAction.Rejoin, RoomAction.MoveBack -> if (room.end != null) calling.desk.join(calling.call, page.channelId) { read() }
            RoomAction.Close -> { calling.desk.close(page.channelId); leavePage() }
            // No page, or no share, for these yet: their buttons are not drawn (VoiceLead, RoomV1).
            is RoomAction.Profile, is RoomAction.Message, is RoomAction.Block, RoomAction.Compare, RoomAction.GoBack, RoomAction.Watch, is RoomAction.OnStage,
            is RoomAction.Pick, is RoomAction.Zoom, RoomAction.Upright -> Unit
        }
    }

    private fun dock(action: DockAction, room: RoomState) {
        if (room.end != null) return
        when (action) {
            DockAction.Mute, DockAction.Unmute -> calling.desk.microphone(calling.call, room.dock)
            DockAction.Deafen, DockAction.Undeafen -> calling.desk.headset(calling.call, room.dock)
            DockAction.WhyMicOff -> openSettings()
            DockAction.ChooseOutput -> now.update { it.copy(sheet = RoomSheet.Outputs(calling.call.routeState.value.outputs)) }
            DockAction.Leave -> { calling.desk.leave(calling.call); leavePage() }
        }
        // Drawn as pressed at once; the room's comes with the read after the answer.
        now.update { it.copy(dock = calling.desk.drawn(it.dock)) }
    }

    private fun tune(id: RemoteId, to: Tuned, tell: VoiceCalls.(Tuned) -> Unit) {
        calling.desk.tune(id.id, to)
        now.update { room ->
            val sheet = room.sheet
            if (sheet is RoomSheet.PersonMenu) room.copy(sheet = sheet.copy(volume = to.volume, mutedForMe = to.mutedForMe)) else room
        }
        ask({ session.voices().tell(to) }) {}
    }
}

private const val MOST_VOLUME = 200

/** What the room page begins with: the room as it was read last, else nothing known of it. */
private fun firstRoom(session: Session, page: Page.VoiceRoom, calling: Calling): RoomState {
    val host = hostOf(session.host)
    val last = calling.desk.last?.takeIf { it.channelId == page.channelId }
    return last?.let { roomOf(host, it, calling.output()) } ?: RoomState(
        RemoteId(host, page.channelId), "", "", emptyList(), ping = null, connected = false,
        dock = DockState(chat.dilla.model.Mic.On, deafened = false, calling.output()),
    )
}
