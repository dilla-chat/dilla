package chat.dilla.voice

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.dilla.components.Avatar
import chat.dilla.components.BackButton
import chat.dilla.components.BannerBlock
import chat.dilla.components.BottomSheet
import chat.dilla.components.ButtonKind
import chat.dilla.components.CentredPage
import chat.dilla.components.DASH
import chat.dilla.components.DillaButton
import chat.dilla.components.Dock
import chat.dilla.components.EmptyPage
import chat.dilla.components.OutputSheet
import chat.dilla.components.RoomPerson
import chat.dilla.components.SEMI_BOLD
import chat.dilla.components.SettingsRow
import chat.dilla.components.SheetOver
import chat.dilla.components.SheetSize
import chat.dilla.components.SheetTitle
import chat.dilla.components.Sign
import chat.dilla.components.SliderRow
import chat.dilla.components.SwitchRow
import chat.dilla.components.TextButton
import chat.dilla.components.dashed
import chat.dilla.components.lineBelow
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
import chat.dilla.home.VoicePerson
import chat.dilla.model.BannerKind
import chat.dilla.model.Mic
import chat.dilla.model.TrustStop

/** A voice channel before joining: who is here, and the way in. Opening it sends nothing. */
@Composable
fun VoicePreviewScreen(state: VoicePreviewState, send: (PreviewAction) -> Unit) = Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing)) {
    RoomHeader(state.room, Words.j1BeforeJoiningVoiceChannelServer(isolated(state.server)), { send(PreviewAction.Back) })
    val door = state.door
    if (door == Door.Gone) {
        CentredPage { EmptyPage(icon = null, Words.voiceGone(), null, button = Words.dAChannelBackToServer(isolated(state.server)), onButton = { send(PreviewAction.Back) }) }
        return@Column
    }
    val banner = Modifier.padding(start = Sizes.marginBanner, top = Sizes.bannerMarginTop, end = Sizes.marginBanner)
    when (door) {
        is Door.HeldBack -> (door.stop as? TrustStop.PersonChanged)?.let { BannerBlock(BannerKind.Warning, Words.voiceBlockedChanged(isolated(it.name)), banner, button = Words.settingsRedesignSafetyCompare(), onButton = { send(PreviewAction.Compare) }) }
            ?: BannerBlock(BannerKind.Warning, Words.voiceBlockedJoin(), banner)
        is Door.NetworkBlocks -> BannerBlock(BannerKind.Warning, Words.j1CallsCantGetThroughOn(), banner, second = Words.j1SomeMobileNetworksBlockCalls(isolated(door.instance)))
        else -> Unit
    }
    Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(Sizes.marginRow), Arrangement.spacedBy(Sizes.rowPreviewGap), Alignment.CenterHorizontally) {
        if (state.people != null) Faces(state.people)
        Column(Modifier.semantics(mergeDescendants = true) { heading() }, horizontalAlignment = Alignment.CenterHorizontally) {
            DillaText(state.room, Type.large, color = Colors.text, align = TextAlign.Center, shorten = Shortening.Name)
            // Until the voice list has come nothing is said of who is here: not even that nobody is.
            val who = if (door is Door.Full) Words.voiceFull() else state.people?.let { whoIsHere(it) }
            if (who != null) DillaText(who, Type.`interface`, color = Dilla.colors.textQuiet, align = TextAlign.Center)
        }
        if ((door is Door.Open || door == Door.Joining) && state.people.orEmpty().isNotEmpty()) Column(Modifier.fillMaxWidth().border(1.dp, Dilla.colors.cardEdge, RoundedCornerShape(Sizes.radiusCard))) {
            for (person in state.people.orEmpty()) PreviewRow(person)
        }
    }
    Column(Modifier.padding(horizontal = Sizes.marginRow).padding(bottom = Sizes.marginRow), Arrangement.spacedBy(Sizes.chipGap), Alignment.CenterHorizontally) {
        when (door) {
            is Door.NetworkBlocks -> {
                DillaButton(Words.j1TryAgain(), { send(PreviewAction.TryAgain) }, kind = ButtonKind.Secondary)
                TextButton(Words.j1ContactTheHost(), { send(PreviewAction.ContactHost) }, Modifier.fillMaxWidth(), quiet = true)
            }
            else -> {
                val open = door is Door.Open || door == Door.Joining
                DillaButton((door as? Door.Open)?.leaves?.let { Words.jJoinVoiceLeavesWhere(isolated(it)) } ?: Words.callStagePreviewJoin(), { send(PreviewAction.Join) }, kind = ButtonKind.Join, enabled = open, busy = door == Door.Joining)
                val below = when {
                    door is Door.Open && door.failed -> Words.voiceFailed()
                    open -> Words.j1BeforeJoiningOpeningThisChannelSendsNothing()
                    door is Door.Full -> Words.j1NOfMaxAreHere(door.here, door.max)
                    else -> null
                }
                if (below != null) DillaText(below, Type.extraSmall, color = if (door is Door.Open && door.failed) Colors.danger else Dilla.colors.textQuiet, align = TextAlign.Center)
            }
        }
    }
}

