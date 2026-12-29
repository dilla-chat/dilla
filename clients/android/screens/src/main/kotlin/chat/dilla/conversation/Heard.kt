package chat.dilla.conversation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.dp
import chat.dilla.components.writtenBy
import chat.dilla.design.plain
import chat.dilla.model.Enclosed
import chat.dilla.model.Excerpt
import chat.dilla.model.FileCard
import chat.dilla.model.MessageRow
import chat.dilla.model.excerpt
import kotlinx.coroutines.delay

/**
 * What a reader is told once, as it comes. It is one place that is always there and whose words change, as only that is sure to be heard. After a while it
 * says nothing more: whoever goes through the page later does not meet it. [id]: another one is said again, also with the same words.
 */
@Composable
internal fun Heard(id: String?, words: String?) {
    var isOver by remember(id) { mutableStateOf(false) }
    LaunchedEffect(id) { delay(HEARD); isOver = true }
    Box(Modifier.size(1.dp).semantics { liveRegion = LiveRegionMode.Polite; if (words != null && !isOver) text = AnnotatedString(plain(words)) })
}
/** In milliseconds. */
private const val HEARD = 5000L

/** The [newest] message, if it came while the conversation was open and somebody else wrote it. What is hidden or blocked is not said. */
@Composable
internal fun HeardMessages(newest: MessageRow?) {
    val first = remember { newest?.id }
    val isNew = newest != null && newest.id != first && !newest.own
    // As it was when it came: an edit is no other message.
    val excerpt = remember(newest?.id) { newest?.excerpt() }
    Heard(newest?.id.takeIf { isNew }, if (isNew && excerpt != null && excerpt != Excerpt.Blocked) excerpt.writtenBy(newest.author.name) else null)
}
private fun MessageRow.excerpt(): Excerpt? {
    val pictures = files.count { it is FileCard.Picture }
    return body.excerpt(opened, holds = if (files.isEmpty()) null else Excerpt.Holds(if (pictures == files.size) Enclosed.Picture else Enclosed.File, files.size))
}
