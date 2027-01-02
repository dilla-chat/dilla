package chat.dilla.components

import android.os.SystemClock
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.IndicationNodeFactory
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.FocusInteraction
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.ContentDrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.key.type
import androidx.compose.ui.layout.layout
import androidx.compose.ui.node.DelegatableNode
import androidx.compose.ui.node.DrawModifierNode
import androidx.compose.ui.platform.LocalViewConfiguration
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.hideFromAccessibility
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Motion
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.TypeToken
import chat.dilla.design.Words
import chat.dilla.design.at
import chat.dilla.design.spokenName
import chat.dilla.design.style
import chat.dilla.design.time
import kotlin.math.min
import kotlinx.coroutines.launch

internal const val BOLD = 700
internal const val SEMI_BOLD = 600

/** For a part that its whole already says: TalkBack would otherwise read the name of the whole and then each part of it. */
internal fun Modifier.unspoken(): Modifier = semantics { hideFromAccessibility() }

/**
 * Two quick taps are one press: the second comes before the screen can show that the first was taken. It counts again once [state], what
 * the button shows, has changed, or once it is too late for a double tap; without that, a press that changes nothing would leave a dead button.
 */
@Composable
private fun oncePer(state: Any, onClick: () -> Unit): () -> Unit {
    val once = onceForAll<Unit>(state) { onClick() }
    return { once(Unit) }
}
/** The same for several that belong together: the first of two quick taps counts, on whichever they are. */
@Composable
internal fun <A> onceForAll(state: Any, onAction: (A) -> Unit): (A) -> Unit {
    val within = LocalViewConfiguration.current.doubleTapTimeoutMillis
    var last by remember(state) { mutableStateOf<Long?>(null) }
    return { action ->
        val now = SystemClock.uptimeMillis()
        if (last?.let { now - it >= within } != false) {
            last = now
            onAction(action)
        }
    }
}

/** The kind says what a tap means: Danger cannot be undone, Join goes into a voice channel or a call, and Aside is the way to begin a step whose end is the main one. */
enum class ButtonKind { Main, Secondary, Aside, Danger, Join }

/**
 * The wide button of a form. While it is off it keeps its place, raised and quiet; the reason stands near it. [busy]: it is off
 * because the instance was asked, which a reader is told unless the words themselves say it ([saysBusy]). [arrow]: the "→" of the way
 * on. An arrow is a drawing, also inside of [text]: nobody hears it, and what stands behind it is a part of its own. [light]: a way beside the main one, lower and in regular letters.
 */
@Composable
fun DillaButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, kind: ButtonKind = ButtonKind.Main, enabled: Boolean = true, busy: Boolean = false, saysBusy: Boolean = false, arrow: Boolean = false, light: Boolean = false) {
    val on = enabled && !busy
    val ink = when {
        !on -> Dilla.colors.textQuiet
        kind == ButtonKind.Secondary -> Colors.text
        kind == ButtonKind.Aside -> Dilla.colors.accentSign
        else -> Colors.inkOnAccent
    }
    val ground = when {
        !on -> Colors.surfaceHigh
        kind == ButtonKind.Main -> Colors.accent
        kind == ButtonKind.Danger -> Colors.danger
        kind == ButtonKind.Join -> Colors.live
        else -> Color.Transparent
    }
    val isOutlined = kind == ButtonKind.Secondary || kind == ButtonKind.Aside
    val color = if (kind == ButtonKind.Aside) Colors.accent else Dilla.colors.controlEdge
    val edge = if (!on) offEdge() else if (isOutlined) Modifier.border(1.dp, color, RoundedCornerShape(Sizes.radiusButton)) else Modifier
    val shape = RoundedCornerShape(Sizes.radiusButton)
    val type = if (light) Type.body.copy(weight = if (kind == ButtonKind.Aside) SEMI_BOLD else Type.body.weight) else Type.row.copy(weight = BOLD)
    val waiting = Words.s41CheckingWithTheServer().takeIf { busy && !saysBusy }
    Row(
        modifier.fillMaxWidth().heightIn(min = if (light) Sizes.touchTarget else Sizes.button).clip(shape).background(ground).then(edge)
            .clickable(null, if (isOutlined) Touch.raised(Sizes.radiusButton) else Touch.filled(Sizes.radiusButton), enabled = on, role = Role.Button, onClick = oncePer(Triple(text, enabled, busy), onClick))
            .semantics { if (waiting != null) stateDescription = waiting }
            .padding(horizontal = Sizes.buttonPaddingHorizontal, vertical = Sizes.buttonPaddingVertical),
        Arrangement.spacedBy(Sizes.buttonGap, Alignment.CenterHorizontally), Alignment.CenterVertically,
    ) {
        if (busy) Spinner()
        val said = text.replace(" → ", ", ").removeSuffix(" →")
        DillaText(text, type, Modifier.weight(1f, fill = false).then(if (said == text) Modifier else Modifier.semantics { spokenName = said }), ink, TextAlign.Center)
        if (arrow) DillaText("→", type, Modifier.unspoken(), ink)
    }
}

