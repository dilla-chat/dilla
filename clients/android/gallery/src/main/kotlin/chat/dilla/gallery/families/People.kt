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
import chat.dilla.design.Colors
import chat.dilla.design.Words
import chat.dilla.model.Loadable
import chat.dilla.model.Presence
import chat.dilla.model.Trust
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

/** People, reporting, blocking and safety numbers. */
internal val people = Built(
    fixtures = listOf(
        members("H-1.1", members),
        members("H-1.2", members.copy(sheet = PeopleSheet.Profile(bjornsProfile))),
        status("H-1.3", StatusState(chat.dilla.people.StatusChoice.Online)),
        dmInfo("G-2.1", miraInfo),
    ),
    later = setOf(
        "ChannelReport:start=none", "ChannelReport:start=actions", "ChannelReport:start=report", "ChannelReport:start=reportblock", "ChannelReport:start=sending", "ChannelReport:start=sent",
        "ChannelReport:start=sentblocked", "ChannelReport:start=gone", "ChannelReport:start=refused", "ChannelReport:start=offline", "ChannelReport:start=blocked", "ChannelReport:start=toast",
        "ReportLate", "44-4.1", "44-4.2", "44-4.3", "44-5.1", "44-5.2", "H-2.1", "H-2.2", "H-2.3", "H-3.1", "H-3.2", "H-3.3", "H-4.1", "H-4.2",
    ),
)
