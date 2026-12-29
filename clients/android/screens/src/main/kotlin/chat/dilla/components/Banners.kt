package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.model.BannerKind
import kotlin.math.min

/**
 * One block under the header or in a form, with at most one button. Of several problems a screen shows only the most severe. A
 * reader is told of it as it comes. [counts]: a number in the [text] runs down, and that is not told again each time. [isBusy]: what it says goes on by itself.
 * [isTold]: the page tells it itself, as where the block can be out of sight.
 */
@Composable
fun BannerBlock(kind: BannerKind, text: String, modifier: Modifier = Modifier, second: String? = null, button: String? = null, counts: Boolean = false, isBusy: Boolean = false, isTold: Boolean = false, onButton: () -> Unit = {}) {
    val side = when (kind) {
        BannerKind.News -> Dilla.colors.decorationFaint
        BannerKind.Warning -> Colors.warn
        BannerKind.Error -> Colors.danger
    }
    val first = remember { text }
    val isNews = !isTold && (!counts || text == first)
    val shape = RoundedCornerShape(Sizes.radiusButton)
    val edge = if (Dilla.look.contrast && kind == BannerKind.Warning) Colors.warn else Dilla.colors.cardEdge
    Row(
        modifier.fillMaxWidth().heightIn(min = Sizes.bannerMinHeight).clip(shape).background(Colors.surface).border(1.dp, edge, shape)
            .drawWithContent { drawContent(); drawRect(side, size = Size(Sizes.bannerEdge.toPx(), size.height)) }
            .padding(start = Sizes.bannerEdge + Sizes.bannerPaddingStart, top = Sizes.bannerPadding, end = Sizes.bannerPadding, bottom = Sizes.bannerPadding),
        Arrangement.spacedBy(Sizes.bannerGap), Alignment.CenterVertically,
    ) {
        if (isBusy) Spinner()
        Column(Modifier.weight(1f)) {
            Column(Modifier.semantics(mergeDescendants = true) { if (isNews) liveRegion = if (kind == BannerKind.Error) LiveRegionMode.Assertive else LiveRegionMode.Polite }) {
                DillaText(text, Type.interfaceLarge, color = Colors.text)
                if (second != null) DillaText(second, Type.extraSmall, Modifier.padding(top = Sizes.textGapSmall), Dilla.colors.textQuiet)
            }
            if (button != null && Dilla.look.stacks) SmallButton(button, onButton, Modifier.padding(top = Sizes.bannerPadding))
        }
        if (button != null && !Dilla.look.stacks) SmallButton(button, onButton)
    }
}
