package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.style.TextAlign
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.model.ConnectionLine
import kotlin.math.min

/** The line under the status bar. A screen reader says it when it comes or changes. */
@Composable
fun ConnectionLineView(line: ConnectionLine, modifier: Modifier = Modifier) {
    val text = when (line) {
        ConnectionLine.Offline -> Words.navLinkOffline()
        is ConnectionLine.Connecting -> Words.navLinkConnecting(line.node)
        ConnectionLine.CatchingUp -> Words.s42CatchingUp()
    }
    Row(
        modifier.fillMaxWidth().heightIn(min = Sizes.connectionLine).background(Colors.ground2).lineBelow(Dilla.colors.hairline).padding(horizontal = Sizes.marginRow),
        Arrangement.spacedBy(Sizes.connectionGap, Alignment.CenterHorizontally), Alignment.CenterVertically,
    ) {
        Dot(if (line == ConnectionLine.CatchingUp) Colors.accent else Colors.warn, Sizes.connectionDot)
        DillaText(text, Type.extraSmall, Modifier.weight(1f, fill = false).semantics { liveRegion = LiveRegionMode.Polite }, Dilla.colors.textQuiet, TextAlign.Center)
    }
}
