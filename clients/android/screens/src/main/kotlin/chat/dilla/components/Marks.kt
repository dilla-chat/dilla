package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.paint
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.DillaText
import chat.dilla.design.LookSettings
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.model.Mark

/** From here on what stands at the right of a name goes to a line of its own under it (T-410). */
internal val LookSettings.stacks: Boolean get() = textFactor >= 1.5f

/** What a mark says to someone who hears it. */
@Composable
internal fun Mark.spoken(): String? = when (this) {
    Mark.None -> null
    is Mark.New -> Words.layoutRowNew(n)
    is Mark.Mention -> Words.c1C3ServerNMentions(n)
}

/** "3 new" or "@1". A row or a header around it says the same in [spoken]. */
@Composable
fun MarkChip(mark: Mark, modifier: Modifier = Modifier, large: Boolean = false) {
    val (text, ground) = when (mark) {
        Mark.None -> return
        is Mark.New -> Words.layoutRowNew(mark.n) to Colors.accent
        is Mark.Mention -> "@${mark.n}" to Colors.warn
    }
    Box(
        modifier.background(ground, RoundedCornerShape(if (large) Sizes.radiusRow else Sizes.radiusSmall))
            .padding(horizontal = if (large) Sizes.listPadding else Sizes.markPaddingHorizontal, vertical = if (large) 0.dp else Sizes.markPaddingVertical),
    ) { DillaText(text, Type.extraSmall.copy(weight = BOLD), Modifier.unspoken(), Colors.inkOnAccent) }
}

/** A round spot of colour beside the words that say what it means. */
@Composable
internal fun Dot(color: Color, size: Dp, modifier: Modifier = Modifier) = Box(modifier.size(size).background(color, CircleShape))

/** One of the design's drawings. It is silent: what it means, the words beside it or around it say. */
@Composable
internal fun Sign(icon: Int, size: Dp, color: Color, modifier: Modifier = Modifier) = Box(modifier.size(size).paint(painterResource(icon), colorFilter = ColorFilter.tint(color)))
