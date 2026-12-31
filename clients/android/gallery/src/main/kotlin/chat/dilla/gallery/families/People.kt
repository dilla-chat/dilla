package chat.dilla.gallery

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import chat.dilla.components.GroupLabel
import chat.dilla.components.PhoneHeader
import chat.dilla.components.SettingsRow
import chat.dilla.components.SheetOver
import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationRow
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationSheet
import chat.dilla.conversation.ConversationState
import chat.dilla.conversation.JustBlocked
import chat.dilla.conversation.Place
import chat.dilla.design.Colors
import chat.dilla.design.Words
import chat.dilla.gallery.Written.message
import chat.dilla.gallery.Written.text
import chat.dilla.home.HomeAction
import chat.dilla.home.HomeScreen
import chat.dilla.home.HomeState
import chat.dilla.model.FieldClosed
import chat.dilla.model.FieldPlace
import chat.dilla.model.FieldState
import chat.dilla.model.Loadable
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageActionKind
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageMark
import chat.dilla.model.MessageRow
import chat.dilla.model.OwnTrust
import chat.dilla.model.Presence
import chat.dilla.model.Trust
import chat.dilla.model.TrustStop
import chat.dilla.people.CompareAction
import chat.dilla.people.CompareScreen
import chat.dilla.people.CompareState
import chat.dilla.people.DmInfoAction
import chat.dilla.people.DmInfoScreen
import chat.dilla.people.DmInfoState
import chat.dilla.people.GroupTitle
import chat.dilla.people.HistorySharing
import chat.dilla.people.Member
import chat.dilla.people.MemberGroup
import chat.dilla.people.MembersAction
import chat.dilla.people.MembersScreen
import chat.dilla.people.MembersState
import chat.dilla.people.PeopleSheet
import chat.dilla.people.ProfileAction
import chat.dilla.people.ProfileState
import chat.dilla.people.Relation
import chat.dilla.people.ReportAction
import chat.dilla.people.ReportState
import chat.dilla.people.ReportStep
import chat.dilla.people.Role
import chat.dilla.people.StatusAction
import chat.dilla.people.StatusSheet
import chat.dilla.people.StatusState

private val mira = Cast.mira.person()
private val bjorn = Cast.bjorn.person(Presence.Idle)
private val sam = Cast.sam.person(Presence.DoNotDisturb)
private val ada = Cast.ada.person()
private val lin = Cast.lin.person(Presence.Offline)
private val kari = Cast.kari.person(Presence.Offline)
private val rota = Cast.rota.person()
private val everybody = listOf(mira, bjorn, sam, ada, lin, kari, rota)

/** By role, online, offline and bots, as on the board. */
internal val members = MembersState(
    Cast.Channels.general, Cast.midgard.name,
    Loadable.Ready(listOf(
        MemberGroup(GroupTitle.Role(Cast.Categories.officers), listOf(Member(mira, isOwner = true))),
        MemberGroup(GroupTitle.Online, listOf(Member(bjorn), Member(sam), Member(ada, isYou = true))),
        MemberGroup(GroupTitle.Offline, listOf(Member(lin), Member(kari))),
        MemberGroup(GroupTitle.Bots, listOf(Member(rota))),
    )),
)

/** Three roles in the colours of the board, and seven more. */
internal val bjornsProfile = ProfileState(
    bjorn, Cast.midgard.name, Trust.FirstSeen,
    roles = listOf(Role(Cast.Roles.raider, Colors.avatarGround4.toArgb()), Role(Cast.Roles.keys, Colors.avatarGround0.toArgb()), Role(Cast.Roles.snacks, Colors.avatarGround6.toArgb())), moreRoles = 7,
    bio = Cast.Profiles.bjornBio, muted = false,
)

/** The one profile that each person of the list opens: the board draws Björn's. */
private fun profileOf(person: chat.dilla.model.Person) = if (person == bjorn) bjornsProfile else ProfileState(
    person, Cast.midgard.name, trust = null, isOwner = person == mira, relation = when (person) { ada -> Relation.You; rota -> Relation.Bot; else -> Relation.Other },
)

