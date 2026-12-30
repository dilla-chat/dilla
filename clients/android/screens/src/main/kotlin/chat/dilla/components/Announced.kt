package chat.dilla.components

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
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
import chat.dilla.design.plain
import kotlinx.coroutines.delay

/** What a reader is told, and nobody sees. It is one place that is always there and whose [words] change, as only that is sure to be heard. It stands over a list, never in it. */
@Composable
internal fun Announced(words: String?) = Box(Modifier.size(1.dp).semantics { liveRegion = LiveRegionMode.Polite; if (words != null) text = AnnotatedString(plain(words)) })

/**
 * What a reader is told once, as it comes. After a while it says nothing more: whoever goes through the page later does not meet it. [id]: another one is said again, also with the same words.
 * [stays]: it stands nowhere else, and so does not go.
 */
@Composable
internal fun Heard(id: Any?, words: String?, stays: Boolean = false) {
    val last = remember { arrayOf<String?>(null) }
    var isOver by remember(id) { mutableStateOf(false) }
    // Where the same words stand there still nothing would change, and nothing be said: they go for a moment.
    var isAgain by remember(id) { mutableStateOf(words != null && last[0] == words) }
    LaunchedEffect(id) { if (isAgain) { delay(BETWEEN); isAgain = false }; delay(HEARD); isOver = true }
    val now = words.takeUnless { isOver && !stays || isAgain }
    SideEffect { last[0] = now }
    Announced(now)
}
private const val BETWEEN = 100L
/** In milliseconds. */
private const val HEARD = 5000L
