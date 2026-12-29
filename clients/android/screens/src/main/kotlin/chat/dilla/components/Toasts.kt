package chat.dilla.components

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.MutableTransitionState
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalAccessibilityManager
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.dismiss
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Motion
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.time
import kotlin.math.abs
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

/** A short message that goes by itself. One with the same [id] is the same one, however often it is given while it shows. */
class Toast(val id: String, val text: String, val isWarning: Boolean = false, val button: ToastButton? = null)
class ToastButton(val text: String, val onClick: () -> Unit)

/**
 * The place for a [toast], above the tabs or the message field. It is spoken as it comes. [onGone] is called once: after its time, which is
 * longer for a person who asked the phone for that, or when it was swiped away.
 */
@Composable
fun ToastHost(toast: Toast?, onGone: () -> Unit, modifier: Modifier = Modifier) {
    // The one that goes is drawn as it was.
    var last by remember { mutableStateOf<Toast?>(null) }
    if (toast != null && toast.id != last?.id) last = toast
    val showing = remember { Showing() }
    showing.given(toast)
    val shown = toast ?: last ?: return
    Box(modifier.fillMaxWidth()) {
        key(shown.id, showing.number) {
            val there = remember { MutableTransitionState(false) }
            there.targetState = toast != null
            if (there.isIdle && !there.currentState && toast == null) LaunchedEffect(Unit) { last = null }
            val moves = !Dilla.look.reducedMotion
            AnimatedVisibility(
                there,
                enter = fadeIn(Dilla.tween(Motion.toast), FAINT).let { if (moves) it + slideInVertically(Dilla.tween(Motion.toast)) { high -> high } else it },
                exit = fadeOut(Dilla.tween(Motion.toast)).let { if (moves) it + slideOutVertically(Dilla.tween(Motion.toast)) { high -> high } else it },
            ) { ToastView(shown, if (toast == null) null else ({ showing.over = toast; onGone() })) }
        }
    }
}

/**
 * Each showing has a life of its own: a toast that comes again while it leaves begins anew, with all of its time. It may even come again
 * before anybody has seen that it was gone: then only another object tells it from the one whose time is [over].
 */
private class Showing {
    var number = 0
        private set
    var over: Toast? = null
    private var isThere = false

    fun given(toast: Toast?) {
        if (toast != null && (!isThere || over != null && over !== toast)) {
            number++
            over = null
        }
        isThere = toast != null
    }
}

/** [onGone] is null once it is on its way out. */
@Composable
private fun ToastView(toast: Toast, onGone: (() -> Unit)?) {
    val gone by rememberUpdatedState(onGone)
    var isOver by remember { mutableStateOf(false) }
    val leave = {
        if (!isOver) {
            isOver = true
            gone?.invoke()
        }
    }
    val stay = Motion.toastStay.ms.toLong()
    val time = LocalAccessibilityManager.current?.calculateRecommendedTimeoutMillis(stay, containsText = true, containsControls = toast.button != null) ?: stay
    LaunchedEffect(Unit) {
        delay(time)
        leave()
    }
    var moved by remember { mutableFloatStateOf(0f) }
    var width by remember { mutableIntStateOf(0) }
    val back = Dilla.tween<Float>(Motion.swipeToReplyBack)
    ToastLine(
        toast, Modifier.padding(start = Sizes.marginBanner, end = Sizes.marginBanner, bottom = Sizes.marginBanner).fillMaxWidth().onSizeChanged { width = it.width }
            .draggable(rememberDraggableState { moved += it }, Orientation.Horizontal, onDragStopped = { if (abs(moved) > width * Sizes.toastSwipeAway / WHOLE) leave() else animate(moved, 0f, animationSpec = back) { now, _ -> moved = now } })
            .offset { IntOffset(moved.roundToInt(), 0) },
        Modifier.semantics { dismiss { leave(); true } },
    )
}

/** How a [toast] looks. By itself it stays, until what it says is over. */
@Composable
internal fun ToastLine(toast: Toast, modifier: Modifier = Modifier, ofText: Modifier = Modifier) {
    val shape = RoundedCornerShape(Sizes.radiusButton)
    val edge = if (toast.isWarning) Colors.warn else Dilla.colors.controlEdge
    Row(
        modifier.shadowed(shape, Sizes.shadowLowY, Sizes.shadowLowBlur, Sizes.shadowLowOpacity).clip(shape).background(Colors.toast).border(1.dp, Dilla.colors.cardEdge, shape)
            .drawWithContent { drawContent(); drawRect(edge, size = Size(Sizes.bannerEdge.toPx(), size.height)) }
            .padding(start = Sizes.bannerEdge + Sizes.toastPaddingHorizontal, end = if (toast.button == null) Sizes.toastPaddingHorizontal else Sizes.toastPaddingHorizontal - Sizes.toastButtonPadding),
        Arrangement.spacedBy(Sizes.rowGap), Alignment.CenterVertically,
    ) {
        val large = Dilla.look.stacks
        Column(Modifier.weight(1f)) {
            DillaText(
                toast.text, Type.interfaceLarge, Modifier.padding(top = Sizes.toastPaddingVertical, bottom = if (large && toast.button != null) 0.dp else Sizes.toastPaddingVertical)
                    .semantics { liveRegion = LiveRegionMode.Polite }.then(ofText),
                Colors.text,
            )
            if (large) toast.button?.let { WordButton(it.text, it.onClick, Modifier.offset(x = -Sizes.toastButtonPadding)) }
        }
        if (!large) toast.button?.let { WordButton(it.text, it.onClick) }
    }
}