/** "Mira is here", "Mira, Sam and Björn are here", or nobody. */
@Composable
private fun whoIsHere(people: List<VoicePerson>): String {
    val names = people.map { isolated(it.person.name) }
    return when (names.size) {
        0 -> Words.callStagePreviewNobody()
        1 -> Words.callStagePreviewOne(names[0])
        2 -> Words.callStagePreviewMany(Words.shellMessageReactorsTwo(names[0], names[1]))
        3 -> Words.callStagePreviewMany(Words.shellMessageReactorsThree(names[0], names[1], names[2]))
        else -> Words.callStagePreviewMany(Words.shellMessageReactorsMany(names[0], names[1], names.size - 2))
    }
}

/** Up to three faces that overlap, or the sign of an empty room. */
@Composable
private fun Faces(people: List<VoicePerson>) {
    if (people.isEmpty()) Box(Modifier.size(Sizes.roomAvatar2).dashed(DASH, Dilla.colors.controlEdge, Sizes.roomAvatar2 / 2), Alignment.Center) { Sign(Icons.voice, Sizes.headerIcon, Dilla.colors.textQuiet) }
    else Row(Modifier.unspoken(), Arrangement.spacedBy(-Sizes.largestAvatar / OVERLAP)) { for (person in people.take(FACES)) Avatar(person.person, Sizes.largestAvatar, speaking = person.speaking) }
}
private const val FACES = 3
private const val SMALL_ROOM = 6
private const val THREE = 3
private const val FOUR = 4
/** By a sixth of a face. */
private const val OVERLAP = 6

@Composable
private fun PreviewRow(person: VoicePerson) {
    val how = when {
        person.live -> Words.j1BeforeJoiningSharingAScreen()
        person.soundOff -> Words.voiceRoomDeafened()
        person.microphoneOff -> Words.voiceRoomMuted()
        person.speaking -> Words.voiceRoomSpeaking()
        else -> null
    }
    Row(
        Modifier.fillMaxWidth().heightIn(min = Sizes.touchTarget).lineBelow(Dilla.colors.hairline).semantics(mergeDescendants = true) {}.padding(horizontal = Sizes.fieldPadding),
        Arrangement.spacedBy(Sizes.memberRowGap), Alignment.CenterVertically,
    ) {
        Avatar(person.person, Sizes.avatarMessage, speaking = person.speaking)
        DillaText(person.person.name, Type.interfaceLarge, Modifier.weight(1f), Colors.text, shorten = Shortening.Name, maxLines = 1)
        if (how != null) DillaText(how, Type.extraSmall, color = if (person.speaking && how == Words.voiceRoomSpeaking()) Colors.liveText else Dilla.colors.textQuiet)
    }
}

/** The room's line at the top: back, its name, and how it is connected or what it is. [end]: at the right, as "5 here". */
@Composable
private fun RoomHeader(room: String, about: String, onBack: () -> Unit, end: String? = null, live: Boolean = false) = Row(
    Modifier.fillMaxWidth().heightIn(min = Sizes.header).lineBelow(Dilla.colors.hairline).padding(horizontal = Sizes.headerPadding),
    Arrangement.spacedBy(Sizes.chipGap), Alignment.CenterVertically,
) {
    BackButton(onBack)
    // One stop, with the count: it reads the same at every size.
    Row(Modifier.weight(1f).semantics(mergeDescendants = true) { heading() }, Arrangement.spacedBy(Sizes.chipGap), Alignment.CenterVertically) {
    Column(Modifier.weight(1f)) {
        DillaText(room, Type.row.copy(weight = SEMI_BOLD), color = Colors.text, shorten = Shortening.Header, maxLines = 1)
        Row(horizontalArrangement = Arrangement.spacedBy(Sizes.textGapSmall), verticalAlignment = Alignment.CenterVertically) {
            if (live) Sign(Icons.signalBars, Sizes.serverSwitchIcon, Colors.live)
            DillaText(about, Type.extraSmall, color = if (live) Colors.liveText else Dilla.colors.textQuiet)
        }
    }
    if (end != null) DillaText(end, Type.extraSmall, color = Dilla.colors.textQuiet)
    }
}

