package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.dropShadow
import androidx.compose.ui.draw.paint
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.shadow.Shadow
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dash
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.LookSettings
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.spokenName
import chat.dilla.design.style
import chat.dilla.model.Mark
import kotlin.math.min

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

/** The small words in capitals: a shared screen, a camera, and somebody who is a program. */
enum class Tag { Live, Cam, Bot }
private data class TagWords(val drawn: String, val spoken: String)
@Composable
private fun Tag.words(): TagWords = when (this) {
    Tag.Live -> TagWords(Words.voiceRoomLive(), Words.voiceRoomLive())
    Tag.Cam -> TagWords(drawn = Words.voiceRoomCam(), spoken = Words.voiceCameraOn())
    Tag.Bot -> TagWords(Words.layoutProfileBot(), Words.layoutProfileBot())
}
@Composable
internal fun Tag.spoken(): String = words().spoken

/** [silent]: what is around it already says [spoken]. */
@Composable
fun TagView(tag: Tag, modifier: Modifier = Modifier, silent: Boolean = false) {
    val (drawn, spoken) = tag.words()
    val shape = RoundedCornerShape(Sizes.radiusTag)
    // Live is the one that asks for a look.
    val look = if (tag == Tag.Live) Modifier.background(Colors.danger, shape).padding(horizontal = Sizes.markTagPaddingSide)
    else Modifier.border(1.dp, Dilla.colors.controlEdge, shape).padding(horizontal = Sizes.markTagPaddingSideWithBorder)
    Box(modifier.heightIn(min = if (Dilla.look.stacks) Sizes.markTagHeightLargestText else Sizes.markTagHeight).then(look), Alignment.Center) {
        DillaText(drawn, Type.mark, if (silent) Modifier.unspoken() else Modifier.semantics { spokenName = spoken }, if (tag == Tag.Live) Colors.inkOnAccent else Colors.textStrong)
    }
}

/** What is selected: an edge at its left in [color], and with more contrast a line around it, in the card's edge (the board gives the line no colour of its own; both phones). */
@Composable
internal fun Modifier.selectedEdge(color: Color): Modifier {
    val (edge, outline) = Dilla.lengths.run { selectedEdge to selectedOutline }
    val line = Dilla.colors.cardEdge
    return drawWithContent {
        drawContent()
        drawRect(color, size = Size(edge.toPx(), size.height))
        val width = outline.toPx()
        if (width > 0f) drawRect(line, Offset(width / 2, width / 2), Size(size.width - width, size.height - width), style = Stroke(width))
    }
}

/** The dashes around what can be added or shown. */
internal val DASH = Dash(Sizes.dash, Sizes.dashGap)

/** A border of dashes. */
internal fun Modifier.dashed(dash: Dash, color: Color, radius: Dp): Modifier = drawWithContent {
    drawContent()
    val width = 1.dp.toPx()
    drawRoundRect(color, Offset(width / 2, width / 2), Size(size.width - width, size.height - width), CornerRadius(radius.toPx()), Stroke(width, pathEffect = PathEffect.dashPathEffect(floatArrayOf(dash.length.toPx(), dash.gap.toPx()))))
}

/** The shadow under what floats over the page. [opacity] in %. */
internal fun Modifier.shadowed(shape: Shape, y: Dp, blur: Dp, opacity: Int): Modifier = dropShadow(shape, Shadow(blur, offset = DpOffset(0.dp, y), alpha = opacity / WHOLE))
/** All of it, in %. */
internal const val WHOLE = 100f

/** A round spot of colour beside the words that say what it means. */
@Composable
internal fun Dot(color: Color, size: Dp, modifier: Modifier = Modifier) = Box(modifier.size(size).background(color, CircleShape))

/** One of the design's drawings. It is silent: what it means, the words beside it or around it say. */
@Composable
internal fun Sign(icon: Int, size: Dp, color: Color, modifier: Modifier = Modifier) = Box(modifier.size(size).paint(painterResource(icon), colorFilter = ColorFilter.tint(color)))
