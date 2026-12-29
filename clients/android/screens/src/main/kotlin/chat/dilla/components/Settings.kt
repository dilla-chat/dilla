package chat.dilla.components

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.toggleable
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.layout.layout
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Motion
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.at
import chat.dilla.design.style
import kotlin.math.min
import kotlin.math.roundToInt

/** Over a group of rows. */
@Composable
fun GroupLabel(text: String, modifier: Modifier = Modifier) = DillaText(
    text, Type.micro.copy(weight = Type.body.weight), modifier.padding(start = Sizes.marginRow, top = Sizes.groupLabelPaddingTop, end = Sizes.marginRow, bottom = Sizes.groupLabelPaddingBottom).semantics { heading() }, Dilla.colors.textQuiet,
)

/** A name with a line below, and at its right a control. With large text what is short goes under the name. */
@Composable
private fun SettingsFrame(title: String, second: String?, modifier: Modifier, color: Color, hint: String? = null, control: (@Composable () -> Unit)? = null) {
    val large = Dilla.look.stacks
    Row(
        modifier.fillMaxWidth().heightIn(min = if (second == null) Sizes.settingsRow else Sizes.settingsRowTwoLines).lineBelow(Dilla.colors.hairline).padding(horizontal = Sizes.marginRow, vertical = if (large) Sizes.largestSettingsRowPadding else Sizes.settingsRowPadding),
        Arrangement.spacedBy(Sizes.settingsRowGap), Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f), Arrangement.spacedBy(Sizes.textGapSmall)) {
            DillaText(title, Type.row, color = color)
            if (second != null) DillaText(second, Type.`interface`, color = Dilla.colors.textQuiet)
            if (hint != null && large) DillaText(hint, Type.`interface`, color = Dilla.colors.textQuiet)
        }
        if (hint != null && !large) DillaText(hint, Type.`interface`, Modifier.atMost(Sizes.rowValueMax / WHOLE), Dilla.colors.textQuiet, TextAlign.End)
        control?.invoke()
    }
}
/** No wider than this [part] of the room there is, and no wider than it needs. A weight would keep what it does not use from the others. */
internal fun Modifier.atMost(part: Float) = layout { measurable, room ->
    val inside = measurable.measure(room.copy(minWidth = 0, maxWidth = (room.maxWidth * part).roundToInt()))
    layout(inside.width, inside.height) { inside.place(0, 0) }
}

/** A row that leads somewhere or does something. [hint]: how things are there. */
@Composable
fun SettingsRow(title: String, onClick: () -> Unit, modifier: Modifier = Modifier, hint: String? = null, second: String? = null, danger: Boolean = false, leadsOn: Boolean = true) =
    SettingsFrame(title, second, modifier.clickable(null, Touch.raised(Sizes.radiusRow), role = Role.Button, onClick = onClick), if (danger) Colors.danger else Colors.text, hint) {
        if (leadsOn) Sign(Icons.chevronRight, if (Dilla.look.stacks) Sizes.rowSign else Sizes.serverSwitchIcon, Dilla.colors.decoration)
    }

/** Something that is on or off, and says which of them in a word. The whole row turns it. */
@Composable
fun SwitchRow(title: String, on: Boolean, onChange: (Boolean) -> Unit, modifier: Modifier = Modifier, second: String? = null, enabled: Boolean = true) {
    val state = if (on) Words.voiceRoomOn() else Words.voiceRoomOff()
    SettingsFrame(
        title, second, modifier.toggleable(on, null, Touch.raised(Sizes.radiusRow), enabled, Role.Switch, onChange).semantics { stateDescription = state }, if (enabled) Colors.text else Dilla.colors.textQuiet,
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(Sizes.fieldGap), verticalAlignment = Alignment.CenterVertically) {
            DillaText(state, Type.`interface`, Modifier.unspoken(), Dilla.colors.textQuiet)
            SwitchSign(on)
        }
    }
}

@Composable
private fun SwitchSign(on: Boolean) {
    val at by animateFloatAsState(if (on) 1f else 0f, Dilla.tween(Motion.press), label = "switch")
    val edge = if (Dilla.look.contrast) Dilla.colors.controlEdge else Color.Transparent
    Box(Modifier.size(Sizes.switchWidth, Sizes.switchHeight).drawBehind {
        val round = CornerRadius(size.height / 2)
        drawRoundRect(if (on) Colors.accent else Colors.controlEdge, cornerRadius = round)
        drawRoundRect(edge, cornerRadius = round, style = Stroke(1.dp.toPx()))
        val knob = Sizes.switchKnob.toPx()
        val inset = Sizes.switchKnobInset.toPx()
        drawCircle(Colors.knob, knob / 2, Offset(inset + knob / 2 + (size.width - knob - 2 * inset) * at, size.height / 2))
    })
}
