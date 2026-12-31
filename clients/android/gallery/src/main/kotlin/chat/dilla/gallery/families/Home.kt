package chat.dilla.gallery

import androidx.activity.compose.BackHandler
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import chat.dilla.design.initialsOf
import chat.dilla.home.ActivityAction
import chat.dilla.home.DmsAction
import chat.dilla.home.HomeAction
import chat.dilla.home.HomeRow
import chat.dilla.home.HomeRows
import chat.dilla.home.HomeScreen
import chat.dilla.home.HomeSheet
import chat.dilla.home.HomeState
import chat.dilla.home.HomeTab
import chat.dilla.home.InstanceGroup
import chat.dilla.home.LastMessage
import chat.dilla.home.LeaveState
import chat.dilla.home.NewDmAction
import chat.dilla.home.NotifyChoiceState
import chat.dilla.home.RemoveState
import chat.dilla.home.SearchAction
import chat.dilla.home.ServerCount
import chat.dilla.home.ServerHead
import chat.dilla.home.ServerRow
import chat.dilla.home.ServersState
import chat.dilla.model.ConnectionLine
import chat.dilla.model.Mark
import chat.dilla.model.NotifyChoice
import chat.dilla.model.Progress
import chat.dilla.model.RemoteId

private fun CastServer.row(count: ServerCount?, mark: Mark = Mark.None, isOpen: Boolean = false) = ServerRow(at, name, initialsOf(name), count, mark, isOpen)
private fun group(of: CastServer, vararg rows: ServerRow, reachable: Boolean = true, lastSeen: String? = null) = InstanceGroup(of.at.instance, of.handle, rows.toList(), reachable, lastSeen)

private val here = Cast.midgard.row(ServerCount(online = 4, inVoice = 3), isOpen = true)
internal val servers = ServersState(listOf(
    group(Cast.midgard, here, Cast.vanaheim.row(ServerCount(online = 2, inVoice = 0), Mark.Mention(2))),
    group(Cast.bridgeWatch, Cast.bridgeWatch.row(ServerCount(online = 1, inVoice = 3), Mark.New(5))),
))
private fun oneIsLost(lastSeen: String?) = ServersState(listOf(
    group(Cast.midgard, here, Cast.vanaheim.row(ServerCount(online = 2, inVoice = 0))),
    group(Cast.bridgeWatch, Cast.bridgeWatch.row(count = null), reachable = false, lastSeen = lastSeen),
))

private val ofMain = (main.rows as HomeRows.Ready).rows
private val lounge = ofMain[0] as HomeRow.Voice
private val general = ofMain[1]
private val raids = ofMain[2] as HomeRow.Category
private val harbour = ofMain[6]
private val afk = ofMain[7]
private fun channel(name: String, last: LastMessage? = null, mark: Mark = Mark.None) = HomeRow.Channel(idOf(name), name, last, mark)
/** As the boards of the states draw it: without the people. */
private val counted = lounge.copy(people = emptyList(), count = 3)
private val unread = channel(Cast.Channels.loot, LastMessage(Cast.lin.name, excerptOf("@${Cast.ada.name} ${Cast.Messages.whichChest}")), Mark.Mention(1))
private val planning = channel(Cast.Channels.planning, LastMessage(Cast.bjorn.name, excerptOf(Cast.Messages.thursdayThen)), Mark.New(4))
private val quiet = listOf(Cast.Channels.longName, Cast.Channels.patchNotes, Cast.Channels.random, Cast.Channels.market).map { channel(it) }
private val officers = HomeRow.Category(idOf("officers-category"), Cast.Categories.officers, folded = false, shown = 1, total = 1)
private val foldedHome = main.copy(rows = HomeRows.Ready(listOf(
    counted, channel(Cast.Channels.general), channel(Cast.Channels.announcements).copy(isSlow = true), raids.copy(folded = true, total = 6), unread, planning,
    officers, channel(Cast.Channels.officers).copy(isPrivate = true), afk,
)))
private val vanaheim = main.copy(
    server = ServerHead(Cast.vanaheim.at, Cast.vanaheim.name, online = 2, inVoice = 0, mentionsElsewhere = 0),
    rows = HomeRows.Ready(listOf(
        channel(Cast.Channels.market), channel(Cast.Channels.trades, LastMessage(Cast.kari.name, excerptOf(Cast.Messages.twoTorches)), Mark.New(1)), HomeRow.Voice(idOf("hall"), Cast.Rooms.hall, emptyList()),
    )),
)
private val catchingUp = main.copy(connection = ConnectionLine.CatchingUp, rows = HomeRows.Ready(listOf(
    counted, general, raids, channel(Cast.Channels.loot, LastMessage(Cast.lin.name, excerptOf(Cast.Messages.whichChest))).copy(checking = true), channel(Cast.Channels.longName).copy(checking = true), harbour,
)))

