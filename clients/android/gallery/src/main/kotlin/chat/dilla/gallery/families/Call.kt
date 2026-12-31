package chat.dilla.gallery

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import chat.dilla.call.CallAction
import chat.dilla.call.CallPhase
import chat.dilla.call.CallScreen
import chat.dilla.call.CallSheet
import chat.dilla.call.CallState
import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationRow
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationState
import chat.dilla.conversation.Place
import chat.dilla.model.CallBar
import chat.dilla.model.CallBarAction
import chat.dilla.model.CallBarState
import chat.dilla.model.CallPlace
import chat.dilla.model.DockState
import chat.dilla.model.FieldPlace
import chat.dilla.model.FieldState
import chat.dilla.model.Mic
import chat.dilla.model.Output
import chat.dilla.model.OutputKind

private val mira = Cast.mira.person()
private val ada = Cast.ada.person()
private val earpiece = DockState(Mic.On, deafened = false, OutputKind.Earpiece)
private val outputs = listOf("speaker" to OutputKind.Speaker, "ear" to OutputKind.Earpiece, "buds" to OutputKind.Bluetooth)
    .map { (id, kind) -> Output(id, kind, Cast.Devices.earbuds.takeIf { kind == OutputKind.Bluetooth }, id == "ear") }

/** The call with Mira of the board `Call`, at its start. */
internal val callWithMira = CallState(idOf(Cast.mira.id), listOf(mira), Cast.mira.name, CallPhase.Live(LIVE, speaking = true), earpiece)
private const val LIVE = "00:42"

private fun afterOn(state: CallState, action: CallAction): CallState = when (action) {
    CallAction.Mute -> state.copy(dock = state.dock.copy(mic = Mic.Muted))
    CallAction.Unmute -> state.copy(dock = state.dock.copy(mic = Mic.On))
    CallAction.ChooseOutput -> state.copy(sheet = CallSheet.Outputs(outputs.map { it.copy(inUse = it.kind == state.dock.output) }))
    is CallAction.PickOutput -> state.copy(dock = state.dock.copy(output = outputs.first { it.id == action.id }.kind), sheet = null)
    CallAction.CloseSheet -> state.copy(sheet = null)
    CallAction.End -> state.copy(phase = CallPhase.Ended((state.phase as? CallPhase.Live)?.time ?: LIVE), sheet = null)
    CallAction.CallAgain -> state.copy(phase = CallPhase.Ringing)
    else -> state
}
private fun call(id: String, state: CallState) = fixture(id, state, next = ::afterOn) { shown, send -> CallScreen(shown, send) }

/** The conversation with Mira while the call goes on: the bar above the field. */
internal val duringTheCall = ConversationState(
    idOf(Cast.mira.id), Place.Dm(mira, "@${Cast.mira.handle} · online"),
    Content.Rows(listOf(ConversationRow.Day("today", "Today")) + listOf(
        Written.message("retry", mira, "19:58", Written.text(Cast.Messages.sealedCommand)),
        Written.message("standup", ada, "20:07", Written.text(Cast.Messages.afterStandup)),
        Written.message("outbox", mira, "20:12", Written.text(Cast.Messages.outbox)),
        Written.message("map", mira, "20:12", Written.text(Cast.Messages.sendTheMap), startsGroup = false),
        Written.message("found", ada, "20:16", Written.text(Cast.Messages.foundIt)),
    ).map { ConversationRow.Message(it) }),
    FieldState.Open("", FieldPlace.Person(Cast.mira.name)),
    callBar = CallBar(CallPlace.Dm(idOf(Cast.mira.id), Cast.mira.name), time = "00:58", CallBarState.Connected),
)

/** Path 6, from the moment our screen opens: an answered call with Mira, spoken in, read beside, and ended. */
@Composable
private fun CallWalk() {
    var reading by rememberSaveable { mutableStateOf(false) }
    var after by rememberSaveable { mutableStateOf(false) }
    when {
        after -> Shown("after", duringTheCall.copy(callBar = null), { state, _: ConversationAction -> state }) { state, send -> ConversationScreen(state) { _, action -> send(action) } }
        reading -> Shown("reading", duringTheCall, { state, _: ConversationAction -> state }) { state, send ->
            ConversationScreen(state) { _, action -> send(action); if (action == ConversationAction.OnCall(CallBarAction.Open)) reading = false }
        }
        else -> Shown("call", callWithMira, ::afterOn) { state, send ->
            CallScreen(state) { send(it); if (it == CallAction.Message) reading = true else if (it == CallAction.BackToConversation) after = true }
        }
    }
}

/** DM calls. */
internal val call = Built(
    fixtures = listOf(
        call("Call:start=live", callWithMira),
        call("Call:start=ringing", callWithMira.copy(phase = CallPhase.Ringing)),
        call("Call:start=ended", callWithMira.copy(phase = CallPhase.Ended(LIVE))),
        call("Call:start=noanswer", callWithMira.copy(phase = CallPhase.NoAnswer)),
        call("Call:start=declined", callWithMira.copy(phase = CallPhase.Declined)),
        call("Call:start=notrung", callWithMira.copy(phase = CallPhase.NotRung)),
        call("Call:start=offline", callWithMira.copy(phase = CallPhase.Offline)),
        call("Calling", callWithMira.copy(phase = CallPhase.Ringing)),
        call("K-3.1", callWithMira.copy(phase = CallPhase.Ringing)),
        call("K-3.2", callWithMira.copy(phase = CallPhase.NoAnswer)),
        call("K-3.3", callWithMira.copy(phase = CallPhase.NotRung)),
        call("K-4.1", callWithMira.copy(phase = CallPhase.Ended(LIVE))),
        call("410-1.3", callWithMira),
        call("K-2.2", callWithMira.copy(phase = CallPhase.Live("00:05", speaking = false), dock = earpiece.copy(mic = Mic.Off))),
        fixture<ConversationState, ConversationAction>("DMInCall", duringTheCall) { shown, send -> ConversationScreen(shown) { _, action -> send(action) } },
    ),
    walks = listOf(Walk(6) { CallWalk() }),
)
