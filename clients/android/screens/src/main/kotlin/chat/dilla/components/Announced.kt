package chat.dilla.components

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.dp
import chat.dilla.design.plain

/** What a reader is told, and nobody sees. It is one place that is always there and whose [words] change, as only that is sure to be heard. It stands over a list, never in it. */
@Composable
internal fun Announced(words: String?) = Box(Modifier.size(1.dp).semantics { liveRegion = LiveRegionMode.Polite; if (words != null) text = AnnotatedString(plain(words)) })
