package chat.dilla.people

import chat.dilla.model.Loadable
import chat.dilla.model.NotifyChoice
import chat.dilla.model.Person
import chat.dilla.model.RemoteId
import chat.dilla.model.Trust
import chat.dilla.model.printed

/** Who is in the server of a channel, in groups. [channel] and [server] say where the list was opened. [sheet]: what lies over it. */
data class MembersState(val channel: String, val server: String, val groups: Loadable<List<MemberGroup>>, val sheet: PeopleSheet? = null) {
    override fun toString() = printed(channel, server, groups, sheet)
}

/** One group of the list. Its count is that of [members]: the view-model gives each group whole. */
data class MemberGroup(val title: GroupTitle, val members: List<Member>)

/** A role that the instance shows apart comes first, then who is online, who is offline, and the bots. */
sealed interface GroupTitle {
    data class Role(val name: String) : GroupTitle { override fun toString() = printed(name) }
    data object Online : GroupTitle
    data object Offline : GroupTitle
    data object Bots : GroupTitle
}

data class Member(val person: Person, val isOwner: Boolean = false, val isYou: Boolean = false)

/** What lies over a list of people. */
sealed interface PeopleSheet {
    data class Profile(val profile: ProfileState) : PeopleSheet
}

/** A role as the instance gives it. [color]: red, green and blue in one number, as the instance keeps it, 0 for none. */
data class Role(val name: String, val color: Int = 0) { override fun toString() = printed(name, color) }

/** Who a profile is of, which decides what it offers. A bot that is blocked is [Blocked]. */
enum class Relation { You, Other, Blocked, Left, Bot }

/**
 * About one person, opened by a tap on them anywhere. [roles]: those that are shown, at most three; [moreRoles] of them are not. [server]: where they are, or were.
 * What it offers follows [relation]: see [offers].
 */
data class ProfileState(
    val person: Person,
    val server: String,
    val isOwner: Boolean = false,
    val roles: List<Role> = emptyList(),
    val moreRoles: Int = 0,
    val bio: String? = null,
    val relation: Relation = Relation.Other,
    val trust: Trust = Trust.FirstSeen,
    val muted: Boolean = false,
) {
    /** In this order. Yourself: no message, call, report or block, and no mute. Who has left: only Block. Who is blocked: Unblock in its place. */
    val offers: List<ProfileOffer> get() = when (relation) {
        Relation.You -> listOf(ProfileOffer.SafetyNumber)
        Relation.Left -> listOf(ProfileOffer.Block)
        Relation.Blocked -> listOf(ProfileOffer.Message, ProfileOffer.Call, ProfileOffer.Mute, ProfileOffer.SafetyNumber, ProfileOffer.ReportAMessage, ProfileOffer.Unblock)
        Relation.Other, Relation.Bot -> listOf(ProfileOffer.Message, ProfileOffer.Call, ProfileOffer.Mute, ProfileOffer.SafetyNumber, ProfileOffer.ReportAMessage, ProfileOffer.Block)
    }
    override fun toString() = printed(person, server, isOwner, roles, moreRoles, bio, relation, trust, muted)
}

enum class ProfileOffer { Message, Call, Mute, SafetyNumber, ReportAMessage, Block, Unblock }

sealed interface MembersAction {
    data object Back : MembersAction
    /** A tap on a person opens their profile. */
    data class Open(val id: RemoteId) : MembersAction
    /** A long press: the same, as a list has no other sheet of a person. */
    data class Actions(val id: RemoteId) : MembersAction
    data object TryAgain : MembersAction
    data class OnProfile(val action: ProfileAction) : MembersAction
}

sealed interface ProfileAction {
    data object Close : ProfileAction
    data class Message(val id: RemoteId) : ProfileAction
    data class Call(val id: RemoteId) : ProfileAction
    data class Mute(val id: RemoteId, val on: Boolean) : ProfileAction
    data class SafetyNumber(val id: RemoteId) : ProfileAction
    /** The sheet goes, and the conversation shows that person's messages to choose one of. A person as such cannot be reported. */
    data class ReportAMessage(val id: RemoteId) : ProfileAction
    data class Block(val id: RemoteId) : ProfileAction
    data class Unblock(val id: RemoteId) : ProfileAction
}

/** The status that a person shows, chosen by themselves. Invisible looks offline to others. */
enum class StatusChoice { Online, Idle, DoNotDisturb, Invisible }

/** [failed]: the last choice could not be kept; [chosen] is what holds. */
data class StatusState(val chosen: StatusChoice, val failed: Boolean = false)

sealed interface StatusAction {
    data class Choose(val choice: StatusChoice) : StatusAction
    data object Close : StatusAction
}

/** Off; on for the person and not yet for [waitingFor], the first of those who have not; on for everybody here. */
sealed interface HistorySharing {
    data object Off : HistorySharing
    data class OnForYou(val waitingFor: String) : HistorySharing { override fun toString() = printed(waitingFor) }
    data object OnForEveryone : HistorySharing
}

/** About a direct message with one person. [status]: what they wrote as their status. [notify]: null where it does as the phone's own setting says. */
data class DmInfoState(
    val id: RemoteId,
    val person: Person,
    val status: String? = null,
    val muted: Boolean = false,
    val notify: NotifyChoice? = null,
    val history: HistorySharing = HistorySharing.Off,
    val trust: Trust = Trust.NotCompared,
    val blocked: Boolean = false,
) {
    override fun toString() = printed(person, status, muted, notify, history, trust, blocked, id = id)
}

sealed interface DmInfoAction {
    data object Back : DmInfoAction
    data object Call : DmInfoAction
    data object Mute : DmInfoAction
    data object Notify : DmInfoAction
    data class ShareHistory(val on: Boolean) : DmInfoAction
    data object SafetyNumber : DmInfoAction
    data object Block : DmInfoAction
    data object Unblock : DmInfoAction
}
