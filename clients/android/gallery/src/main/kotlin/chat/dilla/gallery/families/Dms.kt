package chat.dilla.gallery

import androidx.compose.runtime.Composable
import chat.dilla.design.initialsOf
import chat.dilla.home.DmPreview
import chat.dilla.home.DmRow
import chat.dilla.home.DmSheet
import chat.dilla.home.DmsAction
import chat.dilla.home.DmsScreen
import chat.dilla.home.DmsState
import chat.dilla.home.NewDmAction
import chat.dilla.home.NewDmFailure
import chat.dilla.home.NewDmScreen
import chat.dilla.home.NewDmState
import chat.dilla.home.NotifyChoiceState
import chat.dilla.home.Pickable
import chat.dilla.home.TabMarks
import chat.dilla.model.Excerpt
import chat.dilla.model.Enclosed
import chat.dilla.model.Loadable
import chat.dilla.model.Mark
import chat.dilla.model.NotifyChoice
import chat.dilla.model.Person
import chat.dilla.model.Presence
import chat.dilla.model.RemoteId

private val mira = Cast.mira.person()
private val sam = Cast.sam.person()
private val bjorn = Cast.bjorn.person(Presence.Idle)
private val lin = Cast.lin.person(Presence.Offline)
private val kari = Cast.kari.person(Presence.Offline)

private fun row(person: Person, preview: DmPreview, time: String, mark: Mark = Mark.None) = DmRow(idOf("dm-${person.id.id}"), listOf(person), person.name, preview, time, mark, muted = false, callTime = null)
private val withMira = row(mira, DmPreview.FromThem(excerptOf(Cast.Messages.sendTheMap)), "20:14", Mark.New(2))
private val withBjorn = row(bjorn, DmPreview.FromYou(excerptOf(Cast.Messages.atTheBridge)), "18:02")
private val withThree = DmRow(idOf("dm-group"), listOf(sam, lin, bjorn), "${sam.name}, ${lin.name}, ${bjorn.name}", DmPreview.FromMember(lin.name, excerptOf(Cast.Messages.whoBringsSnacks)), Cast.times[0], Mark.Mention(1), muted = false, callTime = null)
private val withKari = row(kari, DmPreview.FromThem(excerptOf(Cast.Messages.patchNotes)), Cast.times[2]).copy(muted = true)
private val long = Person(idOf("max"), Cast.Profiles.longName, "max", initialsOf(Cast.Profiles.longName), picture = null, isBot = false, Presence.Offline)

internal val dms = DmsState(Loadable.Ready(listOf(withMira, withBjorn, withThree, withKari)), online = 2, connection = null, callBar = null, main.tabs)
/** Of five people two are ticked, as on the board. */
internal val whom = NewDmState(query = "", Loadable.Ready(listOf(mira, bjorn, sam, lin, kari).mapIndexed { at, person -> Pickable(person, picked = at < 2) }), chosen = 2)