/** A smaller one, in a banner, in a field or beside others. [filled]: on the ground of a field, without an edge, and drawn smaller than the finger gets. */
@Composable
fun SmallButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true, filled: Boolean = false) {
    val shape = RoundedCornerShape(if (filled) Sizes.radiusSmall else Sizes.radiusButton)
    val drawn = if (filled) Modifier.padding(Sizes.textGapSmall).background(Colors.surfaceHigh, shape) else Modifier.border(1.dp, Dilla.colors.controlEdge, shape)
    Box(
        modifier.heightIn(min = Sizes.buttonSmall).clip(shape).clickable(null, Touch.raised(Sizes.radiusButton), enabled = enabled, role = Role.Button, onClick = oncePer(text to enabled, onClick)).then(drawn)
            .padding(horizontal = Sizes.bannerButtonPadding, vertical = Sizes.buttonPaddingVertical),
        Alignment.Center,
    ) { DillaText(text, Type.interfaceLarge, color = if (enabled) Colors.text else Dilla.colors.textQuiet, align = TextAlign.Center) }
}

/**
 * A way that is not the main one. [quiet]: it leads back, not on. [danger]: it cannot be undone. [align]: how it stands on two lines, at the start where it
 * belongs to a field. [busy]: it was chosen and is on its way. It looks like the wide button then, and stays the same one, so that a reader keeps their place.
 */
@Composable
fun TextButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, quiet: Boolean = false, enabled: Boolean = true, align: TextAlign = TextAlign.Center, danger: Boolean = false, beside: Dp = 0.dp, busy: Boolean = false) {
    val on = enabled && !busy
    val ground = if (busy) Modifier.background(Colors.surfaceHigh).then(offEdge()) else Modifier
    val inside = if (busy) Modifier.padding(horizontal = Sizes.buttonPaddingHorizontal, vertical = Sizes.buttonPaddingVertical) else Modifier.padding(horizontal = beside)
    Row(
        modifier.heightIn(min = if (busy) Sizes.button else Sizes.touchTarget).clip(RoundedCornerShape(Sizes.radiusButton)).then(ground)
            .clickable(null, Touch.raised(Sizes.radiusButton), enabled = on, role = Role.Button, onClick = oncePer(text to on, onClick)).then(inside),
        Arrangement.spacedBy(Sizes.buttonGap, Alignment.CenterHorizontally), Alignment.CenterVertically,
    ) {
        if (busy) Spinner()
        val ink = if (!on) Dilla.colors.textQuiet else if (danger) Colors.danger else if (quiet) Colors.textStrong else Dilla.colors.accentSign
        DillaText(text, if (busy) Type.row.copy(weight = BOLD) else Type.body, Modifier.weight(1f, fill = false), ink, align)
    }
}

/** Off, a button has a border only with more contrast, and that in dashes: it is no button to press. */
@Composable
private fun offEdge(): Modifier = Dilla.lengths.offBorder?.let { Modifier.dashed(it, Dilla.colors.controlEdge, Sizes.radiusButton) } ?: Modifier

/** One word that is a button, inside of a card or a line. [name]: what a reader and a voice call it, where the word alone does not say what it does. */
@Composable
internal fun WordButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, type: TypeToken = Type.interfaceLarge, color: Color = Dilla.colors.accentSign, name: String? = null) = Box(
    modifier.sizeIn(minWidth = Sizes.touchTarget, minHeight = Sizes.touchTarget).clip(RoundedCornerShape(Sizes.radiusButton)).clickable(null, Touch.raised(Sizes.radiusButton), role = Role.Button, onClick = oncePer(text, onClick)).semantics { if (name != null) spokenName = name }.padding(horizontal = Sizes.toastButtonPadding),
    Alignment.Center,
) { DillaText(text, type.copy(weight = SEMI_BOLD), if (name == null) Modifier else Modifier.unspoken(), color) }

