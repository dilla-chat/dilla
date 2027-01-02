package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.spokenName
import chat.dilla.home.VoicePerson
import chat.dilla.model.DockAction
import chat.dilla.model.DockState
import chat.dilla.model.Mic
import chat.dilla.model.micPress
import chat.dilla.model.Output
import chat.dilla.model.OutputKind
import kotlin.math.min

/** What a round button of a call says by its colour, always beside a word. */
enum class DiscLook { Rest, /** Something of this person's is off. */ Off, /** The way out, beside others. */ LeaveSoft, Leave }

/** The disc alone. What is around it is the button and has the name. */
@Composable
internal fun Disc(icon: Int, look: DiscLook, size: Dp, sign: Dp) {
    val (ground, edge, ink) = when (look) {
        DiscLook.Rest -> Triple(Colors.surfaceHigh, Dilla.colors.controlEdgeRaised, Colors.text)
        DiscLook.Off -> Triple(Colors.tintDanger, Colors.danger, Colors.danger)
        DiscLook.LeaveSoft -> Triple(Colors.tintDanger, if (Dilla.look.contrast) Colors.danger else Colors.danger.copy(alpha = Sizes.leaveSoftEdgeOpacity / WHOLE), Colors.danger)
        DiscLook.Leave -> Triple(Colors.danger, Colors.danger, Colors.inkOnAccent)
    }
    Box(Modifier.size(size).background(ground, CircleShape).border(1.dp, edge, CircleShape), Alignment.Center) { Sign(icon, sign, ink) }
}

/** A disc with its [word] under it. [name]: what a reader hears, where the word alone does not say what a tap does. */
@Composable
fun DockButton(icon: Int, word: String, onClick: () -> Unit, modifier: Modifier = Modifier, look: DiscLook = DiscLook.Rest, name: String = word, enabled: Boolean = true, disc: Dp = Sizes.dockDisc, state: String? = null) {
    val large = Dilla.look.stacks
    Column(
        modifier.widthIn(min = Sizes.dockDiscWidth).clickable(null, Touch.raised(Sizes.radiusCard), enabled = enabled, role = Role.Button, onClick = onClick).semantics { spokenName = name; if (state != null) stateDescription = state },
        Arrangement.spacedBy(Sizes.dockDiscGap), Alignment.CenterHorizontally,
    ) {
        Disc(icon, look, if (large) Sizes.largestDockDisc else disc, if (large) Sizes.largestRowSign else Sizes.dockIcon)
        DillaText(word, Type.dockLabel, Modifier.unspoken(), if (look == DiscLook.Rest) Colors.textStrong else Colors.danger, TextAlign.Center)
    }
}

/** The microphone: its word is what a tap does, but where a tap does nothing about it, it says how things are. */
@Composable
fun MicButton(mic: Mic, onAction: (DockAction) -> Unit, modifier: Modifier = Modifier, locked: Boolean = false) = when (mic) {
    // The word is what a tap does; the state says how things are.
    Mic.On -> DockButton(Icons.microphone, Words.androidMute(), { onAction(DockAction.Mute) }, modifier, enabled = !locked, state = Words.s48CallMicrophoneOn())
    Mic.Muted -> DockButton(Icons.microphoneOff, Words.voiceRoomUnmute(), { onAction(DockAction.Unmute) }, modifier, DiscLook.Off, enabled = !locked, state = Words.voiceRoomMuted())
    Mic.Off -> DockButton(Icons.microphoneOff, Words.voiceRoomMicOff(), { onAction(DockAction.WhyMicOff) }, modifier, DiscLook.Off)
    Mic.MutedByModerator -> DockButton(Icons.microphoneOff, Words.voiceStateMuted(), {}, modifier, DiscLook.Off, name = Words.voiceModMutedMarker(), enabled = false)
}

@Composable
fun DeafenButton(deafened: Boolean, onAction: (DockAction) -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true) =
    if (deafened) DockButton(Icons.headsetOff, Words.voiceRoomUndeafen(), { onAction(DockAction.Undeafen) }, modifier, DiscLook.Off, enabled = enabled, state = Words.voiceRoomDeafened())
    else DockButton(Icons.headset, Words.callStageBarDeafen(), { onAction(DockAction.Deafen) }, modifier, enabled = enabled, state = Words.voiceRoomOff())