private fun afterOn(state: MembersState, action: MembersAction): MembersState = when (action) {
    is MembersAction.Open -> state.copy(sheet = PeopleSheet.Profile(profileOf(everybody.single { it.id == action.id })))
    is MembersAction.Actions -> state.copy(sheet = PeopleSheet.Profile(profileOf(everybody.single { it.id == action.id })))
    is MembersAction.OnProfile -> when (val asked = action.action) {
        is ProfileAction.Mute -> state.copy(sheet = (state.sheet as? PeopleSheet.Profile)?.let { PeopleSheet.Profile(it.profile.copy(muted = asked.on)) })
        is ProfileAction.Block -> state.copy(sheet = (state.sheet as? PeopleSheet.Profile)?.let { PeopleSheet.Profile(it.profile.copy(relation = Relation.Blocked)) })
        is ProfileAction.Unblock -> state.copy(sheet = (state.sheet as? PeopleSheet.Profile)?.let { PeopleSheet.Profile(it.profile.copy(relation = Relation.Other)) })
        else -> state.copy(sheet = null)
    }
    MembersAction.TryAgain -> members
    MembersAction.Back -> state
}
private fun afterOn(state: StatusState, action: StatusAction): StatusState = when (action) {
    is StatusAction.Choose -> state.copy(chosen = action.choice, failed = false)
    StatusAction.Close -> state
}
private fun afterOn(state: DmInfoState, action: DmInfoAction): DmInfoState = when (action) {
    DmInfoAction.Mute -> state.copy(muted = !state.muted)
    is DmInfoAction.ShareHistory -> state.copy(history = if (action.on) HistorySharing.OnForYou(state.person.name) else HistorySharing.Off)
    DmInfoAction.Block -> state.copy(blocked = true)
    DmInfoAction.Unblock -> state.copy(blocked = false)
    else -> state
}

private fun members(id: String, state: MembersState) = fixture(id, state, next = ::afterOn) { shown, send -> MembersScreen(shown, send) }
private fun status(id: String, state: StatusState) = fixture(id, state, next = ::afterOn) { shown, send -> SheetOver({ StatusSheet(shown, send) }) { YouUnder() } }
private fun dmInfo(id: String, state: DmInfoState) = fixture(id, state, next = ::afterOn) { shown, send -> DmInfoScreen(shown, send) }

/** The page of the person's own account, as far as the board draws it under the sheet. It is built with the You family. */
@Composable
private fun YouUnder() = Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing)) {
    PhoneHeader(Words.workspaceGroupYou(), {})
    GroupLabel(Words.settingsRedesignNavGroupAccount())
    SettingsRow(Words.profileTitle(), {})
    SettingsRow(Words.factorSettingsTitle(), {}, hint = Words.mYouNOfTotalCodesLeft(8, 10))
    SettingsRow(Words.settingsRedesignNavDevicesSync(), {}, hint = Words.devicesCapOther(2))
}

internal val miraInfo = DmInfoState(idOf("dm-mira"), mira, Trust.NotCompared, status = Cast.Profiles.adaStatus, history = HistorySharing.OnForYou(mira.name))

private val tor = Cast.tor.person(Presence.Offline)
private val today = ConversationRow.Day("today", "Today")
private val torsActions = listOf(MessageActionKind.React, MessageActionKind.Reply, MessageActionKind.CopyText, MessageActionKind.MarkUnread, MessageActionKind.Report, MessageActionKind.Block)
private val gold = message("gold", tor, "20:02", text(Cast.Messages.cheapGold), actions = torsActions)
private val generalHere = Place.Channel(Cast.Channels.general, Cast.midgard.name, members = 5)

/** What the board ChannelReport draws behind its sheets. */
internal val inChannel = ConversationState(
    idOf("room-1"), generalHere,
    Content.Rows(listOf(today) + listOf(message("raid", bjorn, "19:52", text(Cast.Messages.raidTonight)), gold, message("shields", ada, "20:05", text(Cast.Messages.shields)), message("list", mira, "20:11", text(Cast.Messages.packingList))).map { ConversationRow.Message(it) }),
    FieldState.Open("", FieldPlace.Channel(Cast.Channels.general)),
)
/** The same rows, with Tor's message changed. */
internal fun withTor(change: MessageRow.() -> MessageRow) = (inChannel.content as Content.Rows).let { rows -> rows.copy(rows = rows.rows.map { if (it is ConversationRow.Message && it.message.id == gold.id) ConversationRow.Message(it.message.change()) else it }) }
/** The code that the board draws. */
private const val REFUSED = "E-403"
internal val report = ReportState.of(gold, Cast.Channels.general, Cast.midgard.name, Cast.Hosts.midgard)

