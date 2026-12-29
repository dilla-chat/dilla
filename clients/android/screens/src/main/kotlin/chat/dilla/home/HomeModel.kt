package chat.dilla.home

import chat.dilla.model.Banner
import chat.dilla.model.BannerKind
import chat.dilla.model.CallBar
import chat.dilla.model.CallBarAction
import chat.dilla.model.ConnectionLine
import chat.dilla.model.Excerpt
import chat.dilla.model.Host
import chat.dilla.model.Mark
import chat.dilla.model.NotifyChoice
import chat.dilla.model.Person
import chat.dilla.model.Progress
import chat.dilla.model.printed

/**
 * Without a [server] this phone is in none yet, and the [rows] are [HomeRows.NoServer]. [removedFrom]: a server that this account was taken out of, until
 * the person closes that. [servers]: the list under the header, while it is open. [sheet]: what lies over all of it, also over that list. [restored]: how much of the history is here, after this phone was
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
    val removedFrom: String? = null,
    val servers: ServersState? = null,
    val sheet: HomeSheet? = null,
) {
    override fun toString() = printed(server, connection, rows, callBar, tabs, notice, restored, hasGaps, removedFrom, servers, sheet)
}

/** [mentionsElsewhere]: in the other servers of this phone. [writesAs]: the handle, for five seconds after the person came here from another instance. */
data class ServerHead(val name: String, val online: Int, val inVoice: Int, val mentionsElsewhere: Int, val writesAs: String? = null) { override fun toString() = printed(name, online, inVoice, mentionsElsewhere, writesAs) }

/** The servers of this phone by their instance. With one instance no name of it is shown: most people have no other. */
data class ServersState(val groups: List<InstanceGroup>)
/** [lastSeen]: when this phone was last connected to an [instance] that cannot be reached now, and null while it can. */
data class InstanceGroup(val instance: Host, val handle: String, val servers: List<ServerRow>, val lastSeen: String? = null) { override fun toString() = printed(instance, handle, servers, lastSeen) }

/** A server in the list that the header opens. [initials] stand in its tile. [count]: who is there, once it is known. */
data class ServerRow(val id: String, val name: String, val initials: String, val count: ServerCount?, val mark: Mark, val isOpen: Boolean, val muted: Boolean = false) { override fun toString() = printed(name, count, mark, isOpen, muted, id = id) }
data class ServerCount(val online: Int, val inVoice: Int)

/** A conversation with one person or a group. [callTime]: this phone is in a call there, for so long. */
data class DmRow(
    val id: String,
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
    val id: String

    /** [last]: the last message, for the line below the name. [checking]: what is unread is not known yet, so no count is shown. */
    data class Channel(
        override val id: String,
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
    data class Voice(override val id: String, val name: String, val people: List<VoicePerson>, val isAfk: Boolean = false, val count: Int = people.size) : HomeRow { override fun toString() = printed(name, people, isAfk, count, id = id) }

    /** Of [total] channels a folded category still shows [shown]: those with something unread. They come after it as rows of their own. */
    data class Category(override val id: String, val name: String, val folded: Boolean, val shown: Int, val total: Int) : HomeRow { override fun toString() = printed(name, folded, shown, total, id = id) }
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
)

/** What a person asked for by holding something, over Home. */
sealed interface HomeSheet {
    /** What can be done with a text channel. [notify] is null where the channel does as its server. */
    data class Channel(val id: String, val name: String, val server: String, val isUnread: Boolean, val muted: Boolean, val notify: NotifyChoice?) : HomeSheet { override fun toString() = printed(name, server, isUnread, muted, notify, id = id) }
    /** What can be done with a server. */
    data class Server(val id: String, val name: String, val isUnread: Boolean, val muted: Boolean) : HomeSheet { override fun toString() = printed(name, isUnread, muted, id = id) }
    data class Notify(val id: String, val state: NotifyChoiceState) : HomeSheet { override fun toString() = printed(state, id = id) }
    data class Leave(val id: String, val state: LeaveState) : HomeSheet { override fun toString() = printed(state, id = id) }
    /** Whether this phone shall sign out of an instance. */
    data class RemoveInstance(val instance: Host) : HomeSheet { override fun toString() = printed(instance) }
}

/** How much notifies. */
sealed interface NotifyChoiceState {
    val choice: NotifyChoice?

    /** [choice] is null where the channel does as its [server], which is set to [serverChoice]. */
    data class Channel(val name: String, val server: String, override val choice: NotifyChoice?, val serverChoice: NotifyChoice) : NotifyChoiceState { override fun toString() = printed(name, server, choice, serverChoice) }
    data class Server(val name: String, override val choice: NotifyChoice) : NotifyChoiceState { override fun toString() = printed(name, choice) }
}

sealed interface LeaveState {
    val server: String

    data class Asked(override val server: String) : LeaveState { override fun toString() = printed(server) }
    /** The instance was asked, and until it answers there is no way back. */
    data class Leaving(override val server: String) : LeaveState { override fun toString() = printed(server) }
    data class Failed(override val server: String, val code: String) : LeaveState { override fun toString() = printed(server, code) }
    /** The owner cannot leave. */
    data class Owner(override val server: String) : LeaveState { override fun toString() = printed(server) }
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
    data class OpenChannel(val id: String) : HomeAction
    data class OpenVoice(val id: String) : HomeAction
    data class ToggleCategory(val id: String) : HomeAction
    /** The sheet of a channel, text or voice. */
    data class ChannelActions(val id: String) : HomeAction
    /** A channel, or all of a server. */
    data class MarkRead(val id: String) : HomeAction
    data object OpenServers : HomeAction
    data object CloseServers : HomeAction
    data class OpenServer(val id: String) : HomeAction
    /** The sheet of a server. */
    data class ServerActions(val id: String) : HomeAction
    /** To sign in at one more. */
    data object AddInstance : HomeAction
    data object CloseRemoved : HomeAction
    /** The sheet that is open goes, and nothing is done. */
    data object CloseSheet : HomeAction
    data class Mute(val id: String, val on: Boolean) : HomeAction
    /** The sheet for how much notifies, of a channel or a server. */
    data class AskNotify(val id: String) : HomeAction
    /** Null: a channel does as its server. */
    data class Notify(val id: String, val choice: NotifyChoice?) : HomeAction
    data class OpenPins(val id: String) : HomeAction
    data class CopyLink(val id: String) : HomeAction
    /** The question first. */
    data class AskLeave(val id: String) : HomeAction
    data class Leave(val id: String) : HomeAction
    data class RemoveInstance(val instance: Host) : HomeAction
    data object Search : HomeAction
    data class Tab(val tab: HomeTab) : HomeAction
    data object TryAgain : HomeAction
    /** By an invite. */
    data object JoinServer : HomeAction
    data object CloseHistory : HomeAction
    data class OnCall(val action: CallBarAction) : HomeAction
}
