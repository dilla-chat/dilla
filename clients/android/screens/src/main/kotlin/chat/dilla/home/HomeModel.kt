package chat.dilla.home

import chat.dilla.model.Banner
import chat.dilla.model.BannerKind
import chat.dilla.model.CallBar
import chat.dilla.model.CallBarAction
import chat.dilla.model.ConnectionLine
import chat.dilla.model.Excerpt
import chat.dilla.model.Host
import chat.dilla.model.Mark
import chat.dilla.model.Notice
import chat.dilla.model.NotifyChoice
import chat.dilla.model.OwnTrust
import chat.dilla.model.Person
import chat.dilla.model.Progress
import chat.dilla.model.RemoteId
import chat.dilla.model.StageTileState
import chat.dilla.model.printed

/**
 * Without a [server] this phone is in none yet, and the [rows] are [HomeRows.NoServer]. [removedFrom]: a server that this account was taken out of, until
 * the person closes that. [lostChannel]: a channel that this account can no longer see, or that is gone; of both the server is told. [servers]: the list under the header, while it is open. [sheet]: what lies over all of it, also over that list. [restored]: how much of the history is here, after this phone was
 * added; once all of it is, the view-model takes it away after five seconds. [hasGaps]: some of it could not be restored, until the person closes that.
 */
data class HomeState(
    val server: ServerHead?,
    val connection: ConnectionLine?,
    val rows: HomeRows,
    val callBar: CallBar?,
    val tabs: TabMarks,
    val notice: HomeNotice?,
    val restored: Progress? = null,
    val hasGaps: Boolean = false,
    /** Round 5: the account has no history backup at all; said once, until the person closes it. */
    val noArchive: Boolean = false,
    val removedFrom: String? = null,
    val lostChannel: String? = null,
    /** Something about the person's own account that pauses sending; it stands until the device is removed. */
    val ownTrust: OwnTrust? = null,
    /** The call of a voice channel ended while the person was elsewhere: it says so, and only where the connection dropped is there a way back. */
    val callLost: CallLost? = null,
    /** What the person watches, small, while elsewhere: from the engine's frames only, as on the stage. */
    val small: StageTileState? = null,
    val servers: ServersState? = null,
    val sheet: HomeSheet? = null,
    /** What went wrong just now, as a line above the tabs. */
    val line: Notice? = null,
) {
    override fun toString() = printed(server, connection, rows, callBar, tabs, notice, restored, hasGaps, noArchive, removedFrom, lostChannel, ownTrust, callLost, small, servers, sheet, line)
}

/** [id]: which server, as two can have the same name. [mentionsElsewhere]: in the other servers of this phone. [writesAs]: the handle, for five seconds after the person came here from another instance. */
data class ServerHead(val id: RemoteId, val name: String, val online: Int, val inVoice: Int, val mentionsElsewhere: Int, val writesAs: String? = null) { override fun toString() = printed(name, online, inVoice, mentionsElsewhere, writesAs, id = id) }

/** The servers of this phone by their instance. With one instance no name of it is shown: most people have no other. */
data class ServersState(val groups: List<InstanceGroup>)
/** [lastSeen]: when this phone was last connected to an [instance] that is not [reachable] now. It can be unknown, as after an instance was added and never answered. */
data class InstanceGroup(val instance: Host, val handle: String, val servers: List<ServerRow>, val reachable: Boolean = true, val lastSeen: String? = null) { override fun toString() = printed(instance, handle, servers, reachable, lastSeen) }

/** A server in the list that the header opens. [initials] stand in its tile. [count]: who is there, once it is known. */
data class ServerRow(val id: RemoteId, val name: String, val initials: String, val count: ServerCount?, val mark: Mark, val isOpen: Boolean, val muted: Boolean = false) { override fun toString() = printed(name, count, mark, isOpen, muted, id = id) }
data class ServerCount(val online: Int, val inVoice: Int)

/** A conversation with one person or a group. [callTime]: this phone is in a call there, for so long. */
data class DmRow(
    val id: RemoteId,
    val people: List<Person>,
    val title: String,
    val preview: DmPreview,
    val time: String,
    val mark: Mark,
    val muted: Boolean,
    val callTime: String?,
) {
    override fun toString() = printed(people, title, preview, time, mark, muted, callTime, id = id)
}
/** The last message, by who wrote it. */
sealed interface DmPreview {
    data class FromThem(val excerpt: Excerpt) : DmPreview
    data class FromYou(val excerpt: Excerpt) : DmPreview
    /** In a group. */
    data class FromMember(val name: String, val excerpt: Excerpt) : DmPreview { override fun toString() = printed(name, excerpt) }
    data object NoMessages : DmPreview
}

