package chat.dilla.people

import chat.dilla.model.Loadable
import chat.dilla.model.MessageRow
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
    /** Of whom the engine does not know how they are. */
    data object Unknown : GroupTitle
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
    /** Null where the engine knows nothing of their safety number. */
    val trust: Trust?,
    val isOwner: Boolean = false,
    val roles: List<Role> = emptyList(),
    val moreRoles: Int = 0,
    val bio: String? = null,
    val relation: Relation = Relation.Other,
    /** Of the direct message with them; null where there is none, and then Mute is not offered: nobody makes a DM only to mute it. */
    val muted: Boolean? = null,
) {
    /**
     * In this order. Yourself: nothing, not even a safety number, which is of others. Who has left: only Block. Who is blocked: Unblock in its place. A bot answers no call.
     * Mute only where there is a DM to mute.
     */
    val offers: List<ProfileOffer> get() = when (relation) {
        Relation.You -> emptyList()
        Relation.Left -> listOf(ProfileOffer.Block)
        Relation.Bot -> listOf(ProfileOffer.Message, ProfileOffer.SafetyNumber, ProfileOffer.ReportAMessage, ProfileOffer.Block)
        Relation.Other, Relation.Blocked -> listOfNotNull(
            ProfileOffer.Message, ProfileOffer.Call, ProfileOffer.Mute.takeIf { muted != null }, ProfileOffer.SafetyNumber, ProfileOffer.ReportAMessage,
            if (relation == Relation.Blocked) ProfileOffer.Unblock else ProfileOffer.Block,
        )
    }
    override fun toString() = printed(person, server, trust, isOwner, roles, moreRoles, bio, relation, muted)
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
    /** Null where the engine knows nothing of their safety number. */
    val trust: Trust?,
    val status: String? = null,
    val muted: Boolean = false,
    val notify: NotifyChoice? = null,
    val history: HistorySharing = HistorySharing.Off,
    val blocked: Boolean = false,
) {
    override fun toString() = printed(person, trust, status, muted, notify, history, blocked, id = id)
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

/**
 * Reporting the message [id] of [author] to the people who run [instance]: the one that was pressed, whatever moves in the list meanwhile.
 * [message]: as it was pressed, while it is asked and sent, for where the conversation has not loaded it; after that null, so that nothing of its words is kept.
 * [channel] and [server] say where it stands. [alsoBlock] is never ticked by the page itself. A person as such cannot be reported, and no reason is asked for.
 */
data class ReportState(
    val id: String,
    val author: ReportAuthor,
    val message: MessageRow?,
    val channel: String,
    val server: String,
    val instance: String,
    val alsoBlock: Boolean = false,
    val step: ReportStep = ReportStep.Asking,
) {
    override fun toString() = printed(author, message, channel, server, instance, alsoBlock, step, id = id)
    companion object {
        fun of(message: MessageRow, channel: String, server: String, instance: String) = ReportState(message.id, ReportAuthor(message.author.id, message.author.name), message, channel, server, instance)
    }
}

/** Of a reported message, all that is kept once its report has been answered: whom to block, and whether they are blocked already, so that it is not offered again. */
data class ReportAuthor(val id: RemoteId, val name: String, val isBlocked: Boolean = false) { override fun toString() = printed(name, isBlocked, id = id) }

sealed interface ReportStep {
    data object Asking : ReportStep
    /** On its way: nothing can be sent again. */
    data object Sending : ReportStep
    /** [blocked]: the author is blocked now, by this report or before. */
    data class Sent(val blocked: Boolean) : ReportStep
    /** The message was deleted meanwhile. [blocked]: the author is blocked already, so it is not offered. */
    data class Deleted(val blocked: Boolean) : ReportStep
    /** The instance said no, with [code] from the list of codes the phones show. */
    data class Refused(val code: String) : ReportStep { override fun toString() = printed(code) }
    /** Nothing left the phone, and nothing is kept. */
    data object Offline : ReportStep
    /** The host does not hold the message any more, which is common in a direct message. [blocked]: as for [Deleted]. */
    data class TooLate(val blocked: Boolean) : ReportStep
}

sealed interface ReportAction {
    data class AlsoBlock(val on: Boolean) : ReportAction
    /** The message that the sheet shows, by its id: the one that was pressed. */
    data class Send(val id: String, val alsoBlock: Boolean) : ReportAction
    /** Back to the question, after a refusal or without a connection. */
    data object TryAgain : ReportAction
    data class Block(val id: RemoteId) : ReportAction
    data object Close : ReportAction
}

/**
 * Comparing safety numbers with [person], by eye. [key]: the key that [blocks] were made of, twelve groups of five digits; the engine gives none where the number is not
 * whole, and then nothing can be ticked. [ticked]: the key the person said all blocks match for. A tick belongs to its key: a new key is not ticked.
 */
data class CompareState(val person: Person, val key: String, val blocks: List<String>, val ticked: String? = null) {
    /** Only twelve blocks, ticked for the key they are of. */
    val canVerify: Boolean get() = blocks.size == BLOCKS && ticked == key
    override fun toString() = printed(person, blocks.size, ticked == key)
    companion object {
        const val BLOCKS = 12
    }
}

sealed interface CompareAction {
    data object Back : CompareAction
    /** [text]: the blocks as they are drawn, with one space between them, and nothing else. */
    data class Copy(val text: String) : CompareAction { override fun toString() = printed(text) }
    /** For [key], or no tick. */
    data class Tick(val key: String?) : CompareAction { override fun toString() = printed(key) }
    /** Of the key that the blocks were made of: the engine verifies that one, never a newer. */
    data class Verify(val key: String) : CompareAction { override fun toString() = printed(key) }
}

