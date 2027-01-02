package chat.dilla.call

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.dilla.components.Avatar
import chat.dilla.components.BOLD
import chat.dilla.components.BannerBlock
import chat.dilla.components.ButtonKind
import chat.dilla.components.DillaButton
import chat.dilla.components.DiscLook
import chat.dilla.components.DockButton
import chat.dilla.components.MicButton
import chat.dilla.components.OutputButton
import chat.dilla.components.OutputSheet
import chat.dilla.components.SheetOver
import chat.dilla.components.Sign
import chat.dilla.components.Touch
import chat.dilla.components.roomAvatar
import chat.dilla.components.stacks
import chat.dilla.components.unspoken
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
import chat.dilla.model.BannerKind
import chat.dilla.model.DockAction
import chat.dilla.model.DockState
import chat.dilla.model.Mic
import chat.dilla.model.OutputKind
import chat.dilla.model.Person

/**
 * Our own screen of a DM call, as one held to the ear: who, how it goes, and at the bottom Mute at the left and End at the right, to be found without looking.
 * The way to the conversation leaves the call going. When it is over the screen says what happened and offers the way back, and Call again where that makes sense.
 */
@Composable
fun CallScreen(state: CallState, send: (CallAction) -> Unit) = SheetOver(state.sheet?.takeIf { !state.phase.isOver }?.let { sheet -> { CallSheetView(sheet, send) } }) {
    val phase = state.phase
    val name = isolated(state.title)
    // End is pressed once: it waits for the call to change.
    var ending by remember(phase::class) { mutableStateOf(false) }
    // Taken at once, not at the next drawing: a second tap before it is drawn again does nothing either.
    val endedOnce = remember(phase::class) { booleanArrayOf(false) }
    Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))) {
        Row(Modifier.fillMaxWidth().heightIn(min = Sizes.headerCall).padding(horizontal = Sizes.headerPadding), verticalAlignment = Alignment.CenterVertically) {
            if (!phase.isOver) ToConversation(Words.dmCallToTheConversationWithName(name)) { send(CallAction.Message) }
        }
        val listening = phase is CallPhase.Live && state.dock.mic == Mic.Off
        // All but the dock scrolls: with the largest letters on a small phone the buttons stay where they are.
        BoxWithConstraints(Modifier.weight(1f)) {
        Column(Modifier.verticalScroll(rememberScrollState()).heightIn(min = maxHeight), Arrangement.SpaceBetween, Alignment.CenterHorizontally) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
        // A microphone the phone does not have is said with the voice room's words, without the settings, which do not help there.
        if (listening && state.micMissing) BannerBlock(BannerKind.News, Words.voiceMicMissing(), Modifier.padding(horizontal = Sizes.marginBanner))
        else if (listening) BannerBlock(
            BannerKind.Warning, Words.voiceMicDenied(), Modifier.padding(horizontal = Sizes.marginBanner), button = Words.settingsTitle(), onButton = { send(CallAction.OpenSettings) },
        )
        Column(Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.callNameGap), horizontalAlignment = Alignment.CenterHorizontally) {
            Faces(state.people, speaking = phase is CallPhase.Live && phase.speaking)
            // The name and how it goes are one stop: what is said of the call belongs to whom it is with.
            Column(Modifier.padding(top = Sizes.callNameGap).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(Sizes.callLineGap), Alignment.CenterHorizontally) {
                DillaText(state.title, Type.callName, color = Colors.text, align = TextAlign.Center, shorten = Shortening.Name)
                val (how, color) = when (phase) {
                    CallPhase.Ringing -> Words.callOutgoingRinging(name) to Dilla.colors.textQuiet
                    is CallPhase.Live -> when {
                        listening -> Words.k1HearsNothingFromYou() to Colors.warn
                        phase.speaking -> Words.voiceRoomSpeaking() to Colors.liveText
                        else -> null to Colors.text
                    }
                    is CallPhase.Ended -> Words.dmCallCallEndedTime(phase.time) to Colors.textStrong
                    CallPhase.NoAnswer -> Words.callOutgoingNoAnswer() to Colors.textStrong
                    CallPhase.Declined -> Words.callOutgoingDeclined(name) to Colors.textStrong
                    CallPhase.NotRung -> Words.callOutgoingNotRung(name) to Colors.textStrong
                    CallPhase.Offline -> Words.kNameSDevicesAreOffline(name) to Colors.textStrong
                }
                if (how != null) DillaText(how, Type.`interface`, color = color, align = TextAlign.Center)
            }
            // The time is there when a reader comes to it; it is not told each second.
            when (phase) {
                is CallPhase.Live -> Pill(Modifier.padding(top = Sizes.callNameGap)) {
                    Sign(Icons.signalBars, Sizes.serverSwitchIcon, if (listening) Dilla.colors.faintSign else Colors.live, Modifier.unspoken())
                    DillaText("${Words.voiceDockConnected()} · ${phase.time}", Type.extraSmall, color = if (listening) Dilla.colors.textQuiet else Colors.liveText)
                }
                CallPhase.Ringing -> Pill(Modifier.padding(top = Sizes.callNameGap)) { DillaText(Words.kRingsForUpTo30(), Type.extraSmall, color = Colors.textStrong) }
                else -> Unit
            }
        }
        }
        if (!phase.isOver) {
            val hint = if (phase == CallPhase.Ringing) Words.dmCallYouHearNoRingingTone(name) else Words.dmCallTheCallGoesOnWhile()
            DillaText(hint, Type.extraSmall, Modifier.fillMaxWidth().padding(horizontal = Sizes.marginRow, vertical = Sizes.marginBanner), Dilla.colors.textQuiet, TextAlign.Center)
        }
        }
        }
        if (phase.isOver) Column(Modifier.navigationBarsPadding().padding(horizontal = Sizes.marginRow).padding(bottom = Sizes.marginRow), Arrangement.spacedBy(Sizes.chipGap)) {
            if (phase == CallPhase.NoAnswer || phase == CallPhase.Declined || phase == CallPhase.Offline) DillaButton(Words.kCallAgain(), { send(CallAction.CallAgain) }, kind = ButtonKind.Secondary)
            DillaButton(Words.dmCallBackToTheConversation(), { send(CallAction.BackToConversation) })
        } else {
            CallDock(state.dock, ending, state.micMissing, send) { if (!endedOnce[0]) { endedOnce[0] = true; ending = true; send(CallAction.End) } }
        }
    }
}

