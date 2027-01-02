package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.design.spokenName
import chat.dilla.design.time
import chat.dilla.model.CallBar
import chat.dilla.model.CallBarAction
import chat.dilla.model.CallBarState
import chat.dilla.model.CallPlace
import kotlin.math.min

/** The same in the least room there is: only what it is, and whether one is heard. It is too low for a finger, so it does nothing. */
@Composable
internal fun CallLine(bar: CallBar, modifier: Modifier = Modifier) {
    val where = when (val place = bar.place) { is CallPlace.Room -> place.name; is CallPlace.Dm -> place.title }
    val rejoining = bar.state == CallBarState.Rejoining
    Row(
        modifier.fillMaxWidth().heightIn(min = Sizes.callBarOneLineHeight).background(Colors.ground2).lineBelow(Dilla.colors.hairline).semantics(mergeDescendants = true) {}.padding(horizontal = Sizes.marginRow),
        Arrangement.spacedBy(Sizes.connectionGap), Alignment.CenterVertically,
    ) {
        Dot(if (rejoining) Colors.warn else Colors.live, Sizes.connectionDot)
        DillaText(if (rejoining) Words.j3RejoiningRoom(isolated(where)) else "${Words.voiceDockConnected()} · ${isolated(where)}", Type.extraSmall, Modifier.weight(1f), if (rejoining) Colors.warn else Colors.liveText, shorten = Shortening.Header)
        if (rejoining) return@Row
        val muted = bar.state == CallBarState.Muted
        Sign(if (muted) Icons.microphoneOff else Icons.microphone, Sizes.spinner, Colors.textStrong)
        // Whether one is heard is never cut: the name beside it is.
        DillaText(if (muted) Words.voiceRoomMuted() else Words.s48CallMicrophoneOn(), Type.extraSmall, color = Colors.textStrong, maxLines = 1)
    }
}

/** The call that goes on behind another page, above the tabs or the field. Its left part leads back to it. */
@Composable
fun CallBarView(bar: CallBar, onAction: (CallBarAction) -> Unit, modifier: Modifier = Modifier) {
    val place = bar.place
    val where = when (place) { is CallPlace.Room -> place.name; is CallPlace.Dm -> place.title }
    val rejoining = bar.state == CallBarState.Rejoining
    val name = when {
        rejoining -> null
        place is CallPlace.Room -> Words.j3HomeDuringVoiceConnectedInRoomReturn(isolated(where))
        else -> Words.k3DmDuringVoiceConnectedCallWithName(isolated(where))
    }
    val time = bar.time
    val second = when {
        place is CallPlace.Room -> "${isolated(where)} · ${isolated(place.server)}"
        time != null -> Words.k3DmDuringCallWithNameTime(isolated(where), time)
        else -> null
    }
    val line = Dilla.colors.cardEdge
    val isLow = isLowWindow() && !Dilla.look.stacks
    val high = if (isLow) Sizes.touchTarget else Sizes.callBar
    Row(
        modifier.fillMaxWidth().heightIn(min = high).background(Colors.surface).drawBehind { drawRect(line, size = Size(size.width, 1.dp.toPx())) }.semantics { isTraversalGroup = true }
            .padding(end = Sizes.callBarPaddingEnd - (Sizes.touchTarget - Sizes.callBarDisc) / 2),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier.weight(1f).heightIn(min = high).clickable(null, Touch.raised(Sizes.radiusButton), role = Role.Button) { onAction(CallBarAction.Open) }.semantics { if (name != null) spokenName = name }
                .padding(start = Sizes.callBarPaddingStart, top = if (isLow) 0.dp else Sizes.rowPreviewGap, end = Sizes.callBarGap, bottom = if (isLow) 0.dp else Sizes.rowPreviewGap),
            Arrangement.spacedBy(Sizes.callBarGap), Alignment.CenterVertically,
        ) {
            if (rejoining) Spinner(Modifier.size(Sizes.serverSwitchIcon), Colors.warn) else Sign(Icons.signalBars, Sizes.serverSwitchIcon, Colors.live)
            val first = if (rejoining) Words.j3RejoiningRoom(isolated(where)) else Words.voiceDockConnected()
            // What is said of the way back in has no room in one line.
            if (isLow) DillaText(if (rejoining || second == null) first else "$first · $second", Type.`interface`.copy(weight = BOLD), if (name == null) Modifier.weight(1f) else Modifier.weight(1f).unspoken(), if (rejoining) Colors.warn else Colors.liveText, shorten = Shortening.Preview, maxLines = 1)
            else Column(Modifier.weight(1f), Arrangement.spacedBy(Sizes.textGapSmall)) {
                val silent = if (name == null) Modifier else Modifier.unspoken()
                DillaText(first, Type.interfaceLarge.copy(weight = BOLD), silent, if (rejoining) Colors.warn else Colors.liveText)
                // A name may end in "…". What we say ourselves is there whole.
                if (rejoining) DillaText(Words.j3ThisCanTakeUpTo(), Type.extraSmall, silent, Dilla.colors.textQuiet)
                else if (second != null) DillaText(second, Type.extraSmall, silent, Dilla.colors.textQuiet, shorten = Shortening.Preview, maxLines = 1)
            }
        }
        val muted = bar.state == CallBarState.Muted
        SignButton(if (muted) Words.voiceRoomUnmute() else Words.androidMute(), { onAction(if (muted) CallBarAction.Unmute else CallBarAction.Mute) }, enabled = !bar.micLocked) {
            Disc(if (muted) Icons.microphoneOff else Icons.microphone, if (muted) DiscLook.Off else DiscLook.Rest, Sizes.callBarDisc, Sizes.callBarIcon)
        }
        Spacer(Modifier.width(Sizes.rowPreviewGap))
        SignButton(if (place is CallPlace.Room) Words.j3HomeDuringLeaveVoice() else Words.callsystemEndTheCall(), { onAction(CallBarAction.Leave) }) {
            Disc(Icons.callEnd, DiscLook.LeaveSoft, Sizes.callBarDisc, Sizes.callBarIcon)
        }
    }
}

