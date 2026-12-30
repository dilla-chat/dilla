package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalAccessibilityManager
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import chat.dilla.design.Colors
import chat.dilla.design.DillaText
import chat.dilla.design.Motion
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.model.Notice
import kotlin.math.abs
import kotlinx.coroutines.delay

/**
 * What went wrong just now, as one small line: above the tabs or above the field, never over it. A reader is told it once. It goes with a swipe, by a
 * reader's action, or after the time the system recommends for something to read with a control on it.
 */
@Composable
fun NoticeLine(notice: Notice, onDismiss: () -> Unit, modifier: Modifier = Modifier) {
    val dismiss = Words.shellBannerDismiss()
    val manager = LocalAccessibilityManager.current
    val stay = Motion.toastStay.ms.toLong()
    // The timer keeps running when the page gives a new way to dismiss: it calls the newest.
    val dismissNow by rememberUpdatedState(onDismiss)
    LaunchedEffect(notice) {
        delay(manager?.calculateRecommendedTimeoutMillis(stay, containsText = true, containsControls = true) ?: stay)
        dismissNow()
    }
    val far = with(LocalDensity.current) { Sizes.touchTarget.toPx() }
    DillaText(
        when (notice) {
            is Notice.ActionFailed -> Words.factorErrorOther(notice.code)
            Notice.Unreachable -> Words.shellBannerUnreachable()
            Notice.CouldNotSave -> Words.s47DillaCouldNotSaveThis()
        },
        Type.`interface`,
        modifier.fillMaxWidth().background(Colors.surface)
            .pointerInput(notice) {
                var moved = 0f
                detectHorizontalDragGestures(onDragStart = { moved = 0f }, onDragEnd = { if (abs(moved) >= far) onDismiss() }) { _, by -> moved += by }
            }
            .semantics {
                liveRegion = LiveRegionMode.Polite
                customActions = listOf(CustomAccessibilityAction(dismiss) { onDismiss(); true })
            }
            .padding(horizontal = Sizes.marginRow, vertical = Sizes.rowGap),
        Colors.text,
    )
}
