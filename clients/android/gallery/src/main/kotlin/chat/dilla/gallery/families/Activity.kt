package chat.dilla.gallery

import androidx.compose.runtime.Composable
import chat.dilla.home.ActivityAction
import chat.dilla.home.ActivityPlace
import chat.dilla.home.ActivityRow
import chat.dilla.home.ActivityScreen
import chat.dilla.home.ActivityState
import chat.dilla.home.Addressed
import chat.dilla.home.Older
import chat.dilla.home.TabMarks
import chat.dilla.home.What
import chat.dilla.model.Excerpt
import chat.dilla.model.Enclosed
import chat.dilla.model.Loadable
import chat.dilla.model.Mark

private fun entry(id: String, person: CastPerson, place: ActivityPlace, time: String, what: What) = ActivityRow.Entry(idOf(id), person.person(), place, time, what)
private fun inChannel(name: String) = ActivityPlace.Channel(name, Cast.midgard.name)

internal val activity = ActivityState(
    fresh = Loadable.Ready(listOf(
        entry("mention-map", Cast.mira, inChannel(Cast.Channels.general), "20:11", What.Mentioned(excerptOf(Cast.Messages.theMap), Addressed.ByName)),
        entry("dm-outbox", Cast.mira, ActivityPlace.Direct, "20:14", What.Wrote(excerptOf(Cast.Messages.outbox))),
        entry("call-sam", Cast.sam, ActivityPlace.Direct, "19:02", What.MissedCall),
    )),
    earlier = listOf(
        entry("mention-rota", Cast.bjorn, inChannel(Cast.Channels.random), Cast.times[0], What.Mentioned(excerptOf(Cast.Messages.rotaLooksRight), Addressed.ByName)),
        entry("mention-loot", Cast.lin, inChannel(Cast.Channels.loot), Cast.times[1], What.Deleted),
    ),
    older = Older.Offered, connection = null, callBar = null, main.tabs,
)
private val three = ActivityPlace.Group("${Cast.sam.name}, ${Cast.lin.name}, ${Cast.bjorn.name}")
private val kinds = listOf(
    entry("reply", Cast.mira, inChannel(Cast.Channels.general), "20:14", What.Mentioned(Excerpt.Holds(Enclosed.Picture, 2), Addressed.Reply)),
    entry("everyone", Cast.bjorn, inChannel(Cast.Channels.random), "20:12", What.Mentioned(excerptOf(Cast.Messages.rotaIsUp), Addressed.Everyone)),
    entry("left", Cast.kari, inChannel(Cast.Channels.loot), "20:11", What.Mentioned(excerptOf(Cast.Messages.noKey), Addressed.Unknown)).copy(person = null),
    entry("group-poll", Cast.lin, three, "19:40", What.Wrote(Excerpt.Holds(Enclosed.Poll))),
    entry("group-call", Cast.sam, three, "19:02", What.MissedCall),
    ActivityRow.Gone(idOf("no-name"), channel = null),
)
private val nothing = activity.copy(fresh = Loadable.Ready(emptyList()), earlier = emptyList(), older = Older.None)

private fun afterOn(state: ActivityState, action: ActivityAction): ActivityState = when (action) {
    is ActivityAction.Dismiss -> state.copy(fresh = (state.fresh as? Loadable.Ready)?.let { ready -> Loadable.Ready(ready.value.filter { it.id != action.id }) } ?: state.fresh, earlier = state.earlier.filter { it.id != action.id })
    ActivityAction.ShowOlder -> state.copy(older = Older.Loading)
    ActivityAction.TryAgain -> activity
    else -> state
}
private fun activity(id: String, state: ActivityState) = fixture(id, state, next = ::afterOn) { shown, send -> ActivityScreen(shown, send) }

internal val activityFixtures = listOf(
    activity("Activity", activity),
    activity("G-2.2", nothing.copy(fresh = Loadable.Loading)),
    activity("G-2.3", nothing.copy(tabs = TabMarks(Mark.None, Mark.None))),
    activity("Activity:state=failed", nothing.copy(fresh = Loadable.Failed)),
    activity("Activity:state=kinds", nothing.copy(fresh = Loadable.Ready(kinds), tabs = TabMarks(activity.tabs.messages, Mark.Mention(6)))),
    activity("Activity:state=gone", nothing.copy(fresh = Loadable.Ready(listOf(ActivityRow.Gone(idOf("mention-officers"), Cast.Channels.officers))), tabs = TabMarks(activity.tabs.messages, Mark.Mention(1)))),
)

@Composable
internal fun ActivityPage(onto: (ActivityAction) -> Unit) = Shown("activity", activity, ::afterOn) { state, send -> ActivityScreen(state) { send(it); onto(it) } }
