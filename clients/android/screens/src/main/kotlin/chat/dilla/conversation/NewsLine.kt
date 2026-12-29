package chat.dilla.conversation

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.MutableTransitionState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.slideInVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalAccessibilityManager
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.dismiss
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.unit.dp
import chat.dilla.components.Avatar
import chat.dilla.components.BOLD
import chat.dilla.components.Heard
import chat.dilla.components.Touch
import chat.dilla.components.shadowed
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Motion
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.floats
import chat.dilla.design.isolated
import kotlinx.coroutines.delay

/** What [news] says of the place that it came to. */
@Composable
private fun NewsPlace.words(): String = when (this) {
    NewsPlace.Dm -> Words.i3DirectMessage()
    is NewsPlace.Channel -> "#${isolated(name)} · ${isolated(server)}"
}

/** Under the header, over the messages: a tap leads there, and it goes by itself or by a swipe up. */
@Composable
internal fun NewsLine(news: News?, send: (ConversationAction) -> Unit) = Box(Modifier.semantics { isTraversalGroup = true; traversalIndex = -1f }) {
    if (news != null) key(news.id) { Line(news, send) }
    // Beside it, as what comes and goes is not surely heard.
    Heard(news?.id, news?.let { "${it.title} · ${it.where.words()}" })
}

@Composable
private fun Line(news: News, send: (ConversationAction) -> Unit) {
    val now by rememberUpdatedState(send)
    val gone = { now(ConversationAction.NewsGone(news.id)) }
    val stay = Motion.lineForNewsStay.ms.toLong()
    val time = LocalAccessibilityManager.current?.calculateRecommendedTimeoutMillis(stay, containsText = true, containsControls = true) ?: stay
    LaunchedEffect(Unit) { delay(time); gone() }
    val shape = RoundedCornerShape(Sizes.radiusDropdown)
    val there = remember { MutableTransitionState(false) }
    there.targetState = true
    val enter = fadeIn(Dilla.tween(Motion.toast)).let { if (Dilla.look.reducedMotion) it else it + slideInVertically(Dilla.tween(Motion.toast)) { high -> -high } }
    AnimatedVisibility(there, enter = enter) {
        Row(
            Modifier.padding(start = Sizes.marginBanner, top = Sizes.rowPreviewGap, end = Sizes.marginBanner).fillMaxWidth().floats().shadowed(shape, Sizes.shadowFloatingY, Sizes.shadowFloatingBlur, Sizes.shadowFloatingOpacity)
                .background(Colors.surfaceHigh, shape).border(1.dp, Dilla.colors.cardEdge, shape).heightIn(min = Sizes.fileCard)
                .pointerInput(Unit) { var way = 0f; detectVerticalDragGestures(onDragStart = { way = 0f }, onDragEnd = { if (way < 0) gone() }) { change, by -> way += by; change.consume() } }
                .clickable(null, Touch.raised(Sizes.radiusDropdown), role = Role.Button) { now(ConversationAction.OpenNews(news.id)) }.semantics { dismiss { gone(); true } }
                .padding(horizontal = Sizes.toastPaddingHorizontal, vertical = Sizes.rowPreviewGap),
            Arrangement.spacedBy(Sizes.toastGap), Alignment.CenterVertically,
        ) {
            Avatar(news.person, Sizes.chip)
            Column(Modifier.weight(1f), Arrangement.spacedBy(Sizes.textGapSmall)) {
                DillaText(news.title, Type.interfaceLarge.copy(weight = BOLD), color = Colors.text, shorten = Shortening.Name, maxLines = 1)
                DillaText(news.where.words(), Type.`interface`, color = Dilla.colors.textQuiet, shorten = Shortening.Preview, maxLines = 1)
            }
            DillaText(news.time, Type.extraSmall, color = Dilla.colors.textQuiet)
        }
    }
}