/** It names where the sound goes, and opens the other places. */
@Composable
fun OutputButton(output: OutputKind, onAction: (DockAction) -> Unit, modifier: Modifier = Modifier) {
    val (word, icon) = when (output) {
        OutputKind.Speaker -> Words.voiceRoomSpeaker() to Icons.speaker
        OutputKind.Earpiece -> Words.voiceRoomEarpiece() to Icons.call
        OutputKind.Bluetooth, OutputKind.Wired -> Words.voiceRoomHeadset() to Icons.headset
        // A car, a cast, a USB box: no headset, and no word of ours for it.
        OutputKind.Other -> Words.voiceRoomSoundOutput() to Icons.speaker
    }
    val name = if (output == OutputKind.Other) word else Words.voiceRoomSoundOutputRouteChange(word)
    DockButton(icon, word, { onAction(DockAction.ChooseOutput) }, modifier, name = name)
}

@Composable
fun LeaveButton(onAction: (DockAction) -> Unit, modifier: Modifier = Modifier) = DockButton(Icons.callEnd, Words.androidLeave(), { onAction(DockAction.Leave) }, modifier, DiscLook.Leave)

/** What a person can do in a voice channel. Mute is always at the left and Leave always at the right. */
@Composable
fun Dock(state: DockState, onAction: (DockAction) -> Unit, modifier: Modifier = Modifier) {
    val line = Dilla.colors.hairline
    Row(
        modifier.fillMaxWidth().background(Colors.ground2).drawBehind { drawRect(line, size = Size(size.width, 1.dp.toPx())) }.navigationBarsPadding()
            .padding(horizontal = Sizes.headerPadding, vertical = Sizes.marginBanner).semantics { isTraversalGroup = true },
    ) {
        val each = Modifier.weight(1f)
        MicButton(state.mic, onAction, each, locked = state.mic != Mic.Off && state.micPress == null)
        DeafenButton(state.deafened, onAction, each, enabled = !state.deafenedByModerator)
        OutputButton(state.output, onAction, each)
        LeaveButton(onAction, each)
    }
}

/** Where the sound can go right now. A headset that is plugged in takes it by itself. */
@Composable
fun OutputSheet(outputs: List<Output>, onPick: (String) -> Unit, onClose: () -> Unit) = BottomSheet(SheetSize.Small, Words.voiceRoomSoundOutput(), onClose) {
    Column(Modifier.padding(top = Sizes.chipGap).selectableGroup()) {
        for (output in outputs) {
            val (name, about) = when (output.kind) {
                OutputKind.Speaker -> Words.voiceRoomSpeaker() to Words.voiceRoomThisIphone()
                OutputKind.Earpiece -> Words.voiceRoomEarpiece() to Words.voiceRoomHeldToTheEar()
                OutputKind.Bluetooth -> (output.name ?: Words.voiceRoomEarbuds()) to Words.voiceRoomBluetooth()
                OutputKind.Wired -> Words.voiceRoomWiredHeadset() to Words.voiceRoomPluggedIn()
                OutputKind.Other -> (output.name ?: Words.voiceRoomSoundOutput()) to null
            }
            val large = Dilla.look.stacks
            val inUse: @Composable () -> Unit = {
                Row(horizontalArrangement = Arrangement.spacedBy(Sizes.rowPreviewGap), verticalAlignment = Alignment.CenterVertically) {
                    DillaText("✓", Type.`interface`, Modifier.unspoken(), Dilla.colors.accentSign)
                    DillaText(Words.voiceRoomInUse(), Type.`interface`, color = Dilla.colors.accentSign)
                }
            }
            SheetLine(Sizes.outputRow, Sizes.rowGap, Modifier.selectable(output.inUse, null, Touch.raised(Sizes.radiusCard), role = Role.RadioButton) { onPick(output.id) }) {
                Column(Modifier.weight(1f)) {
                    DillaText(name, if (output.inUse) Type.row.copy(weight = BOLD) else Type.row, color = Colors.text)
                    if (about != null) DillaText(about, Type.extraSmall, color = Dilla.colors.textQuiet)
                    if (large && output.inUse) inUse()
                }
                if (!large && output.inUse) inUse()
            }
        }
    }
}

