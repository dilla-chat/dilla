package chat.dilla.conversation

import chat.dilla.model.Excerpt
import chat.dilla.model.Loadable
import chat.dilla.model.Person
import chat.dilla.model.RemoteId
import chat.dilla.model.printed

/**
 * The threads of a channel. [id]: which channel. [threads]: as the page opens, the one that was answered last comes first; after that the page keeps the places by itself until it is opened anew.
 * One that loses its last answer meanwhile stays with none.
 */
data class ThreadsState(val id: RemoteId, val channel: String, val server: String, val threads: Loadable<List<ThreadRow>>) {
    override fun toString() = printed(channel, server, threads)
    companion object {
        /** More than these do not come, and the page says so. */
        const val MOST = 50
    }
}

/** [id]: of the message that started it. [newest]: the last answer, where this phone can show it. [last]: when that came, finished short text. [unread]: how many answers of others are new to this person. */
data class ThreadRow(val id: String, val first: ThreadStart, val newest: Newest?, val replies: Int, val last: String, val unread: Int = 0) { override fun toString() = printed(first, newest, replies, last, unread, id = id) }
/** The message that started a thread. */
sealed interface ThreadStart {
    /** [time]: finished short text. */
    data class Said(val author: Person, val time: String, val excerpt: Excerpt) : ThreadStart { override fun toString() = printed(author, time, excerpt) }
    /** This phone does not have it, or cannot read it. */
    data object Missing : ThreadStart
    data object Removed : ThreadStart
}
/** [author]: null for this person's own. */
data class Newest(val author: String?, val excerpt: Excerpt) { override fun toString() = printed(author, excerpt) }

sealed interface ThreadsAction {
    data object Back : ThreadsAction
    data class Open(val id: String) : ThreadsAction
    data object TryAgain : ThreadsAction
}
