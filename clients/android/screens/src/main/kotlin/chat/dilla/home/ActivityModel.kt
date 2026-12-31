package chat.dilla.home

import chat.dilla.model.CallBar
import chat.dilla.model.CallBarAction
import chat.dilla.model.ConnectionLine
import chat.dilla.model.Excerpt
import chat.dilla.model.Loadable
import chat.dilla.model.Person
import chat.dilla.model.RemoteId
import chat.dilla.model.printed

/** What happened to the person while they were away, the latest first: [fresh] until they have read it where it was written, and then [earlier]. A row is in one of the two. Nobody who is blocked is in it. */
data class ActivityState(val fresh: Loadable<List<ActivityRow>>, val earlier: List<ActivityRow>, val older: Older, val connection: ConnectionLine?, val callBar: CallBar?, val tabs: TabMarks)
/** Whether there is more to show below. */
enum class Older { None, Offered, Loading }

/** [id]: of the row itself. */
sealed interface ActivityRow {
    val id: RemoteId

    /** [person]: null where this phone never knew who it was. */
    data class Entry(override val id: RemoteId, val person: Person?, val place: ActivityPlace, val time: String, val what: What) : ActivityRow { override fun toString() = printed(person, place, time, what, id = id) }
    /** In a channel that the person can no longer see: neither who nor what is said. It leads nowhere and can be taken away. [channel]: null where this phone never knew its name. */
    data class Gone(override val id: RemoteId, val channel: String?) : ActivityRow { override fun toString() = printed(channel, id = id) }
}
sealed interface ActivityPlace {
    data class Channel(val name: String, val server: String) : ActivityPlace { override fun toString() = printed(name, server) }
    /** With one person. */
    data object Direct : ActivityPlace
    data class Group(val name: String) : ActivityPlace { override fun toString() = printed(name) }
}
sealed interface What {
    data class Mentioned(val excerpt: Excerpt, val how: Addressed) : What
    /** The last message of a conversation that is not read. */
    data class Wrote(val excerpt: Excerpt) : What
    data object MissedCall : What
    /** The message is not there any more. The row leads to its time in the conversation. */
    data object Deleted : What
}

/** [Unknown]: only that it was for them. */
enum class Addressed { ByName, Reply, Everyone, Unknown }

sealed interface ActivityAction {
    /** To what a row is about. */
    data class Open(val id: RemoteId) : ActivityAction
    data class CallBack(val id: RemoteId) : ActivityAction
    /** Takes an [ActivityRow.Gone] away. */
    data class Dismiss(val id: RemoteId) : ActivityAction
    data object ShowOlder : ActivityAction
    data object TryAgain : ActivityAction
    data class Tab(val tab: HomeTab) : ActivityAction
    data class OnCall(val action: CallBarAction) : ActivityAction
}