private val notifyOfLoot = HomeSheet.Notify(unread.id, NotifyChoiceState.Channel(unread.name, Cast.midgard.name, NotifyChoice.All, serverChoice = NotifyChoice.Mentions))

private fun HomeState.row(id: RemoteId) = (rows as? HomeRows.Ready)?.rows?.filterIsInstance<HomeRow.Channel>()?.firstOrNull { it.id == id }
private fun HomeState.with(row: HomeRow.Channel) = copy(rows = HomeRows.Ready((rows as HomeRows.Ready).rows.map { if (it.id == row.id) row else it }))

/** What a touch does on Home, as far as this one screen shows it. */
internal fun afterOn(state: HomeState, action: HomeAction): HomeState = when (action) {
    is HomeAction.ToggleCategory -> folded(state, action)
    HomeAction.OpenServers -> if (state.server == null) state else state.copy(servers = servers)
    HomeAction.CloseServers -> state.copy(servers = null)
    is HomeAction.OpenServer -> when (action.id) {
        Cast.midgard.at -> main
        Cast.vanaheim.at -> vanaheim
        else -> vanaheim.copy(server = ServerHead(Cast.bridgeWatch.at, Cast.bridgeWatch.name, online = 1, inVoice = 3, mentionsElsewhere = 2, writesAs = Cast.bridgeWatch.handle))
    }
    is HomeAction.ServerActions -> state.copy(sheet = HomeSheet.Server(action.id, serverOf(action.id).name, isUnread = action.id != Cast.midgard.at, muted = false, isOwner = action.id == Cast.midgard.at, reachable = state.servers!!.groups.single { it.instance == action.id.instance }.reachable))
    is HomeAction.ChannelActions -> state.row(action.id)?.run { state.copy(sheet = HomeSheet.Channel(id, name, state.server!!.name, mark != Mark.None, muted, notify = null)) } ?: state
    is HomeAction.MarkRead -> (state.row(action.id)?.let { state.with(it.copy(mark = Mark.None)) } ?: state).copy(sheet = null)
    is HomeAction.Mute -> (state.row(action.id)?.let { state.with(it.copy(muted = action.on)) } ?: state).copy(sheet = null)
    is HomeAction.AskNotify -> state.copy(sheet = (state.sheet as? HomeSheet.Channel)?.run { HomeSheet.Notify(id, NotifyChoiceState.Channel(name, server, notify, serverChoice = NotifyChoice.Mentions)) }
        ?: HomeSheet.Notify(action.id, NotifyChoiceState.Server(serverOf(action.id).name, NotifyChoice.Mentions)))
    is HomeAction.Notify -> state.copy(sheet = (state.sheet as? HomeSheet.Notify)?.let { it.copy(state = it.state.with(action.choice)) })
    is HomeAction.AskLeave -> state.copy(sheet = HomeSheet.Leave(action.id, serverOf(action.id).name.let { if (action.id == Cast.midgard.at) LeaveState.Owner(it) else LeaveState.Asked(it) }))
    is HomeAction.Leave -> state.copy(sheet = HomeSheet.Leave(action.id, LeaveState.Leaving(serverOf(action.id).name)))
    is HomeAction.OpenPins, is HomeAction.CopyLink, HomeAction.CloseSheet -> state.copy(sheet = null)
    is HomeAction.AskRemoveInstance -> state.copy(sheet = HomeSheet.RemoveInstance(action.instance))
    is HomeAction.RemoveInstance -> state.copy(sheet = HomeSheet.RemoveInstance(action.instance, RemoveState.Removing))
    HomeAction.CloseRemoved -> state.copy(removedFrom = null, lostChannel = null)
    HomeAction.CloseHistory -> state.copy(hasGaps = false, noArchive = false)
    else -> state
}
private fun serverOf(id: RemoteId) = Cast.servers.single { it.at == id }
private fun NotifyChoiceState.with(choice: NotifyChoice?) = when (this) {
    is NotifyChoiceState.Channel -> copy(choice = choice)
    is NotifyChoiceState.Server -> copy(choice = choice ?: this.choice)
    is NotifyChoiceState.Conversation -> copy(choice = choice)
}