/**
 * The bar while the person writes: in the header, where the call is and the microphone. A tap on where leads back to it; the way out waits for the keyboard to go.
 */
@Composable
fun HeaderCall(bar: CallBar, onAction: (CallBarAction) -> Unit) = Row(verticalAlignment = Alignment.CenterVertically) {
    val place = bar.place
    val where = when (place) { is CallPlace.Room -> place.name; is CallPlace.Dm -> place.title }
    val rejoining = bar.state == CallBarState.Rejoining
    val name = when {
        rejoining -> Words.j3RejoiningRoom(isolated(where))
        // Leave is not beside it while writing: the name says where it is.
        else -> Words.callHeaderPill(isolated(where))
    }
    val shape = RoundedCornerShape(Sizes.radiusHeaderCall)
    Row(
        Modifier.heightIn(min = Sizes.touchTarget).clickable(null, Touch.raised(Sizes.radiusHeaderCall), role = Role.Button) { onAction(CallBarAction.Open) }.semantics { spokenName = name },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(Modifier.heightIn(min = Sizes.chip).background(if (rejoining) Colors.tintWarn else Colors.tintLive, shape).padding(horizontal = Sizes.headerCallPadding), Arrangement.spacedBy(Sizes.headerCallGap), Alignment.CenterVertically) {
            if (rejoining) Spinner(Modifier.size(Sizes.categoryIcon), Colors.warn) else Sign(Icons.signalBars, Sizes.categoryIcon, Colors.live)
            DillaText(where, Type.`interface`.copy(weight = BOLD), Modifier.widthIn(max = Sizes.headerCallName).unspoken(), if (rejoining) Colors.warn else Colors.liveText, shorten = Shortening.Name, maxLines = 1)
        }
    }
    if (rejoining) return@Row
    val muted = bar.state == CallBarState.Muted
    SignButton(if (muted) Words.voiceRoomUnmute() else Words.androidMute(), { onAction(if (muted) CallBarAction.Unmute else CallBarAction.Mute) }, enabled = !bar.micLocked) {
        Box(Modifier.fillMaxSize(), Alignment.Center) { Sign(if (muted) Icons.microphoneOff else Icons.microphone, Sizes.headerIcon, if (muted) Colors.danger else Colors.textStrong) }
    }
}