/** Inside a voice channel. With the largest letters the people are a list. Leave is always there. */
@Composable
fun RoomScreen(state: RoomState, send: (RoomAction) -> Unit) = SheetOver(state.sheet?.let { sheet -> { RoomSheetView(sheet, state.people, send) } }) {
    Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))) {
        val connected = if (!state.connected) Words.voiceRoomNotConnected() else if (state.ping != null) Words.roomVoiceConnectedMs(state.ping) else Words.voiceDockConnected()
        val here = Words.roomNHere(state.people.size)
        // With the largest letters the count goes into the second line: there is no room beside it.
        if (Dilla.look.stacks) RoomHeader(state.room, "$connected · $here", { send(RoomAction.Back) }, live = state.connected)
        else RoomHeader(state.room, connected, { send(RoomAction.Back) }, here, live = state.connected)
        // One's own microphone and headset as the dock has them: the two never differ.
        val people = state.people.map { if (it.isYou) it.copy(microphoneOff = state.dock.mic != Mic.On, soundOff = state.dock.deafened) else it }
        val size = roomAvatar(people.size)
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()), Arrangement.Center, Alignment.CenterHorizontally) {
            // In rows of as many as the board has; with the largest letters each person is a row of their own, so the grid is a list.
            val inARow = if (Dilla.look.stacks) 1 else when (people.size) { in 0..2 -> people.size.coerceAtLeast(1); in 3..SMALL_ROOM -> THREE; else -> FOUR }
            Column(Modifier.fillMaxWidth().padding(Sizes.marginRow), Arrangement.spacedBy(Sizes.rowPreviewGap)) {
                for (row in people.chunked(inARow)) Row(Modifier.fillMaxWidth(), Arrangement.Center) {
                    for (person in row) RoomPerson(person, size, { send(RoomAction.OpenPerson(person.person.id)) }, if (Dilla.look.stacks) Modifier else Modifier.weight(1f, fill = false).widthIn(min = size + Sizes.marginRow))
                }
            }
            if (people.size <= 1) DillaText(Words.roomNobodyElseIsHereYet(), Type.`interface`, Modifier.padding(top = Sizes.marginRow), Dilla.colors.textQuiet, TextAlign.Center)
        }
        Dock(state.dock, { send(RoomAction.Dock(it)) })
    }
}

@Composable
private fun RoomSheetView(sheet: RoomSheet, people: List<VoicePerson>, send: (RoomAction) -> Unit) {
    val close = { send(RoomAction.CloseSheet) }
    when (sheet) {
        is RoomSheet.Outputs -> OutputSheet(sheet.outputs, { send(RoomAction.PickOutput(it)) }, close)
        is RoomSheet.PersonMenu -> PersonMenu(sheet, inCall = sheet.person.isYou || people.any { it.person.id == sheet.person.person.id }, send, close)
    }
}

/** Somebody in this call. One's own has only the profile; somebody who is not in it any more has no volume and no mute. */
@Composable
private fun PersonMenu(sheet: RoomSheet.PersonMenu, inCall: Boolean, send: (RoomAction) -> Unit, onClose: () -> Unit) {
    val person = sheet.person
    val id = person.person.id
    BottomSheet(SheetSize.Small, person.person.name, onClose, look = SheetTitle.Unseen) {
        Row(Modifier.fillMaxWidth().padding(horizontal = Sizes.sheetRowPadding, vertical = Sizes.chipGap).semantics(mergeDescendants = true) { heading() }, Arrangement.spacedBy(Sizes.memberRowGap), Alignment.CenterVertically) {
            Avatar(person.person, Sizes.avatarMember)
            Column {
                DillaText(person.person.name, Type.row.copy(weight = SEMI_BOLD), color = Colors.text, shorten = Shortening.Name)
                val how = when { person.soundOff -> Words.voiceRoomDeafened(); person.microphoneOff -> Words.voiceRoomMuted(); person.speaking -> Words.voiceRoomSpeaking(); else -> null }
                DillaText(listOfNotNull("@${isolated(person.person.handle)}", how).joinToString(" · "), Type.extraSmall, color = Dilla.colors.textQuiet)
            }
        }
        if (!person.isYou && inCall) {
            SliderRow(Words.callStageMenuVolume(), sheet.volume, { send(RoomAction.Volume(id, it)) })
            SwitchRow(Words.callStageMenuMuteForMe(), sheet.mutedForMe, { send(RoomAction.MuteForMe(id, it)) })
        }
        SettingsRow(Words.profileTitle(), { send(RoomAction.Profile(id)) }, leadsOn = false)
        if (!person.isYou) {
            SettingsRow(Words.gMessage(), { send(RoomAction.Message(id)) }, leadsOn = false)
            SettingsRow(Words.blockBlock(), { send(RoomAction.Block(id)) }, danger = true, leadsOn = false)
        }
    }
}
