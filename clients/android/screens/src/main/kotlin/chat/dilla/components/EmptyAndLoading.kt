package chat.dilla.components

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.CollectionInfo
import androidx.compose.ui.semantics.CollectionItemInfo
import androidx.compose.ui.semantics.collectionInfo
import androidx.compose.ui.semantics.collectionItemInfo
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.style.TextAlign
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Motion
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.time

/** Where a list would be: a sign, what it is, one sentence, and at most one thing to do about it. */
@Composable
fun EmptyPage(icon: Int, title: String, text: String, modifier: Modifier = Modifier, button: String? = null, onButton: () -> Unit = {}) = Column(
    modifier.fillMaxWidth().padding(Sizes.emptyPadding), horizontalAlignment = Alignment.CenterHorizontally,
) {
    Ring(icon, Dilla.colors.textQuiet, Modifier.padding(bottom = Sizes.emptyMarkBelow))
    DillaText(title, Type.medium, Modifier.semantics { heading() }, Colors.text, TextAlign.Center)
    DillaText(text, Type.interfaceLarge, Modifier.padding(top = Sizes.fieldGap), Dilla.colors.textQuiet, TextAlign.Center)
    if (button != null) DillaButton(button, onButton, Modifier.padding(top = Sizes.formButtonTop))
}

/** Bars in the shape of what comes. They are silent: a word near them says that it is on its way. [pictures]: each row begins with a disc. */
@Composable
fun LoadingRows(modifier: Modifier = Modifier, pictures: Boolean = false, count: Int = SKELETON.size) {
    val sweep = Dilla.time(Motion.loadingSweep)
    val light = if (sweep == 0) STILL else rememberInfiniteTransition(label = "loading").animateFloat(1f, DIMMED, infiniteRepeatable(tween(sweep / 2, easing = LinearEasing), RepeatMode.Reverse), label = "light")
    Column(modifier.graphicsLayer { alpha = light.value }) {
        for ((name, text) in SKELETON.take(count)) Row(Modifier.fillMaxWidth().height(Sizes.skeletonRow).padding(horizontal = Sizes.marginRow), Arrangement.spacedBy(Sizes.dmRowGap), Alignment.CenterVertically) {
            if (pictures) Box(Modifier.size(Sizes.avatarMessage).background(Colors.surfaceHigh, CircleShape))
            Column(Modifier.weight(1f), Arrangement.spacedBy(Sizes.skeletonLineGap)) {
                Box(Modifier.fillMaxWidth(name).height(Sizes.skeletonNameHeight).background(Colors.surfaceHigh, RoundedCornerShape(Sizes.radiusTag)))
                Box(Modifier.fillMaxWidth(text).height(Sizes.skeletonTextHeight).background(Colors.surface2, RoundedCornerShape(Sizes.radiusTag)))
            }
        }
    }
}
private val STILL = mutableStateOf(1f)
private const val DIMMED = 0.5f
/** How much of the width a name and a text take, as drawn. */
private val SKELETON = listOf(0.62f to 0.52f, 0.44f to 0.70f, 0.78f to 0.38f, 0.52f to 0.58f, 0.70f to 0.48f, 0.38f to 0.62f, 0.58f to 0.44f, 0.48f to 0.78f)

/** Of a list of rows, how many there are: it draws only those in sight, and a reader would hear no more of them. Each says with [itemOfList] which it is. */
internal fun Modifier.listOfItems(count: Int): Modifier = semantics { collectionInfo = CollectionInfo(rowCount = count, columnCount = 1) }
internal fun Modifier.itemOfList(at: Int): Modifier = semantics { collectionItemInfo = CollectionItemInfo(rowIndex = at, rowSpan = 1, columnIndex = 0, columnSpan = 1) }