private fun DmsState.with(id: RemoteId, change: (DmRow) -> DmRow) = copy(rows = (rows as? Loadable.Ready)?.let { ready -> Loadable.Ready(ready.value.map { if (it.id == id) change(it) else it }) } ?: rows, sheet = null)
private fun afterOn(state: DmsState, action: DmsAction): DmsState = when (action) {
    is DmsAction.Actions -> (state.rows as Loadable.Ready).value.single { it.id == action.id }.run { state.copy(sheet = DmSheet.Actions(id, title, mark != Mark.None, muted, notify = null)) }
    is DmsAction.MarkRead -> state.with(action.id) { it.copy(mark = Mark.None) }
    is DmsAction.Mute -> state.with(action.id) { it.copy(muted = action.on) }
    is DmsAction.AskNotify -> state.copy(sheet = DmSheet.Notify(action.id, NotifyChoiceState.Conversation((state.sheet as DmSheet.Actions).title, (state.sheet as DmSheet.Actions).notify, phoneChoice = NotifyChoice.All)))
    is DmsAction.Notify -> state.copy(sheet = (state.sheet as? DmSheet.Notify)?.let { it.copy(state = it.state.copy(choice = action.choice)) })
    DmsAction.CloseSheet -> state.copy(sheet = null)
    DmsAction.TryAgain -> dms
    else -> state
}
private fun afterOn(state: NewDmState, action: NewDmAction): NewDmState = when (action) {
    is NewDmAction.Pick -> state.copy(people = Loadable.Ready((state.people as Loadable.Ready).value.map { if (it.person.id == action.id) it.copy(picked = action.on) else it }), chosen = state.chosen + if (action.on) 1 else -1, failure = null)
    is NewDmAction.Search -> state.copy(query = action.query, people = Loadable.Ready((whom.people as Loadable.Ready).value.filter { action.query.lowercase() in it.person.name.lowercase() }))
    else -> state
}
private fun dms(id: String, state: DmsState) = fixture(id, state, next = ::afterOn) { shown, send -> DmsScreen(shown, send) }
private fun whom(id: String, state: NewDmState) = fixture(id, state, next = ::afterOn) { shown, send -> NewDmScreen(shown, send) }

/** The direct messages, and whom to write to. */
internal val dmFixtures = listOf(
    dms("DMs", dms),
    dms("R5-2-dm-list-dark-l", dms),
    dms("R5-2-dm-list-dark-xs", dms),
    dms("R5-2-dm-list-dark-xxxl", dms),
    dms("R5-2-dm-list-hc-l", dms),
    dms("G-1.1", dms.copy(rows = Loadable.Ready(emptyList()), online = 0, tabs = TabMarks(Mark.None, dms.tabs.activity))),
    dms("G-1.2", dms.copy(rows = Loadable.Ready(listOf(
        withMira.copy(time = "now", mark = Mark.None, callTime = "02:14"), withBjorn, withThree, withKari, row(long, DmPreview.NoMessages, ""),
    )))),
    whom("G-1.3", whom),
    dms("DMs:state=notext", dms.copy(rows = Loadable.Ready(listOf(
        withMira.copy(preview = DmPreview.FromThem(Excerpt.Holds(Enclosed.Picture))), withBjorn.copy(preview = DmPreview.FromYou(Excerpt.Holds(Enclosed.Gif))),
        withThree.copy(preview = DmPreview.FromMember(lin.name, Excerpt.Holds(Enclosed.File, 3))), withKari.copy(preview = DmPreview.FromThem(Excerpt.Holds(Enclosed.Poll))),
    )))),
    dms("DMs:state=loading", dms.copy(rows = Loadable.Loading)),
    dms("DMs:state=failed", dms.copy(rows = Loadable.Failed)),
    dms("DMs:state=actions", dms.copy(sheet = DmSheet.Actions(withMira.id, mira.name, isUnread = true, muted = false, notify = null))),
    dms("DMs:state=notify", dms.copy(sheet = DmSheet.Notify(withMira.id, NotifyChoiceState.Conversation(mira.name, choice = null, phoneChoice = NotifyChoice.All)))),
    whom("States-G-1:state=alone", whom.copy(people = Loadable.Ready(emptyList()), chosen = 0)),
    whom("States-G-1:state=nomatch", whom.copy(query = "zed", people = Loadable.Ready(emptyList()))),
    whom("States-G-1:state=refused", whom.copy(failure = NewDmFailure.CannotReceive)),
    whom("States-G-1:state=noanswer", whom.copy(failure = NewDmFailure.NoAnswer)),
    whom("States-G-1:state=noserver", whom.copy(people = Loadable.Ready(emptyList()), chosen = 0, hasServer = false)),
)

@Composable
internal fun DmsPage(onto: (DmsAction) -> Unit) = Shown("messages", dms, ::afterOn) { state, send -> DmsScreen(state) { send(it); onto(it) } }

@Composable
internal fun NewDmPage(onto: (NewDmAction) -> Unit) = Shown("new", whom, ::afterOn) { state, send -> NewDmScreen(state) { send(it); onto(it) } }
