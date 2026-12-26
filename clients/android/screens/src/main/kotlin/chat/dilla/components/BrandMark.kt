package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.unit.Dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words

/** The app's mark, the D with its caret, on a tile of this [size]. It is a drawing: who draws it says what it stands for. */
@Composable
fun BrandMark(size: Dp, shape: Shape, modifier: Modifier = Modifier, ground: Color = Colors.brandIcon, letter: Color = Colors.avatarInitials, caret: Color = Colors.accent2) = Box(modifier.size(size).background(ground, shape)) {
    Sign(Icons.brandLetter, size, letter)
    Sign(Icons.brandCaret, size, caret)
}

/** What stands while the app starts. [slow]: it has taken longer than a second, and says so. */
@Composable
fun LaunchPage(slow: Boolean) = Row(
    Modifier.fillMaxSize().background(Colors.ground).glow(Colors.glowOnboarding).safeDrawingPadding().padding(horizontal = Sizes.fieldPadding), Arrangement.spacedBy(Sizes.launchGap, Alignment.CenterHorizontally), Alignment.CenterVertically,
) {
    BrandMark(Sizes.launchTile, RoundedCornerShape(Sizes.launchTileRadius))
    if (slow) DillaText(Words.bootLoadingStatus(), Type.interfaceLarge, color = Dilla.colors.textQuiet)
}