/** A button with an edge that is only as wide as its word: the one thing to do on a page that has nothing else. */
@Composable
internal fun EdgeButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier) = Box(
    modifier.heightIn(min = Sizes.touchTarget).clip(RoundedCornerShape(Sizes.radiusButton)).border(1.dp, Dilla.colors.controlEdge, RoundedCornerShape(Sizes.radiusButton))
        .clickable(null, Touch.raised(Sizes.radiusButton), role = Role.Button, onClick = oncePer(text, onClick)).padding(horizontal = Sizes.emptyMarkBelow),
    Alignment.Center,
) { DillaText(text, Type.body.copy(weight = BOLD), color = Colors.text) }

/** It is higher than the line it stands in: [by] of it lies over what is above, and as much over what is below. */
internal fun Modifier.overlapping(by: Dp): Modifier = layout { measurable, constraints ->
    val inside = measurable.measure(constraints)
    layout(inside.width, (inside.height - 2 * by.roundToPx()).coerceAtLeast(0)) { inside.place(0, -by.roundToPx()) }
}

/** A drawn sign that is a button: [name] is what it is called. The finger gets 48, whatever [content] draws. */
@Composable
internal fun SignButton(name: String, onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true, content: @Composable () -> Unit) = Box(
    modifier.size(Sizes.touchTarget).clickable(null, Touch.raised(Sizes.radiusButton), enabled = enabled, role = Role.Button, onClick = onClick).semantics { spokenName = name },
    Alignment.Center,
) { content() }

/** Something is on its way. With reduced motion it stands still; a word beside it always says what it is. */
@Composable
internal fun Spinner(modifier: Modifier = Modifier, color: Color = Colors.accent2) {
    val round = Dilla.time(Motion.loadingSweep)
    // Read while drawing, so that a turn draws again and composes nothing.
    val turn = if (round == 0) STILL else rememberInfiniteTransition(label = "spinner").animateFloat(0f, FULL_TURN, infiniteRepeatable(tween(round, easing = LinearEasing)), label = "turn")
    val ring = Dilla.colors.faintSign
    Box(modifier.size(Sizes.spinner).drawBehind {
        val width = Sizes.spinnerEdge.toPx()
        val (at, inside) = Offset(width / 2, width / 2) to Size(size.width - width, size.height - width)
        drawArc(ring, 0f, FULL_TURN, useCenter = false, at, inside, style = Stroke(width))
        drawArc(color, turn.value - FULL_TURN * 3 / 8, FULL_TURN / 4, useCenter = false, at, inside, style = Stroke(width))
    })
}
private const val FULL_TURN = 360f
private val STILL = mutableStateOf(0f)

/** What a control shows while a finger is on it, and around it while a keyboard is there: the ring of the desktop. */
internal data class Touch(private val pressed: Color, private val radius: Dp) : IndicationNodeFactory {
    override fun create(interactionSource: InteractionSource): DelegatableNode = Node(interactionSource, pressed, radius)

    private class Node(private val source: InteractionSource, private val pressed: Color, private val radius: Dp) : Modifier.Node(), DrawModifierNode {
        private var isPressed by mutableStateOf(false)
        private var isFocused by mutableStateOf(false)

        override fun onAttach() {
            coroutineScope.launch {
                source.interactions.collect {
                    when (it) {
                        is PressInteraction.Press -> isPressed = true
                        is PressInteraction.Release, is PressInteraction.Cancel -> isPressed = false
                        is FocusInteraction.Focus -> isFocused = true
                        is FocusInteraction.Unfocus -> isFocused = false
                    }
                }
            }
        }

        override fun ContentDrawScope.draw() {
            val corner = CornerRadius(radius.toPx())
            if (isPressed) drawRoundRect(pressed, cornerRadius = corner)
            drawContent()
            if (isFocused) {
                val width = Sizes.focusRing.toPx()
                drawRoundRect(Colors.accent2, Offset(width / 2, width / 2), Size(size.width - width, size.height - width), corner, Stroke(width))
            }
        }
    }

    companion object {
        /** For what stands on a ground of the page. */
        fun raised(radius: Dp) = Touch(Colors.surfaceHigh, radius)
        /** For what is filled with a colour of its own: a shade over it. */
        fun filled(radius: Dp) = Touch(Colors.ground.copy(alpha = 0.2f), radius)
    }
}