/** At the top, the way to the conversation: the call goes on. */
@Composable
private fun ToConversation(name: String, onClick: () -> Unit) = Row(
    Modifier.heightIn(min = Sizes.touchTarget).clickable(null, Touch.raised(Sizes.radiusButton), role = Role.Button, onClick = onClick).semantics { spokenName = name }.padding(end = Sizes.chipGap),
    Arrangement.spacedBy(Sizes.chipGap), Alignment.CenterVertically,
) {
    DillaText("‹", Type.heading.copy(weight = Type.body.weight), Modifier.unspoken(), Dilla.colors.accentSign)
    DillaText(Words.dmCallConversation(), Type.row, Modifier.unspoken(), Dilla.colors.accentSign)
}

/** One face, large; a group side by side, smaller. */
@Composable
private fun Faces(people: List<Person>, speaking: Boolean) = Row(horizontalArrangement = Arrangement.spacedBy(Sizes.chipGap), verticalAlignment = Alignment.CenterVertically) {
    val across = if (people.size <= 1) Sizes.roomAvatar1 else roomAvatar(people.size)
    for (person in people) Avatar(person, across, Modifier.unspoken(), speaking = speaking && people.size == 1)
}

@Composable
private fun Pill(modifier: Modifier, content: @Composable RowScope.() -> Unit) = Row(
    modifier.heightIn(min = Sizes.callPill).border(1.dp, Dilla.colors.controlEdge, RoundedCornerShape(Sizes.callPill)).padding(horizontal = Sizes.callPillPadding),
    Arrangement.spacedBy(Sizes.callLineGap), Alignment.CenterVertically, content,
)

/**
 * Mute, where the sound goes, Message and End, in this order: Mute bottom left and End bottom right, as in a voice channel. With the largest letters they are two
 * rows of two, each with its word beside its sign.
 */