sealed interface HomeRows {
    data object Loading : HomeRows
    data object Failed : HomeRows
    /** The account at this [instance] is in no server. */
    data class NoServer(val instance: Host, val handle: String) : HomeRows { override fun toString() = printed(instance, handle) }
    data class Ready(val rows: List<HomeRow>) : HomeRows
}

sealed interface HomeRow {
    val id: RemoteId

    /** [last]: the last message, for the line below the name. [checking]: what is unread is not known yet, so no count is shown. */
    data class Channel(
        override val id: RemoteId,
        val name: String,
        val last: LastMessage?,
        val mark: Mark,
        val isPrivate: Boolean = false,
        val isSlow: Boolean = false,
        val muted: Boolean = false,
        val checking: Boolean = false,
    ) : HomeRow {
        override fun toString() = printed(name, last, mark, isPrivate, isSlow, muted, checking, id = id)
    }

    /** [count]: how many are there. It can be known before the [people] are, who then are none. */
    data class Voice(override val id: RemoteId, val name: String, val people: List<VoicePerson>, val isAfk: Boolean = false, val count: Int = people.size) : HomeRow { override fun toString() = printed(name, people, isAfk, count, id = id) }

    /** Of [total] channels a folded category still shows [shown]: those with something unread. They come after it as rows of their own. */
    data class Category(override val id: RemoteId, val name: String, val folded: Boolean, val shown: Int, val total: Int) : HomeRow { override fun toString() = printed(name, folded, shown, total, id = id) }
}

/** [author] is null where the text says itself who did what. Of a blocked person the row draws no name either. The screen puts the two together, so that neither turns the other's letters round. */
data class LastMessage(val author: String?, val excerpt: Excerpt) { override fun toString() = printed(author, excerpt) }

/** Someone in a voice channel. The row has room for one sign; which of them comes first is the view's to know. */
data class VoicePerson(
    val person: Person,
    val isYou: Boolean = false,
    val speaking: Boolean = false,
    val live: Boolean = false,
    val microphoneOff: Boolean = false,
    val soundOff: Boolean = false,
    /** Away from the phone for a while, as the instance says. */
    val idle: Boolean = false,
    val mutedByModerator: Boolean = false,
)

/** The one sign a person carries besides speaking, by what matters most (clients/phone-core/cases/voice.json, people). */
enum class VoiceMark { None, Muted, Deafened, MutedByModerator, Idle }

val VoicePerson.mark: VoiceMark get() = when {
    mutedByModerator -> VoiceMark.MutedByModerator
    soundOff -> VoiceMark.Deafened
    microphoneOff -> VoiceMark.Muted
    idle -> VoiceMark.Idle
    else -> VoiceMark.None
}

/** What a person asked for by holding something, over Home. */
sealed interface HomeSheet {
    /** What can be done with a text channel. [notify] is null where the channel does as its server. */
    data class Channel(val id: RemoteId, val name: String, val server: String, val isUnread: Boolean, val muted: Boolean, val notify: NotifyChoice?) : HomeSheet { override fun toString() = printed(name, server, isUnread, muted, notify, id = id) }
    /** What can be done with a server. An owner is told that they cannot leave it. While its instance is not [reachable], nobody can. */
    data class Server(val id: RemoteId, val name: String, val isUnread: Boolean, val muted: Boolean, val isOwner: Boolean = false, val reachable: Boolean = true) : HomeSheet { override fun toString() = printed(name, isUnread, muted, isOwner, reachable, id = id) }
    /** [failed]: the last choice could not be kept, with this code. The [state] is what holds. */
    data class Notify(val id: RemoteId, val state: NotifyChoiceState, val failed: String? = null) : HomeSheet { override fun toString() = printed(state, failed, id = id) }
    data class Leave(val id: RemoteId, val state: LeaveState) : HomeSheet { override fun toString() = printed(state, id = id) }
    /** Whether this phone shall delete all that it holds for an instance. The instance is told nothing. */
    data class RemoveInstance(val instance: Host, val state: RemoveState = RemoveState.Asked) : HomeSheet { override fun toString() = printed(instance, state) }
}

/** How much notifies. */
sealed interface NotifyChoiceState {
    val choice: NotifyChoice?

    /** [choice] is null where the channel does as its [server], which is set to [serverChoice]. */
    data class Channel(val name: String, val server: String, override val choice: NotifyChoice?, val serverChoice: NotifyChoice) : NotifyChoiceState { override fun toString() = printed(name, server, choice, serverChoice) }
    data class Server(val name: String, override val choice: NotifyChoice) : NotifyChoiceState { override fun toString() = printed(name, choice) }
    /** With a person or a group. [choice] is null where it does as the phone's own setting, which is [phoneChoice]. */
    data class Conversation(val title: String, override val choice: NotifyChoice?, val phoneChoice: NotifyChoice) : NotifyChoiceState { override fun toString() = printed(title, choice, phoneChoice) }
}

