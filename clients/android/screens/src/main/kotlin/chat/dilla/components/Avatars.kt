package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.avatarGround
import chat.dilla.design.fixedSize
import chat.dilla.design.plain
import chat.dilla.design.style
import chat.dilla.model.Person

/** Someone's picture, or their initials on the ground that the name chooses. [speaking] draws the ring outside of [size]. The name stands beside it, so it is silent. */
@Composable
fun Avatar(person: Person, size: Dp, modifier: Modifier = Modifier, speaking: Boolean = false) {
    val edge = Dilla.lengths.speakingRing
    val ring = if (speaking) Modifier.drawBehind {
        val (gap, width) = Sizes.speakingRingGap.toPx() to edge.toPx()
        drawCircle(Colors.live, this.size.minDimension / 2 + gap + width / 2, style = Stroke(width))
    } else Modifier
    // People are round. Who is a program is not.
    val shape = if (person.isBot) RoundedCornerShape(Sizes.radiusCard) else CircleShape
    Box(modifier.then(ring).size(size).clip(shape).background(avatarGround(person.name)), Alignment.Center) {
        val picture = person.picture
        if (picture != null) Dilla.pictures.Picture(picture, Modifier.fillMaxSize(), whole = false)
        else {
            // The letters belong to the disc and grow with it, not with the text of the phone.
            val letters = if (size > Sizes.avatarDmRow) size.value / LARGE_INITIALS else INITIALS_BASE + size.value * INITIALS_SHARE
            BasicText(plain(person.initials), Modifier.fixedSize().unspoken(), Type.micro.copy(weight = BOLD, tracking = 0f).style(Colors.avatarInitials).copy(fontSize = with(LocalDensity.current) { letters.dp.toSp() }), maxLines = 1)
        }
    }
}
/** As drawn in the discs up to 44: 9 in 24, 10 in 28, 12 in 36, 14 in 44. */
private const val INITIALS_BASE = 3f
private const val INITIALS_SHARE = 0.25f
/** And in the larger ones: 17 in 52, 20 in 60, 28 in 84, 44 in 132. */
private const val LARGE_INITIALS = 3f
