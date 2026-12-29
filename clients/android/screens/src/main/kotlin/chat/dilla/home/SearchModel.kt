package chat.dilla.home

import chat.dilla.model.Excerpt
import chat.dilla.model.Loadable
import chat.dilla.model.Person
import chat.dilla.model.RemoteId
import chat.dilla.model.printed

/**
 * A search over what this phone holds: nothing of it goes to an instance. Channels and people are there at once, and [messages] follow; those are of no
 * interest while nothing is typed. [scopes]: where a person can search from here, and [scope] is the one they chose. [since]: the day of the oldest message that this
 * phone holds, if it does not hold all of them.
 */
data class SearchState(
    val query: String,
    val scopes: List<SearchScope>,
    val scope: SearchScope,
    val channels: List<FoundChannel>,
    val people: List<Person>,
    val messages: Loadable<List<Hit>>,
    val since: String?,
) {
    val foundNothing: Boolean get() = query.isNotBlank() && channels.isEmpty() && people.isEmpty() && (messages as? Loadable.Ready)?.value?.isEmpty() == true
    override fun toString() = printed(query, scopes, scope, channels, people, messages, since)
}
sealed interface SearchScope {
    data object Everywhere : SearchScope
    /** Already chosen when the search was opened from the channel. */
    data class Channel(val id: RemoteId, val name: String) : SearchScope { override fun toString() = printed(name, id = id) }
    data object DirectMessages : SearchScope
    /** The one that the search was opened from. */
    data class ThisConversation(val id: RemoteId) : SearchScope
}
data class FoundChannel(val id: RemoteId, val name: String, val server: String) { override fun toString() = printed(name, server, id = id) }
/** A message. [author]: null for the person themselves. [channel]: null in a direct message. [excerpt]: null once the message is not there any more; it leads nowhere then. */
data class Hit(val id: RemoteId, val author: String?, val channel: String?, val time: String, val excerpt: Excerpt?) { override fun toString() = printed(author, channel, time, excerpt, id = id) }

sealed interface SearchAction {
    data object Cancel : SearchAction
    data class Search(val query: String) : SearchAction { override fun toString() = printed(query) }
    data class Choose(val scope: SearchScope) : SearchAction
    data class OpenChannel(val id: RemoteId) : SearchAction
    data class OpenPerson(val id: RemoteId) : SearchAction
    data class OpenMessage(val id: RemoteId) : SearchAction
    data object TryAgain : SearchAction
}