/** Home, Messages, Activity and search. */
internal val home = Built(
    fixtures = listOf(
        home("Servers", main.copy(servers = servers)),
        home("R5-4-no-archive", main.copy(noArchive = true)),
        home("R5-4-restoring", main.copy(restored = Progress(3, 10))),
        home("R5-4-restored", main.copy(restored = Progress(10, 10))),
        home("R5-4-some-could-not-be-restored", main.copy(hasGaps = true)),
        home("41-3.1", catchingUp),
        home("C-2.1", vanaheim.copy(removedFrom = Cast.midgard.name)),
        home("States-C-2:lost=channel", vanaheim.copy(lostChannel = Cast.Channels.announcements)),
        home("C-2.2", foldedHome) { state, action ->
            if (action == HomeAction.ToggleCategory(raids.id)) state.copy(rows = HomeRows.Ready((folded(state, action).rows as HomeRows.Ready).rows.let { rows -> if (rows.any { it in quiet }) rows - quiet.toSet() else rows.flatMap { if (it.id == planning.id) listOf(it) + quiet else listOf(it) } }))
            else afterOn(state, action)
        },
        home("C-3.1", main.copy(sheet = HomeSheet.Channel(unread.id, unread.name, Cast.midgard.name, isUnread = true, muted = false, notify = null))),
        home("C-3.2", main.copy(sheet = notifyOfLoot)),
        home("C-4.1", main.copy(sheet = HomeSheet.Leave(Cast.midgard.at, LeaveState.Asked(Cast.midgard.name)))),
        home("C-4.2", main.copy(sheet = HomeSheet.Leave(Cast.midgard.at, LeaveState.Owner(Cast.midgard.name)))),
        home("C-5.1", main.copy(servers = oneIsLost("19:40"))),
        home("C-5.2", main.copy(sheet = HomeSheet.RemoveInstance(Cast.bridgeWatch.at.instance))),
        home("States-C-4:state=actions", main.copy(servers = servers, sheet = HomeSheet.Server(Cast.vanaheim.at, Cast.vanaheim.name, isUnread = true, muted = false))),
        home("States-C-4:state=owner", main.copy(servers = servers, sheet = HomeSheet.Server(Cast.midgard.at, Cast.midgard.name, isUnread = false, muted = false, isOwner = true))),
        home("States-C-4:state=noanswer", main.copy(sheet = HomeSheet.Leave(Cast.midgard.at, LeaveState.NoAnswer(Cast.midgard.name)))),
        home("States-C-5:state=never", main.copy(servers = oneIsLost(lastSeen = null))),
        home("States-C-5:state=failed", main.copy(sheet = HomeSheet.RemoveInstance(Cast.bridgeWatch.at.instance, RemoveState.KeyKept))),
        home("States-C-5:state=unfinished", main.copy(sheet = HomeSheet.RemoveInstance(Cast.bridgeWatch.at.instance, RemoveState.Unfinished))),
    ) + dmFixtures + activityFixtures + searchFixtures,
)

private enum class Aside { Search, NewDm }

/**
 * The four tabs, search and whom to write to, as they lead to each other. The first look after both ways in. A page stays where it was scrolled to while another is
 * in its place. A search that was left is over, and the next one is empty. The tab "You" has no screen yet.
 */
@Composable
internal fun ConnectedHome() {
    var tab by rememberSaveable { mutableStateOf(HomeTab.Home) }
    var aside by rememberSaveable { mutableStateOf<Aside?>(null) }
    val pages = rememberSaveableStateHolder()
    val models = LocalModels.current
    fun open(to: HomeTab) { if (to != HomeTab.You) tab = to }
    fun leave(from: Aside) {
        if (from == Aside.Search) models.forget("search")
        aside = null
    }
    BackHandler(enabled = aside != null || tab != HomeTab.Home) { aside.let { if (it != null) leave(it) else tab = HomeTab.Home } }
    when (aside) {
        Aside.Search -> SearchPage { if (it == SearchAction.Cancel) leave(Aside.Search) }
        Aside.NewDm -> NewDmPage { if (it == NewDmAction.Back) leave(Aside.NewDm) }
        null -> pages.SaveableStateProvider(tab) {
            when (tab) {
                HomeTab.Home -> Shown("home", main, ::afterOn) { state, send -> HomeScreen(state) { send(it); if (it is HomeAction.Tab) open(it.tab) else if (it == HomeAction.Search) aside = Aside.Search } }
                HomeTab.Messages -> DmsPage { if (it is DmsAction.Tab) open(it.tab) else if (it == DmsAction.Search) aside = Aside.Search else if (it == DmsAction.New) aside = Aside.NewDm }
                else -> ActivityPage { if (it is ActivityAction.Tab) open(it.tab) }
            }
        }
    }
}