/** How large somebody is drawn among [count] people in a voice channel. */
fun roomAvatar(count: Int): Dp = when {
    count <= 1 -> Sizes.roomAvatar1
    count == 2 -> Sizes.roomAvatar2
    count <= 6 -> Sizes.roomAvatar3To6
    count <= 12 -> Sizes.roomAvatar7To12
    else -> Sizes.roomAvatar13Up
}

/** Somebody in a voice channel, in a disc of [size] with the name under it, and with large text in a row. What lasts stands as a sign on the disc and as a word. */
@Composable
fun RoomPerson(person: VoicePerson, size: Dp, onOpen: () -> Unit, modifier: Modifier = Modifier) {
    val sign = if (person.mutedByModerator) Icons.microphoneOff else if (person.soundOff) Icons.headsetOff else if (person.microphoneOff) Icons.microphoneOff else if (person.idle) Icons.moonAfk else null
    // Whoever hears nothing is muted as well, without saying. Who speaks changes too fast to stand beside what lasts.
    val off = when {
        person.mutedByModerator -> listOfNotNull(Words.voiceRoomYou().takeIf { person.isYou }, Words.voiceRoomMutedByAModerator()).joinToString(" · ")
        person.isYou && person.soundOff -> Words.voiceRoomYouDeafened()
        person.isYou && person.microphoneOff -> Words.voiceRoomYouMuted()
        person.soundOff -> Words.voiceRoomDeafened()
        person.microphoneOff -> Words.voiceRoomMuted()
        person.isYou -> Words.voiceRoomYou()
        person.idle -> Words.voiceRoomIdle()
        else -> null
    }
    val how = listOfNotNull(off, Words.j1BeforeJoiningSharingAScreen().takeIf { person.live }).joinToString(" · ").ifEmpty { if (person.speaking) Words.voiceRoomSpeaking() else null }
    // One node: the name, and how they are as its state, so that a change of who speaks changes the state alone and is told to nobody.
    val name = person.person.name
    val color = if (person.speaking && !person.microphoneOff && !person.mutedByModerator && !person.isYou) Colors.liveText else Dilla.colors.textQuiet
    val large = Dilla.look.stacks
    val whole = modifier.clickable(null, Touch.raised(Sizes.radiusCard), role = Role.Button, onClick = onOpen).semantics { spokenName = name; if (how != null) stateDescription = how }
    val disc: @Composable (Dp) -> Unit = { across ->
        Box {
            Avatar(person.person, across, speaking = person.speaking)
            if (sign != null) Box(
                Modifier.align(Alignment.BottomEnd).offset(Sizes.speakingRingGap, Sizes.speakingRingGap).size(maxOf(Sizes.serverSwitchMark, across / BADGE)).background(Colors.ground, CircleShape).padding(Sizes.statusDotEdge).background(Colors.ground2, CircleShape),
                Alignment.Center,
            ) { Sign(sign, maxOf(Sizes.serverSwitchIcon, across / BADGE / 2), if (sign == Icons.moonAfk) Dilla.colors.textQuiet else Colors.danger) }
        }
    }
    if (large) Row(whole.fillMaxWidth().lineBelow(Dilla.colors.hairline).padding(horizontal = Sizes.marginRow, vertical = Sizes.rowGap), Arrangement.spacedBy(Sizes.dmRowGap), Alignment.CenterVertically) {
        disc(Sizes.largestAvatar)
        Column {
            DillaText(person.person.name, Type.row.copy(weight = SEMI_BOLD), Modifier.unspoken(), Colors.text, shorten = Shortening.Name)
            if (how != null) DillaText(how, Type.extraSmall, Modifier.unspoken(), color)
        }
    } else Column(whole.widthIn(min = Sizes.touchTarget).padding(Sizes.rowPreviewGap), Arrangement.spacedBy(Sizes.textGapSmall), Alignment.CenterHorizontally) {
        disc(size)
        DillaText(person.person.name, Type.interfaceLarge.copy(weight = SEMI_BOLD), Modifier.padding(top = Sizes.chipGap).unspoken(), Colors.text, TextAlign.Center, Shortening.Name, maxLines = 1)
        if (how != null) DillaText(how, Type.extraSmall, Modifier.unspoken(), color, TextAlign.Center)
    }
}
/** The small disc on a large one is a quarter of it. */
private const val BADGE = 4
