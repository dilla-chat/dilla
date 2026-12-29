package chat.dilla.conversation

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import chat.dilla.components.Announced
import chat.dilla.components.writtenBy
import chat.dilla.design.Words
import chat.dilla.model.Excerpt
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageMark
import chat.dilla.model.MessageRow
import chat.dilla.model.excerpt
import chat.dilla.model.holds
import kotlinx.coroutines.delay

/** What a reader is told once, as it comes. After a while it says nothing more: whoever goes through the page later does not meet it. [id]: another one is said again, also with the same words. */
@Composable
internal fun Heard(id: Any?, words: String?) {
    var isOver by remember(id) { mutableStateOf(false) }
    LaunchedEffect(id) { delay(HEARD); isOver = true }
    Announced(words.takeUnless { isOver })
}
/** In milliseconds. */
private const val HEARD = 5000L

internal val MessageRow.isOnItsWay: Boolean get() = MessageMark.Sending in marks || MessageMark.Waiting in marks || MessageMark.NotSent in marks

/** Which messages of others were there. It knows only the last of them and the oldest, as there may be thousands. */
private class Hearing {
    private var last: Set<String>? = null
    private var oldest: String? = null
    var told: List<MessageRow> = emptyList()
        private set

    /** What others wrote that was not there before, the newest first. What was loaded before the oldest, or was on this phone as the page opened, is not new. */
    fun after(rows: List<ConversationRow>) {
        val messages = rows.asReversed().asSequence().mapNotNull { (it as? ConversationRow.Message)?.message }
        val known = last
        val new = if (known == null) emptyList() else {
            val came = mutableListOf<MessageRow>()
            for (message in messages) {
                if (message.id in known) break
                if (!message.own) came += message
                if (message.id == oldest) break
            }
            came
        }
        if (new.isNotEmpty()) told = new
        last = messages.filterNot { it.own }.take(LAST).map { it.id }.toSet()
        oldest = (rows.firstOrNull { it is ConversationRow.Message } as? ConversationRow.Message)?.message?.id
    }
}
private const val LAST = 50

/**
 * The messages that others write while the conversation is open. It stands beside the list and not in it, and lives through the page without messages. What is hidden or
 * blocked is not said, and what was removed meanwhile neither.
 */
@Composable
internal fun HeardMessages(content: Content) {
    val hearing = remember { Hearing() }
    val rows = (content as? Content.Rows)?.rows
    val told = remember(rows) { if (rows != null) hearing.after(rows); hearing.told }
    // As they were when they came: an edit is no other message.
    val excerpts = remember(told) { told.associate { it.id to it.excerpt() } }
    val gone = remember(told, rows) { rows.orEmpty().asReversed().asSequence().take(told.size + LAST).mapNotNull { (it as? ConversationRow.Message)?.message }.filter { it.excerpt() == null || it.excerpt() == Excerpt.Blocked }.map { it.id }.toSet() }
    val said = told.filter { val excerpt = excerpts[it.id]; excerpt != null && excerpt != Excerpt.Blocked && it.id !in gone }
    val newest = said.firstOrNull()
    Heard(told.firstOrNull()?.id, if (newest == null) null else if (said.size > 1) Words.i1NNewMessages(said.size) else excerpts.getValue(newest.id)?.writtenBy(newest.author.name))
}
private fun MessageRow.excerpt(): Excerpt? = if (body is MessageBody.Deleted) null else body.excerpt(opened, holds)
