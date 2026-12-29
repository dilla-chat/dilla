package chat.dilla.conversation

import chat.dilla.model.Excerpt
import chat.dilla.model.Loadable
import chat.dilla.model.RemoteId
import chat.dilla.model.printed

/** The threads of a channel. [id]: which channel. [threads]: the one that was answered last comes first. */
data class ThreadsState(val id: RemoteId, val channel: String, val server: String, val threads: Loadable<List<ThreadRow>>) {
    override fun toString() = printed(channel, server, threads)
    companion object {
        /** More than these do not come, and the page says so. */
        const val MOST = 50
    }
}

/** [id]: of the message that started it. [author] is null where nobody knows who wrote that, and [excerpt] where it cannot be shown. [last]: when the last answer came, finished short text. */
data class ThreadRow(val id: String, val author: String?, val excerpt: Excerpt?, val replies: Int, val last: String) { override fun toString() = printed(author, excerpt, replies, last, id = id) }

sealed interface ThreadsAction {
    data object Back : ThreadsAction
    data class Open(val id: String) : ThreadsAction
    data object TryAgain : ThreadsAction
}
