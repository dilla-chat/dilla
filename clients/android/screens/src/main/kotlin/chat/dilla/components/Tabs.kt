package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.home.HomeTab
import chat.dilla.home.TabsState
import chat.dilla.model.Mark
import kotlin.math.min

/** The four tabs, with the area for gestures under them. They go while the keyboard is open. */
@Composable
fun TabBar(state: TabsState, modifier: Modifier = Modifier, onTab: (HomeTab) -> Unit) {
    if (WindowInsets.ime.getBottom(LocalDensity.current) > 0) return
    val line = Dilla.colors.hairline
    Row(
        modifier.fillMaxWidth().background(Colors.ground2).drawBehind { drawRect(line, size = Size(size.width, 1.dp.toPx())) }.navigationBarsPadding().selectableGroup().semantics { isTraversalGroup = true },
    ) {
        for (tab in HomeTab.entries) {
            val mark = when (tab) { HomeTab.Messages -> state.marks.messages; HomeTab.Activity -> state.marks.activity; HomeTab.Home, HomeTab.You -> Mark.None }
            TabItem(tab, tab == state.active, mark, Modifier.weight(1f)) { onTab(tab) }
        }
    }
}

@Composable
private fun TabItem(tab: HomeTab, active: Boolean, mark: Mark, modifier: Modifier, onClick: () -> Unit) {
    val (label, icon) = when (tab) {
        HomeTab.Home -> Words.homeTab() to Icons.home
        HomeTab.Messages -> Words.searchGroup() to Icons.messages
        HomeTab.Activity -> Words.activityTitle() to Icons.bell
        HomeTab.You -> Words.workspaceGroupYou() to Icons.person
    }
    val count = when (mark) { Mark.None -> 0; is Mark.New -> mark.n; is Mark.Mention -> mark.n }
    val name = if (count == 0) label else "$label · ${Words.layoutRowNew(count)}"
    val color = if (active) Dilla.colors.accentSign else Dilla.colors.textQuiet
    Box(
        modifier.heightIn(min = Sizes.tabs).then(if (active) Modifier.drawBehind { drawRect(Colors.accent, size = Size(size.width, Sizes.tabActiveLine.toPx())) } else Modifier)
            .selectable(active, null, Touch.raised(Sizes.radiusButton), role = Role.Tab, onClick = onClick).semantics { contentDescription = name },
        Alignment.Center,
    ) {
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(Sizes.tabIconGap)) {
            Sign(icon, Sizes.tabIcon, color)
            DillaText(label, if (active) Type.tabLabel.copy(weight = BOLD) else Type.tabLabel, Modifier.unspoken(), color, maxLines = 1)
        }
        // Its left edge stands a little right of the middle, over the corner of the icon.
        if (count > 0) Box(
            Modifier.align(Alignment.TopCenter).offset(x = Sizes.tabMark - Sizes.tabIconGap, y = Sizes.tabMarkTop).sizeIn(minWidth = Sizes.tabMark, minHeight = Sizes.tabMark)
                // Round with one digit at every text size, and longer with more.
                .background(if (mark is Mark.Mention) Colors.warn else Colors.accent, CircleShape).atLeastAsWideAsHigh().padding(horizontal = Sizes.tabIconGap),
            Alignment.Center,
        ) { DillaText("$count", Type.tabLabel.copy(weight = BOLD), Modifier.unspoken(), Colors.inkOnAccent) }
    }
}

internal fun Modifier.atLeastAsWideAsHigh(): Modifier = layout { measurable, constraints ->
    val high = measurable.minIntrinsicHeight(constraints.maxWidth).coerceAtLeast(constraints.minHeight)
    val inside = measurable.measure(constraints.copy(minWidth = high.coerceIn(constraints.minWidth, constraints.maxWidth)))
    layout(inside.width, inside.height) { inside.place(0, 0) }
}
