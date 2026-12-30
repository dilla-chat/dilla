package chat.dilla.design

import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.lerp

/**
 * A length of round 5 at the phone's text size: drawn at the smallest (0.85), the normal and the large one (1.3), and in a straight line
 * between them; above and under them it keeps the nearest.
 */
@Composable
@ReadOnlyComposable
fun stepped(normal: Dp, smallest: Dp, large: Dp): Dp {
    val factor = Dilla.look.textFactor
    return when {
        factor <= SMALLEST_FACTOR -> smallest
        factor <= 1f -> lerp(smallest, normal, (factor - SMALLEST_FACTOR) / (1f - SMALLEST_FACTOR))
        factor <= LARGE_FACTOR -> lerp(normal, large, (factor - 1f) / (LARGE_FACTOR - 1f))
        else -> large
    }
}

/** From the first accessibility size (above 1.3) the avatar moves into the name's line and the body takes the whole width (round 5). */
val LookSettings.railFolds: Boolean get() = textFactor > LARGE_FACTOR
