package chat.dilla.home

import chat.dilla.components.once
import chat.dilla.model.Excerpt
import chat.dilla.model.Person
import chat.dilla.model.RemoteId
import chat.dilla.model.printed
import chat.dilla.model.wordsIn

/**
 * A search over what this phone holds: nothing of it goes to an instance. Channels and people are there at once, and the [answer] follows, first in parts. [scopes]: where a person can search from here, and [scope] is the one they chose. [since]: the day of the oldest message that this
 * phone holds, if it does not hold all of them.
 */
data class SearchState(
    val query: String,
    val scopes: List<SearchScope>,
    val scope: SearchScope,
    val channels: List<FoundChannel>,
    val people: List<Person>,
    val answer: SearchAnswer,
    val since: String?,
) {
    /** Whether there is something to look for in what is typed: signs alone are nothing. */
    val asks: Boolean get() = wordsIn(query) > 0
    /** The engine takes no more, and says nothing then of what there is. */
    val isTooLong: Boolean get() = query.trim().toByteArray().size > MOST_BYTES || wordsIn(query) > MOST_WORDS
    /** The answer to what stands here now. One to an older text or to another choice is none: until its own comes, this search goes on. */
    val messages: SearchAnswer get() = if (answer.query.trim() == query.trim() && answer.scope == scope) answer else SearchAnswer(query, scope, emptyList(), SearchStage.Searching)
    val found: Int get() = channels.once { it.id }.size + people.once { it.id }.size + messages.hits.once { it.id }.size
    val foundNothing: Boolean get() = asks && messages.stage == SearchStage.Ended && found == 0
    override fun toString() = printed(query, scopes, scope, channels, people, answer, since)

    companion object {
        /** So many messages, the newest, an engine gives at most. */
        const val MOST = 50
        private const val MOST_BYTES = 128
        private const val MOST_WORDS = 8
    }
}
/** The messages that were found so far for this [query] in this [scope]. They stay when the search fails. */
data class SearchAnswer(val query: String, val scope: SearchScope, val hits: List<Hit>, val stage: SearchStage) { override fun toString() = printed(query, scope, hits, stage) }
enum class SearchStage { Searching, Ended, Failed }
sealed interface SearchScope {
    data object Everywhere : SearchScope
    /** Already chosen when the search was opened from the channel. */
    data class Channel(val id: RemoteId, val name: String) : SearchScope { override fun toString() = printed(name, id = id) }
    data object DirectMessages : SearchScope
    /** The one that the search was opened from. */
    data class ThisConversation(val id: RemoteId) : SearchScope
}
data class FoundChannel(val id: RemoteId, val name: String, val server: String, val isVoice: Boolean = false) { override fun toString() = printed(name, server, id = id) }
/** A message. [excerpt]: null once the message is not there any more; it leads nowhere then. */
data class Hit(val id: RemoteId, val author: HitAuthor, val place: HitPlace, val time: String, val excerpt: Excerpt?) { override fun toString() = printed(author, place, time, excerpt, id = id) }
sealed interface HitAuthor {
    /** The engine has said so. That it has no name for somebody does not make them the person themselves. */
    data object You : HitAuthor
    data class Named(val name: String) : HitAuthor { override fun toString() = printed(name) }
    data object Unknown : HitAuthor
}
sealed interface HitPlace {
    data class Channel(val name: String) : HitPlace { override fun toString() = printed(name) }
    data object Direct : HitPlace
    data class Group(val name: String) : HitPlace { override fun toString() = printed(name) }
}

sealed interface SearchAction {
    data object Cancel : SearchAction
    data class Search(val query: String) : SearchAction { override fun toString() = printed(query) }
    data class Choose(val scope: SearchScope) : SearchAction
    data class OpenChannel(val id: RemoteId) : SearchAction
    data class OpenPerson(val id: RemoteId) : SearchAction
    data class OpenMessage(val id: RemoteId) : SearchAction
    data object TryAgain : SearchAction
}