sealed interface LeaveState {
    val server: String

    data class Asked(override val server: String) : LeaveState { override fun toString() = printed(server) }
    /** The instance was asked, and there is no way back. It always ends: by the answer, or as [NoAnswer] when the engine has waited long enough. */
    data class Leaving(override val server: String) : LeaveState { override fun toString() = printed(server) }
    data class Failed(override val server: String, val code: String) : LeaveState { override fun toString() = printed(server, code) }
    /** The person may be out already. To ask again does no harm, and the list of servers says what is true once the instance answers. */
    data class NoAnswer(override val server: String) : LeaveState { override fun toString() = printed(server) }
    /** The owner cannot leave. Also where the instance refuses because the person has become the owner meanwhile. */
    data class Owner(override val server: String) : LeaveState { override fun toString() = printed(server) }
}

enum class RemoveState {
    Asked,
    Removing,
    /** The phone's store of keys refused, and nothing was deleted. */
    KeyKept,
    /** The key is gone, and the rest could not be deleted yet. The instance stays in the list, so that it can be removed again. */
    Unfinished,
}

enum class HomeNotice(override val kind: BannerKind) : Banner {
    /** The instance wants a newer app. */
    AppTooOld(BannerKind.Error),
    /** The app wants a newer instance. */
    InstanceTooOld(BannerKind.Error),
}

enum class HomeTab { Home, Messages, Activity, You }
/** What is unread behind the two tabs that carry a mark. */
data class TabMarks(val messages: Mark, val activity: Mark)
data class TabsState(val active: HomeTab, val marks: TabMarks)

sealed interface TabsAction {
    data class Tab(val tab: HomeTab) : TabsAction
}

sealed interface HomeAction {
    /** The person's devices, to remove one. */
    data object OpenDevices : HomeAction
    /** Back into the call that was lost. */
    data object Rejoin : HomeAction
    /** To the room with what is watched, large again. */
    data object OpenStage : HomeAction
    /** The small line of what went wrong: swiped away, dismissed, or its time is up. */
    data object DismissLine : HomeAction
    /** Not to watch any more; the call goes on. */
    data object StopWatching : HomeAction
    data class OpenChannel(val id: RemoteId) : HomeAction
    data class OpenVoice(val id: RemoteId) : HomeAction
    data class ToggleCategory(val id: RemoteId) : HomeAction
    /** The sheet of a channel, text or voice. */
    data class ChannelActions(val id: RemoteId) : HomeAction
    /** A channel, or all of a server. */
    data class MarkRead(val id: RemoteId) : HomeAction
    data object OpenServers : HomeAction
    data object CloseServers : HomeAction
    data class OpenServer(val id: RemoteId) : HomeAction
    /** The sheet of a server. */
    data class ServerActions(val id: RemoteId) : HomeAction
    /** To sign in at one more. */
    data object AddInstance : HomeAction
    /** That a server or a channel is gone has been read. */
    data object CloseRemoved : HomeAction
    /** The sheet that is open goes, and nothing is done. */
    data object CloseSheet : HomeAction
    data class Mute(val id: RemoteId, val on: Boolean) : HomeAction
    /** The sheet for how much notifies, of a channel or a server. */
    data class AskNotify(val id: RemoteId) : HomeAction
    /** Null: a channel does as its server. */
    data class Notify(val id: RemoteId, val choice: NotifyChoice?) : HomeAction
    data class OpenPins(val id: RemoteId) : HomeAction
    data class CopyLink(val id: RemoteId) : HomeAction
    /** The question first. */
    data class AskLeave(val id: RemoteId) : HomeAction
    data class Leave(val id: RemoteId) : HomeAction
    /** The question first. */
    data class AskRemoveInstance(val instance: Host) : HomeAction
    data class RemoveInstance(val instance: Host) : HomeAction
    data object Search : HomeAction
    data class Tab(val tab: HomeTab) : HomeAction
    data object TryAgain : HomeAction
    /** By an invite. */
    data object JoinServer : HomeAction
    data object CloseHistory : HomeAction
    data class OnCall(val action: CallBarAction) : HomeAction
}

/** The call in [room] ended for this phone. [dropped]: the connection was lost, and Rejoin may bring it back; any other end the engine does not name is said neutrally. */
data class CallLost(val room: String, val dropped: Boolean) { override fun toString() = printed(room, dropped) }

