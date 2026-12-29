package chat.dilla.conversation

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import chat.dilla.components.Announced
import chat.dilla.components.name
import chat.dilla.components.words
import chat.dilla.components.writtenBy
import chat.dilla.design.Words
import chat.dilla.model.Change
import chat.dilla.model.ChangeStep
import chat.dilla.model.Excerpt
import chat.dilla.model.FieldState
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageMark
import chat.dilla.model.MessageRow
import chat.dilla.model.excerpt
import chat.dilla.model.holds
import kotlinx.coroutines.delay

/** What a reader is told once, as it comes. After a while it says nothing more: whoever goes through the page later does not meet it. [id]: another one is said again, also with the same words. */
@Composable
internal fun Heard(id: Any?, words: String?) {
    val last = remember { arrayOf<String?>(null) }
    var isOver by remember(id) { mutableStateOf(false) }
    // Where the same words stand there still nothing would change, and nothing be said: they go for a moment.
    var isAgain by remember(id) { mutableStateOf(words != null && last[0] == words) }
    LaunchedEffect(id) { if (isAgain) { delay(BETWEEN); isAgain = false }; delay(HEARD); isOver = true }
    val now = words.takeUnless { isOver || isAgain }
    SideEffect { last[0] = now }
    Announced(now)
}
private const val BETWEEN = 100L
/** In milliseconds. */
private const val HEARD = 5000L

/** The same, once it [isThere] and was not before. [atFirst]: also if it was there from the start. */
@Composable
internal fun HeardAsItComes(isThere: Boolean, words: String, atFirst: Boolean = false) {
    var before by remember { mutableStateOf(isThere && !atFirst) }
    var isNew by remember { mutableStateOf(false) }
    LaunchedEffect(isThere) { isNew = isThere && !before; before = isThere }
    Heard(isNew, words.takeIf { isNew && isThere })
}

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

/** A message that was not sent, or a [change] of one that was not saved. */
private data class Failure(val message: MessageRow, val change: Change?)
private class Failures {
    private var known: Set<Pair<String, String?>>? = null
    private var oldest: String? = null
    var told: List<Failure> = emptyList()
        private set
    var number = 0
        private set

    /** Those that were not there a moment before. What had failed as the page opened, or in older messages that were loaded, is not new. */
    fun after(rows: List<ConversationRow>) {
        val now = mutableListOf<Failure>()
        for (row in rows.asReversed()) {
            val message = (row as? ConversationRow.Message)?.message ?: continue
            if (MessageMark.NotSent in message.marks) now += Failure(message, null) else message.shownChanges.filter { it.step == ChangeStep.Failed }.mapTo(now) { Failure(message, it) }
            if (message.id == oldest) break
        }
        val before = known
        val new = if (before == null) emptyList() else now.filter { (it.message.id to it.change?.id) !in before }
        if (new.isNotEmpty()) { told = new; number++ }
        // Of what was given up, or is on its way again, nothing more is said.
        else if (told.none { was -> now.any { it.message.id == was.message.id && it.change?.id == was.change?.id } }) told = emptyList()
        known = now.map { it.message.id to it.change?.id }.toSet()
        oldest = (rows.firstOrNull { it is ConversationRow.Message } as? ConversationRow.Message)?.message?.id
    }
}
/** What failed, in the words that the message shows. Several at once are one. */
@Composable
internal fun HeardFailures(content: Content) {
    val failures = remember { Failures() }
    val rows = (content as? Content.Rows)?.rows
    val number = remember(rows) { if (rows != null) failures.after(rows); failures.number }
    val told = failures.told
    val one = told.singleOrNull()
    Heard(number, when { told.isEmpty() -> null; one == null -> Words.s48NFailed(told.size); one.change == null -> Words.shellMessageFailed(); else -> Words.d2ChangeRowChangeNotSaved(one.change.name(spoken = true)) })
}

/** How many files came into the tray: not those of a draft that is opened, and not after one was taken away. */
@Composable
internal fun HeardFiles(field: FieldState) {
    val open = field as? FieldState.Open
    val files = open?.files.orEmpty().map { it.id }.toSet()
    val before = remember { mutableStateOf(open?.writing to files) }
    var added by remember { mutableIntStateOf(0) }
    var number by remember { mutableIntStateOf(0) }
    LaunchedEffect(open?.writing, files) {
        val (writing, had) = before.value
        val new = (files - had).size
        before.value = open?.writing to files
        if (new > 0 && writing == open?.writing) { added = new; number++ }
    }
    Heard(number, if (added > 0) Words.e3SeveralFilesNFilesAdded(added) else null)
}