/** A DM with Tor, whose messages the host no longer holds. */
internal val tooLate = ConversationState(
    tor.id, Place.Dm(tor, "@${tor.handle} · offline"),
    Content.Rows(listOf(ConversationRow.Day("yesterday", Cast.days[0])) + listOf(message("last", tor, "23:41", text(Cast.Messages.lastChance), actions = torsActions), message("hello", tor, "23:41", text(Cast.Messages.hello), startsGroup = false, actions = torsActions)).map { ConversationRow.Message(it) }),
    FieldState.Open("", FieldPlace.Person(tor.name)),
    sheet = ConversationSheet.Report(ReportState.of(message("last", tor, "23:41", text(Cast.Messages.lastChance), actions = torsActions), Cast.Channels.general, Cast.midgard.name, Cast.Hosts.midgard).copy(message = null, step = ReportStep.TooLate(blocked = false))),
)

private fun reporting(step: ReportStep = ReportStep.Asking, alsoBlock: Boolean = false, tor: MessageRow.() -> MessageRow = { this }) =
    inChannel.copy(content = withTor(tor), sheet = ConversationSheet.Report(report.copy(step = step, alsoBlock = alsoBlock, message = report.message.takeIf { step == ReportStep.Asking || step == ReportStep.Sending })))
private val reported: MessageRow.() -> MessageRow = { copy(marks = setOf(MessageMark.Reported)) }
private val folded: MessageRow.() -> MessageRow = { copy(body = MessageBody.Blocked(null), marks = marks + MessageMark.Reported) }
private val blockedOnly: MessageRow.() -> MessageRow = { copy(body = MessageBody.Blocked(null)) }
private val justBlocked = inChannel.copy(content = withTor(blockedOnly), justBlocked = JustBlocked(tor.id, tor.name))

/** What the app does with a report and a block, as the board's prototype does. */
private fun afterOn(state: ConversationState, action: ConversationAction): ConversationState {
    val asked = (state.sheet as? ConversationSheet.Report)?.report
    return when (action) {
        is ConversationAction.OnReport -> when (val it = action.action) {
            is ReportAction.AlsoBlock -> state.copy(sheet = asked?.let { ConversationSheet.Report(it.copy(alsoBlock = (action.action as ReportAction.AlsoBlock).on)) })
            is ReportAction.Send -> state.copy(content = withTor(if (it.alsoBlock) folded else reported), sheet = asked?.let { ConversationSheet.Report(it.copy(step = ReportStep.Sent(it.alsoBlock), message = null)) })
            ReportAction.TryAgain -> state.copy(sheet = asked?.let { ConversationSheet.Report(it.copy(step = ReportStep.Asking, message = report.message)) })
            is ReportAction.Block -> state.copy(content = withTor(blockedOnly), sheet = null, justBlocked = JustBlocked(tor.id, tor.name))
            ReportAction.Close -> state.copy(sheet = null)
        }
        is ConversationAction.Act -> when (val it = action.action) {
            MessageAction.OpenActions -> state.copy(sheet = ConversationSheet.Actions(action.id, recent))
            is MessageAction.Do -> when (it.kind) {
                MessageActionKind.Report -> state.copy(sheet = ConversationSheet.Report(report))
                MessageActionKind.Block -> state.copy(content = withTor(blockedOnly), sheet = null, justBlocked = JustBlocked(tor.id, tor.name))
                else -> state.copy(sheet = null)
            }
            MessageAction.ShowBlocked -> state.copy(content = withTor { copy(body = MessageBody.Blocked(text(Cast.Messages.cheapGold))) })
            else -> state
        }
        is ConversationAction.Unblock -> state.copy(content = withTor { this }, justBlocked = null)
        ConversationAction.CloseBlocked -> state.copy(justBlocked = null)
        ConversationAction.CloseSheet -> state.copy(sheet = null)
        else -> state
    }
}
private fun channel(id: String, state: ConversationState) = fixture(id, state, next = ::afterOn) { shown, send -> ConversationScreen(shown) { _, action -> send(action) } }

