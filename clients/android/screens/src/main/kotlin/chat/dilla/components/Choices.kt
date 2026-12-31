package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitHorizontalTouchSlopOrCancellation
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.changedToUp
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.text
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.TypeToken
import chat.dilla.design.Words
import chat.dilla.design.at
import chat.dilla.design.spokenName
import kotlin.math.min
import kotlin.math.roundToInt

/** One of several. The one that is chosen has a full ring and a bolder name. [inSheet]: the lines are above the rows, and the sheet has the margin. */
@Composable
fun PickRow(text: String, chosen: Boolean, onPick: () -> Unit, modifier: Modifier = Modifier, second: String? = null, inSheet: Boolean = false) {
    val press = Modifier.selectable(chosen, null, Touch.raised(Sizes.radiusRow), role = Role.RadioButton, onClick = onPick)
    if (inSheet) SheetLine(Sizes.settingsRow, Sizes.pickRowGap, press) { Pick(text, chosen, second) }
    else Row(
        modifier.fillMaxWidth().heightIn(min = Sizes.settingsRow).lineBelow(Dilla.colors.hairline).then(press)
            .padding(horizontal = Sizes.marginRow, vertical = if (Dilla.look.stacks) Sizes.largestRowPadding else Sizes.settingsRowPadding),
        Arrangement.spacedBy(Sizes.pickRowGap), Alignment.CenterVertically,
    ) { Pick(text, chosen, second) }
}

@Composable
private fun RowScope.Pick(text: String, chosen: Boolean, second: String?) {
    Box(Modifier.size(Sizes.radio).border(if (chosen) Sizes.radioRing else 1.dp, if (chosen) Colors.accent else Dilla.colors.controlEdge, CircleShape))
    Column(Modifier.weight(1f), Arrangement.spacedBy(Sizes.textGapSmall)) {
        DillaText(text, if (chosen) Type.row.copy(weight = BOLD) else Type.row, color = Colors.text)
        if (second != null) DillaText(second, Type.`interface`, color = Dilla.colors.textQuiet)
    }
}

/** Something that a person confirms. [inForm]: it stands at the margin of a page that has one, and is a little smaller. */
@Composable
fun CheckRow(text: String, checked: Boolean, onChange: (Boolean) -> Unit, modifier: Modifier = Modifier, inForm: Boolean = false, enabled: Boolean = true) = Row(
    modifier.fillMaxWidth().heightIn(min = Sizes.checkboxRow).toggleable(checked, null, Touch.raised(Sizes.radiusRow), enabled, role = Role.Checkbox, onValueChange = onChange).padding(horizontal = if (inForm) 0.dp else Sizes.marginRow, vertical = Sizes.rowPreviewGap),
    Arrangement.spacedBy(Sizes.pickRowGap), Alignment.CenterVertically,
) {
    CheckBox(checked)
    DillaText(text, if (inForm) Type.interfaceLarge else Type.body, Modifier.weight(1f), if (enabled) Colors.text else Dilla.colors.textQuiet)
}

/** Only drawn: its row takes the press. */
@Composable
internal fun CheckBox(checked: Boolean) {
    val shape = RoundedCornerShape(Sizes.radiusSmall)
    Box(Modifier.size(Sizes.checkbox).background(if (checked) Colors.accent else Color.Transparent, shape).border(1.dp, if (checked) Colors.accent else Dilla.colors.controlEdge, shape), Alignment.Center) {
        if (checked) Sign(Icons.check, Sizes.spinner, Colors.inkOnAccent)
    }
}

/** How loud somebody or something is, in % of [range]. */
@Composable
fun SliderRow(label: String, percent: Int, onChange: (Int) -> Unit, modifier: Modifier = Modifier, range: IntRange = 0..200) =
    Slider(label, percent, onChange, modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.fieldPadding), range, Type.row, Colors.text, Sizes.sliderLabelGap)

/** A name, its value and the track. The whole line of the track takes the finger; a reader and a keyboard move it in steps. */
@Composable
internal fun Slider(label: String, percent: Int, onChange: (Int) -> Unit, modifier: Modifier, range: IntRange, type: TypeToken, color: Color, gap: Dp) {
    val value = Words.voiceVolumeValue(percent)
    val change by rememberUpdatedState(onChange)
    val now by rememberUpdatedState(percent)
    val touches = remember { MutableInteractionSource() }
    fun set(to: Float) = to.roundToInt().coerceIn(range).let { if (it != now) change(it) }
    Column(
        modifier.fillMaxWidth().semantics(mergeDescendants = true) {
            spokenName = label
            stateDescription = value
            progressBarRangeInfo = ProgressBarRangeInfo(percent.toFloat(), range.first.toFloat()..range.last.toFloat())
            setProgress { set(it); true }
        }.onKeyEvent { event ->
            val step = when (event.key) { Key.DirectionRight, Key.DirectionUp -> STEP; Key.DirectionLeft, Key.DirectionDown -> -STEP; else -> 0 }
            if (step != 0 && event.type == KeyEventType.KeyDown) set((now + step).toFloat())
            step != 0
        }.focusable(interactionSource = touches).indication(touches, Touch.raised(Sizes.radiusRow)),
    ) {
        FlowRow(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
            DillaText(label, type, Modifier.unspoken(), color)
            DillaText(value, type, Modifier.unspoken(), color)
        }
        val rest = Dilla.colors.cardEdge
        // no role: it is a part of the slider around it, which has the range and the steps.
        Box(Modifier.fillMaxWidth().below(gap - (Sizes.touchTarget - Sizes.sliderTrack) / 2).height(Sizes.touchTarget).pointerInput(range) {
            fun at(x: Float) = range.first + (range.last - range.first) * ((x - Sizes.sliderKnob.toPx() / 2) / (size.width - Sizes.sliderKnob.toPx())).coerceIn(0f, 1f)
            awaitEachGesture {
                val down = awaitFirstDown()
                val start = awaitHorizontalTouchSlopOrCancellation(down.id) { move, _ -> move.consume() }
                if (start == null) {
                    // Let go without having moved: a tap on the track.
                    if (currentEvent.changes.all { it.changedToUp() }) set(at(down.position.x))
                    return@awaitEachGesture
                }
                set(at(start.position.x))
                horizontalDrag(start.id) { set(at(it.position.x)); it.consume() }
            }
        }.drawBehind {
            val knob = Sizes.sliderKnob.toPx()
            val high = Sizes.sliderTrack.toPx()
            val part = (percent - range.first).toFloat() / (range.last - range.first)
            val at = knob / 2 + (size.width - knob) * part
            drawRoundRect(rest, Offset(0f, (size.height - high) / 2), Size(size.width, high), CornerRadius(high / 2))
            drawRoundRect(Colors.accent, Offset(0f, (size.height - high) / 2), Size(at, high), CornerRadius(high / 2))
            drawCircle(Colors.knob, knob / 2, Offset(at, size.height / 2))
        })
    }
}
private const val STEP = 5
/** So far below what is above it, or with less than 0 over it: the finger's room begins above the track. */
private fun Modifier.below(by: Dp): Modifier = layout { measurable, constraints ->
    val inside = measurable.measure(constraints)
    layout(inside.width, inside.height + by.roundToPx()) { inside.place(0, by.roundToPx()) }
}
