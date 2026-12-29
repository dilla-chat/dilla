package chat.dilla.components

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.FontStyle
import chat.dilla.design.Dilla
import chat.dilla.design.Motion
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.style

/**
 * A row that is [removed], or hidden, while one looks at it keeps its place and its height, as long as it is drawn. What it said fades for the eye alone: a reader and a finger have only what
 * it says now. [row] is drawn with the state that it is given, and does something only where it is live.
 */
@Composable
internal fun <T : Any> RemovedInPlace(now: T, removed: (T) -> Boolean, row: @Composable (now: T, isLive: Boolean) -> Unit) {
    val isRemoved = removed(now)
    val high = remember { intArrayOf(0) }
    val whole = remember { arrayOf<Any?>(null) }
    // As it was, until it has faded, and no longer.
    var was by remember { mutableStateOf<T?>(null) }
    val light = remember(isRemoved) { Animatable(1f) }
    val time = if (Dilla.look.reducedMotion) 0 else Dilla.time(Motion.toast)
    val isGoing = isRemoved && whole[0] != null
    // Here and not after the drawing: the eye would see it gone for one frame, and then again.
    if (!isRemoved) { whole[0] = now; was = null } else if (isGoing) {
        // Nothing but the row as it was is ever put there.
        @Suppress("UNCHECKED_CAST")
        if (time > 0) was = whole[0] as T
        whole[0] = null
    }
    if (isRemoved) LaunchedEffect(Unit) { light.animateTo(0f, tween(time)); was = null }
    val kept = with(LocalDensity.current) { high[0].toDp() }
    Box(if (isRemoved) Modifier.heightIn(min = kept) else Modifier.onSizeChanged { high[0] = it.height }) {
        Box(if (was == null) Modifier else Modifier.graphicsLayer { alpha = 1f - light.value }) { row(now, true) }
        was?.let { Box(Modifier.matchParentSize().clearAndSetSemantics {}.graphicsLayer { alpha = light.value }) { row(it, false) } }
    }
}

/** What stands in the place of a message that nobody can read any more. */
@Composable
internal fun RemovedWords(text: String) = BasicText(text, Modifier.padding(vertical = Sizes.messageStateGap), Type.`interface`.style(Dilla.colors.textQuiet).copy(fontStyle = FontStyle.Italic))

@Composable
internal fun removedWords(isChecked: Boolean): String = if (isChecked) Words.shellMessageDeleted() else Words.shellMessageDeletedUnverified()