/** Twelve blocks with Mira, ticked as on the board. */
internal val compare = CompareState(mira, KEY, Cast.safetyNumber, ticked = KEY)
/** Of the key, which nobody sees: 64 hexadecimal digits. */
private const val KEY = "a1"
private val sealed = message("retry", mira, "19:58", text(Cast.Messages.sealedCommand))
/** A DM with Mira where sending waits for [stop]. */
internal fun pausedWithMira(stop: TrustStop, vararg rows: MessageRow) = ConversationState(
    mira.id, Place.Dm(mira, "@${mira.handle} · online"),
    Content.Rows(listOf(today) + rows.map { ConversationRow.Message(it) }), FieldState.Closed(FieldClosed.Paused(stop)),
)
internal val changed = pausedWithMira(TrustStop.PersonChanged(mira.name), sealed, message("standup", ada, "20:07", text(Cast.Messages.afterStandup)))
internal val nothingToCompare = pausedWithMira(TrustStop.NothingToCompare, sealed)
private fun afterOn(state: CompareState, action: CompareAction): CompareState = if (action is CompareAction.Tick) state.copy(ticked = action.key) else state
private fun compare(id: String, state: CompareState) = fixture(id, state, next = ::afterOn) { shown, send -> CompareScreen(shown, send) }
private fun home(id: String, state: HomeState) = fixture<HomeState, HomeAction>(id, state) { shown, send -> HomeScreen(shown, send) }

/** Path 8: report a message and block its author. */
@Composable
private fun ReportWalk() = Shown("report", inChannel, ::afterOn) { state, send -> ConversationScreen(state) { _, action -> send(action) } }

/** People, reporting, blocking and safety numbers. */
internal val people = Built(
    fixtures = listOf(
        members("H-1.1", members),
        members("H-1.2", members.copy(sheet = PeopleSheet.Profile(bjornsProfile))),
        status("H-1.3", StatusState(chat.dilla.people.StatusChoice.Online)),
        dmInfo("G-2.1", miraInfo),
        channel("ChannelReport:start=none", inChannel),
        channel("ChannelReport:start=actions", inChannel.copy(sheet = ConversationSheet.Actions(report.id, recent))),
        channel("ChannelReport:start=report", reporting()),
        channel("ChannelReport:start=reportblock", reporting(alsoBlock = true)),
        channel("ChannelReport:start=sending", reporting(ReportStep.Sending, alsoBlock = true)),
        channel("ChannelReport:start=sent", reporting(ReportStep.Sent(blocked = false), tor = reported)),
        channel("ChannelReport:start=sentblocked", reporting(ReportStep.Sent(blocked = true), alsoBlock = true, tor = folded)),
        channel("ChannelReport:start=gone", reporting(ReportStep.Deleted(blocked = false)) { copy(body = MessageBody.Deleted(), actions = emptyList()) }),
        channel("ChannelReport:start=refused", reporting(ReportStep.Refused(REFUSED))),
        channel("ChannelReport:start=offline", reporting(ReportStep.Offline)),
        channel("ChannelReport:start=blocked", inChannel.copy(content = withTor(blockedOnly))),
        channel("ChannelReport:start=toast", justBlocked),
        channel("H-2.1", reporting(alsoBlock = true)),
        channel("H-2.2", reporting(ReportStep.Sending, alsoBlock = true)),
        channel("H-2.3", reporting(ReportStep.Sent(blocked = true), alsoBlock = true, tor = folded)),
        channel("H-3.1", reporting(ReportStep.Deleted(blocked = false)) { copy(body = MessageBody.Deleted(), actions = emptyList()) }),
        channel("H-3.2", reporting(ReportStep.Refused(REFUSED))),
        channel("H-3.3", reporting(ReportStep.Offline)),
        channel("H-4.1", inChannel.copy(content = withTor(blockedOnly))),
        channel("H-4.2", justBlocked),
        channel("ReportLate", tooLate),
        compare("44-4.1", compare),
        channel("44-4.2", changed),
        home("44-4.3", main.copy(ownTrust = OwnTrust.UnknownDevice)),
        home("44-5.1", main.copy(ownTrust = OwnTrust.OtherIdentity)),
        channel("44-5.2", nothingToCompare),
    ),
    walks = listOf(Walk(8) { ReportWalk() }),
)
