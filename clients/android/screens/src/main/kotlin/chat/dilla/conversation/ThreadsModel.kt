package chat.dilla.conversation

import chat.dilla.model.Excerpt
import chat.dilla.model.Loadable
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageRow
import chat.dilla.model.Person
import chat.dilla.model.RemoteId
import chat.dilla.model.excerpt
import chat.dilla.model.holds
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

/** [id]: of the message that started it. [newest]: the last answer, where this phone can show it. [last]: when that came, finished short text. [unread]: how many answers of others are new to this person, or null where the app does not know. */
data class ThreadRow(val id: String, val first: ThreadStart, val newest: Newest?, val replies: Int, val last: String, val unread: Int?) { override fun toString() = printed(first, newest, replies, last, unread, id = id) }
/** The message that started a thread. */
sealed interface ThreadStart {
    /** [time]: finished short text. */
    data class Said(val author: Person, val time: String, val excerpt: Excerpt) : ThreadStart { override fun toString() = printed(author, time, excerpt) }
    /** This phone does not have it, or cannot read it. */
    data object Missing : ThreadStart
    /** Not [isChecked]: see [MessageBody.Deleted]. */
    data class Removed(val isChecked: Boolean = true) : ThreadStart
}
/**
 * Of the [message] that started a thread, as this phone has loaded it. [time]: finished short text with its day. The beginning that the engine's list gives says too little: it is empty for one that
 * was removed, and for one that is only a picture.
 */
fun threadStart(message: MessageRow?, time: String): ThreadStart = when {
    message == null -> ThreadStart.Missing
    message.body is MessageBody.Deleted -> ThreadStart.Removed(message.body.isChecked)
    else -> message.body.excerpt(message.opened, message.holds)?.let { ThreadStart.Said(message.author, time, it) } ?: ThreadStart.Missing
}
/** It stands there only where both are known, who wrote it and what. */
data class Newest(val by: By, val excerpt: Excerpt) {
    override fun toString() = printed(by, excerpt)
    sealed interface By {
        data object You : By
        data class Named(val name: String) : By { override fun toString() = printed(name) }
    }
}

sealed interface ThreadsAction {
    data object Back : ThreadsAction
    data class Open(val id: String) : ThreadsAction
    data object TryAgain : ThreadsAction
}