@Composable
private fun CallDock(dock: DockState, ending: Boolean, micMissing: Boolean, send: (CallAction) -> Unit, onEnd: () -> Unit) {
    val line = Dilla.colors.hairline
    val onDock: (DockAction) -> Unit = {
        when (it) {
            DockAction.Mute -> send(CallAction.Mute)
            DockAction.Unmute -> send(CallAction.Unmute)
            DockAction.WhyMicOff -> if (!micMissing) send(CallAction.OpenSettings)
            DockAction.ChooseOutput -> send(CallAction.ChooseOutput)
            else -> Unit
        }
    }
    val box = Modifier.fillMaxWidth().background(Colors.ground2).drawBehind { drawRect(line, size = Size(size.width, 1.dp.toPx())) }.navigationBarsPadding()
        .padding(horizontal = Sizes.headerPadding, vertical = Sizes.marginBanner).semantics { isTraversalGroup = true }
    if (Dilla.look.stacks) Column(box, Arrangement.spacedBy(Sizes.chipGap)) {
        Row(Modifier.height(IntrinsicSize.Min), Arrangement.spacedBy(Sizes.chipGap)) {
            val (micWord, micName, micLook) = when (dock.mic) {
                Mic.On -> Triple(Words.androidMute(), Words.androidMute(), DiscLook.Rest)
                Mic.Muted -> Triple(Words.voiceRoomUnmute(), Words.voiceRoomUnmute(), DiscLook.Off)
                else -> Triple(Words.voiceRoomMicOff(), Words.voiceRoomMicOff(), DiscLook.Off)
            }
            val micState = when (dock.mic) { Mic.On -> Words.s48CallMicrophoneOn(); Mic.Muted -> Words.voiceRoomMuted(); else -> null }
            // Without a microphone it is no button: it says what the banner says.
            WideButton(if (dock.mic == Mic.On) Icons.microphone else Icons.microphoneOff, micWord, if (micMissing) Words.voiceMicMissing() else micName, micLook, Modifier.weight(1f), enabled = !micMissing, state = micState) {
                onDock(when (dock.mic) { Mic.On -> DockAction.Mute; Mic.Muted -> DockAction.Unmute; else -> DockAction.WhyMicOff })
            }
            val (word, icon) = outputOf(dock.output)
            WideButton(icon, word, Words.voiceRoomSoundOutputRouteChange(word), DiscLook.Rest, Modifier.weight(1f)) { onDock(DockAction.ChooseOutput) }
        }
        Row(Modifier.height(IntrinsicSize.Min), Arrangement.spacedBy(Sizes.chipGap)) {
            WideButton(Icons.messages, Words.dmCallMessage(), Words.dmCallMessage(), DiscLook.Rest, Modifier.weight(1f)) { send(CallAction.Message) }
            WideButton(Icons.callEnd, Words.dmCallEnd(), Words.dmCallEnd(), DiscLook.Leave, Modifier.weight(1f), enabled = !ending, onClick = onEnd)
        }
    } else Row(box) {
        val each = Modifier.weight(1f)
        if (micMissing) DockButton(Icons.microphoneOff, Words.voiceRoomMicOff(), {}, each, DiscLook.Off, name = Words.voiceMicMissing(), enabled = false)
        else MicButton(dock.mic, onDock, each)
        OutputButton(dock.output, onDock, each)
        DockButton(Icons.messages, Words.dmCallMessage(), { send(CallAction.Message) }, each)
        DockButton(Icons.callEnd, Words.dmCallEnd(), onEnd, each, DiscLook.Leave, enabled = !ending)
    }
}

@Composable
private fun outputOf(output: OutputKind): Pair<String, Int> = when (output) {
    OutputKind.Speaker -> Words.voiceRoomSpeaker() to Icons.speaker
    OutputKind.Earpiece -> Words.voiceRoomEarpiece() to Icons.call
    OutputKind.Bluetooth, OutputKind.Wired -> Words.voiceRoomHeadset() to Icons.headset
    OutputKind.Other -> Words.voiceRoomSoundOutput() to Icons.speaker
}

/** A button of the dock with the largest letters: its sign and its word side by side, in a box of its own. */
@Composable
private fun WideButton(icon: Int, word: String, name: String, look: DiscLook, modifier: Modifier, enabled: Boolean = true, state: String? = null, onClick: () -> Unit) {
    val shape = RoundedCornerShape(Sizes.radiusCard)
    val (ground, edge, ink) = when (look) {
        DiscLook.Rest -> Triple(Colors.surfaceHigh, Dilla.colors.controlEdgeRaised, Colors.text)
        DiscLook.Off, DiscLook.LeaveSoft -> Triple(Colors.tintDanger, Colors.danger, Colors.danger)
        DiscLook.Leave -> Triple(Colors.danger, Colors.danger, Colors.inkOnAccent)
    }
    Row(
        modifier.fillMaxHeight().heightIn(min = Sizes.touchTarget).background(ground, shape).border(1.dp, edge, shape).clickable(null, Touch.raised(Sizes.radiusCard), enabled = enabled, role = Role.Button, onClick = onClick)
            .semantics { spokenName = name; if (state != null) stateDescription = state }.padding(horizontal = Sizes.rowGap, vertical = Sizes.rowGap),
        Arrangement.spacedBy(Sizes.rowGap), Alignment.CenterVertically,
    ) {
        Sign(icon, Sizes.largestRowSign, ink)
        DillaText(word, Type.interfaceLarge.copy(weight = BOLD), Modifier.unspoken(), ink)
    }
}

@Composable
private fun CallSheetView(sheet: CallSheet, send: (CallAction) -> Unit) = when (sheet) {
    is CallSheet.Outputs -> OutputSheet(sheet.outputs, { send(CallAction.PickOutput(it)) }, { send(CallAction.CloseSheet) })
}

