package chat.dilla.voice

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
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
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.IntSize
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
import chat.dilla.components.Heard
import chat.dilla.components.MicButton
import chat.dilla.components.OutputSheet
import chat.dilla.components.PictureChip
import chat.dilla.components.RoomPerson
import chat.dilla.components.SEMI_BOLD
import chat.dilla.components.SettingsRow
import chat.dilla.components.SheetOver
import chat.dilla.components.SheetSize
import chat.dilla.components.SheetTitle
import chat.dilla.components.Sign
import chat.dilla.components.SignButton
import chat.dilla.components.SliderRow
import chat.dilla.components.SmallButton
import chat.dilla.components.StageControls
import chat.dilla.components.StageTile
import chat.dilla.components.SwitchRow
import chat.dilla.components.TextButton
import chat.dilla.components.Touch
import chat.dilla.components.dashed
import chat.dilla.components.lineBelow
import chat.dilla.components.roomAvatar
import chat.dilla.components.spoken
import chat.dilla.components.stacks
import chat.dilla.components.unspoken
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.SharePicture
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.design.spokenName
import chat.dilla.home.VoicePerson
import chat.dilla.model.BannerKind
import chat.dilla.model.Mic
import chat.dilla.model.StageAction
import chat.dilla.model.TrustStop
import chat.dilla.model.printed

/** A voice channel before joining: who is here, and the way in. Opening it sends nothing. */
@Composable
fun VoicePreviewScreen(state: VoicePreviewState, send: (PreviewAction) -> Unit) = Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing)) {
    RoomHeader(state.room, Words.j1BeforeJoiningVoiceChannelServer(isolated(state.server)), { send(PreviewAction.Back) }, signal = false)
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
private fun RoomHeader(room: String, about: String, onBack: () -> Unit, end: String? = null, tone: Tone = Tone.Quiet, signal: Boolean = true, backName: String? = null) = Row(
    Modifier.fillMaxWidth().heightIn(min = Sizes.header).lineBelow(Dilla.colors.hairline).padding(horizontal = Sizes.headerPadding),
    Arrangement.spacedBy(Sizes.chipGap), Alignment.CenterVertically,
) {
    BackButton(onBack, name = backName ?: Words.factorBack())
    // One stop, with the count: it reads the same at every size.
    Row(Modifier.weight(1f).semantics(mergeDescendants = true) { heading() }, Arrangement.spacedBy(Sizes.chipGap), Alignment.CenterVertically) {
    Column(Modifier.weight(1f)) {
        DillaText(room, Type.row.copy(weight = SEMI_BOLD), color = Colors.text, shorten = Shortening.Header, maxLines = 1)
        Row(horizontalArrangement = Arrangement.spacedBy(Sizes.textGapSmall), verticalAlignment = Alignment.CenterVertically) {
            if (signal) Sign(Icons.signalBars, Sizes.serverSwitchIcon, when (tone) { Tone.Live -> Colors.live; Tone.Warn -> Colors.warn; Tone.Quiet -> Dilla.colors.decorationFaint }, Modifier.unspoken())
            DillaText(about, Type.extraSmall, color = when (tone) { Tone.Live -> Colors.liveText; Tone.Warn -> Colors.warn; Tone.Quiet -> Dilla.colors.textQuiet })
        }
    }
    if (end != null) DillaText(end, Type.extraSmall, color = Dilla.colors.textQuiet)
    }
}

/** The colour of the line under the room's name, and of its signal. */
private enum class Tone { Live, Warn, Quiet }

/**
 * Inside a voice channel. With the largest letters the people are a list. Leave is always there while one is in the call; when it is over the room gives way to why.
 * One banner at a time under the header. Who comes and goes is told while five are here at most; one's own microphone as it changes. Nothing else of anybody.
 */
@Composable
fun RoomScreen(state: RoomState, send: (RoomAction) -> Unit) = SheetOver(state.sheet?.takeIf { state.end == null }?.let { sheet -> { RoomSheetView(sheet, state.people, send) } }) {
    val stage = state.stage as? Stage.Watching
    val shown = stage?.shown
    // On its side the picture fills the phone, while nothing stops the call: a pause or a lost connection is said by the room, upright or not.
    val isStopped = !state.connected || state.banner.let { it is RoomBanner.PausedSafetyNumber || it == RoomBanner.PausedUncheckedDevice || it == RoomBanner.OnHoldForPhoneCall || it == RoomBanner.Rejoining }
    if (stage != null && shown != null && state.end == null && !isStopped && isSideways()) {
        WideStage(stage, shown, state, send)
        return@SheetOver
    }
    Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))) {
        val banner = state.banner
        val isPaused = banner is RoomBanner.PausedSafetyNumber || banner == RoomBanner.PausedUncheckedDevice || banner == RoomBanner.OnHoldForPhoneCall
        val (line, tone) = when {
            state.end != null || !state.connected -> Words.voiceRoomNotConnected() to Tone.Quiet
            isPaused -> Words.voiceDockPausedLabel() to Tone.Quiet
            banner == RoomBanner.Rejoining -> Words.voiceDockConnecting() to Tone.Quiet
            banner is RoomBanner.Weak -> Words.roomWeakMs(banner.ping) to Tone.Warn
            state.ping != null -> Words.roomVoiceConnectedMs(state.ping) to Tone.Live
            else -> Words.voiceDockConnected() to Tone.Live
        }
        val here = Words.roomNHere(state.people.size).takeIf { state.end == null }
        // With the largest letters the count goes into the second line: there is no room beside it.
        // The way back leaves the room on the page only: the call goes on, and a share stays, small.
        val server = isolated(state.server)
        val backName = if (state.end != null) null else if (stage != null) Words.voiceRoomBackToServerTheCallShare(server) else Words.voiceRoomBackToServerTheCall(server)
        if (Dilla.look.stacks || here == null) RoomHeader(state.room, listOfNotNull(line, here).joinToString(" · "), { send(RoomAction.Back) }, tone = tone, backName = backName)
        else RoomHeader(state.room, line, { send(RoomAction.Back) }, here, tone = tone, backName = backName)
        val end = state.end
        if (end != null) {
            Ended(end, state, send)
            return@Column
        }
        if (banner != null) RoomBannerView(banner, state.room, send)
        // One's own microphone and headset as the dock has them: the two never differ.
        val people = state.people.map { if (it.isYou) it.copy(microphoneOff = state.dock.mic != Mic.On, soundOff = state.dock.deafened) else it }
        // Not connected, rejoining or paused, nothing is told; with a lost or refused microphone only its banner.
        RoomHeard(people, state.dock.mic, canTell = state.connected && !isPaused && banner != RoomBanner.Rejoining, micSays = banner != RoomBanner.NoMicrophone && banner != RoomBanner.MicrophoneBlocked)
        val size = roomAvatar(people.size)
        if (stage != null && shown != null) {
            Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
                StageTile(shown, stage.controls, { send(RoomAction.OnStage(it)) }, Modifier.padding(top = Sizes.rowPreviewGap))
                if (stage.tiles.size > 1) Sources(stage, send)
                StageControls(shown, stage.volume, { send(RoomAction.OnStage(it)) })
                Strip(people, send)
            }
        } else Column(Modifier.weight(1f).verticalScroll(rememberScrollState()), Arrangement.Center, Alignment.CenterHorizontally) {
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
private fun isSideways(): Boolean = with(LocalWindowInfo.current.containerSize) { width > height }

/** The shares and cameras to watch, side by side: the one on the stage, and the others to tap. */
@Composable
private fun Sources(stage: Stage.Watching, send: (RoomAction) -> Unit) = Row(Modifier.fillMaxWidth().padding(horizontal = Sizes.fieldPadding, vertical = Sizes.rowGap), Arrangement.spacedBy(Sizes.chipGap)) {
    for (tile in stage.tiles) {
        val onStage = tile.id == stage.onStage
        val name = if (tile.isCamera) Words.voiceRoomNameCamera(isolated(tile.by)) else Words.callStageScreenOf(isolated(tile.by))
        Column(
            Modifier.weight(1f).clickable(null, Touch.raised(Sizes.radiusCard), enabled = !onStage, role = Role.Button) { send(RoomAction.Pick(tile.id)) }.semantics(mergeDescendants = true) {},
            Arrangement.spacedBy(Sizes.textGapSmall),
        ) {
            Box(Modifier.fillMaxWidth().aspectRatio(Sizes.stageWidth / Sizes.stageHeight).border(if (onStage) Sizes.radioRing else 1.dp, if (onStage) Colors.accent else Dilla.colors.controlEdge, RoundedCornerShape(Sizes.radiusButton)).padding(Sizes.statusDotEdge).background(Colors.stageTile), Alignment.Center) {
                // Only the stage is watched: the others draw no picture, and are in nobody's count until they are on it.
                if (onStage) SharePicture(tile.picture, Modifier.matchParentSize())
                else Sign(if (tile.isCamera) Icons.camera else Icons.shareScreen, Sizes.headerIcon, Dilla.colors.textQuiet)
            }
            DillaText(name, Type.extraSmall.copy(weight = SEMI_BOLD), color = Colors.text, shorten = Shortening.Name, maxLines = 1)
            DillaText(if (onStage) Words.voiceRoomOnTheStage() else Words.voiceRoomTapToWatch(), Type.extraSmall, color = Dilla.colors.textQuiet)
        }
    }
}

/** The people while something is watched: small, in one row that scrolls, with what they share. */
@Composable
private fun Strip(people: List<VoicePerson>, send: (RoomAction) -> Unit) {
    // With the largest letters each is a row of its own, as in the room.
    if (Dilla.look.stacks) Column { for (person in people) RoomPerson(person, Sizes.avatarMember, { send(RoomAction.OpenPerson(person.person.id)) }) }
    else Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = Sizes.fieldPadding, vertical = Sizes.rowGap), Arrangement.spacedBy(Sizes.rowGap)) {
        for (person in people) RoomPerson(person, Sizes.avatarMember, { send(RoomAction.OpenPerson(person.person.id)) })
    }
}

/** On its side: the picture, and over it what a tap shows. Hidden, a reader still finds the way to show them. */
@Composable
private fun WideStage(stage: Stage.Watching, shown: chat.dilla.model.StageTileState, state: RoomState, send: (RoomAction) -> Unit) = Box(Modifier.fillMaxSize().background(Colors.viewer)) {
    // Zoomed, a finger moves the picture, no further than its edge; at 1x it stands in the middle.
    var pan by remember(stage.zoom) { mutableStateOf(Offset.Zero) }
    var room by remember { mutableStateOf(IntSize.Zero) }
    val zoom = stage.zoom.toFloat()
    Box(Modifier.matchParentSize().clipToBounds().clearAndSetSemantics {}.onSizeChanged { room = it }) {
        // Larger as it is drawn, not as it is laid out: nothing of it leaves the phone for a reader.
        SharePicture(shown.picture, Modifier.matchParentSize().drawWithContent { translate(pan.x, pan.y) { scale(zoom) { this@drawWithContent.drawContent() } } }, whole = true)
    }
    val toggle = Words.voiceRoomShowOrHideTheControls()
    Box(Modifier.matchParentSize().pointerInput(zoom) {
        if (zoom > 1f) detectDragGestures { _, by ->
            val (most, high) = room.width * (zoom - 1) / 2 to room.height * (zoom - 1) / 2
            pan = Offset((pan.x + by.x).coerceIn(-most, most), (pan.y + by.y).coerceIn(-high, high))
        }
    }.clickable(null, null, role = Role.Button) { send(RoomAction.OnStage(StageAction.ToggleControls)) }.semantics { spokenName = toggle })
    if (!stage.controls) return@Box
    val inset = Modifier.windowInsetsPadding(WindowInsets.safeDrawing).padding(Sizes.stageInset)
    Row(Modifier.align(Alignment.TopCenter).fillMaxWidth().then(inset), Arrangement.spacedBy(Sizes.stageChipGap), Alignment.CenterVertically) {
        BackButton({ send(RoomAction.Upright) }, name = Words.voiceRoomBackToTheRoomUpright())
        PictureChip { DillaText(shown.spoken(), Type.extraSmall.copy(weight = SEMI_BOLD), color = Colors.text, maxLines = 1) }
        PictureChip { DillaText(if (shown.lowered) Words.voiceRoomQualityLowerQuality(shown.quality) else shown.quality, Type.extraSmall, color = Colors.text) }
        val watchers = Words.callStageWatchingSpoken(shown.watchers)
        if (shown.watchers > 0) PictureChip(Modifier.semantics(mergeDescendants = true) { spokenName = watchers }) {
            Sign(Icons.watchers, Sizes.serverSwitchIcon, Colors.text)
            DillaText("${shown.watchers}", Type.extraSmall, Modifier.unspoken(), Colors.text)
        }
        Box(Modifier.weight(1f))
        SmallButton(Words.voiceRoomStopWatching(), { send(RoomAction.OnStage(StageAction.Stop)) })
    }
    Row(Modifier.align(Alignment.BottomCenter).fillMaxWidth().then(inset), Arrangement.spacedBy(Sizes.stageChipGap), Alignment.CenterVertically) {
        MicButton(state.dock.mic, { send(RoomAction.Dock(it)) })
        state.people.firstOrNull { it.speaking && !it.isYou }?.let { PictureChip { Avatar(it.person, Sizes.avatarMessage); DillaText("${isolated(it.person.name)} ${Words.voiceRoomSpeaking()}", Type.extraSmall, color = Colors.text) } }
        Box(Modifier.weight(1f))
        val volume = "${Words.callStageMenuStreamVolume()}, ${Words.voiceVolumeValue(stage.volume)}"
        if (shown.hasSound) PictureChip(Modifier.semantics(mergeDescendants = true) { spokenName = volume }) {
            Sign(Icons.speaker, Sizes.serverSwitchIcon, Colors.text)
            DillaText(Words.voiceVolumeValue(stage.volume), Type.extraSmall, Modifier.unspoken(), Colors.text)
        }
        val zoomed = stage.zoom > 1
        SignButton(if (zoomed) Words.s413ZoomOut() else Words.s413ZoomIn(), { send(RoomAction.Zoom(if (zoomed) 1 else ZOOMED)) }) {
            Box(Modifier.background(if (zoomed) Colors.accent else Dilla.colors.chipOnPicture, RoundedCornerShape(Sizes.radiusButton)).padding(horizontal = Sizes.stageChipPadding, vertical = Sizes.textGapSmall)) {
                DillaText(if (zoomed) Words.voiceRoomZoom2() else Words.voiceRoomZoom1(), Type.extraSmall.copy(weight = SEMI_BOLD), Modifier.unspoken(), if (zoomed) Colors.inkOnAccent else Colors.text)
            }
        }
        SignButton(Words.voiceRoomMakeItSmallAndKeep(), { send(RoomAction.OnStage(StageAction.MakeSmall)) }) { Sign(Icons.makeSmall, Sizes.callBarIcon, Colors.text) }
    }
}
private const val ZOOMED = 2

/** What the room says by itself: who came or went while five are here at most, and one's own microphone. Never who speaks, nor anybody else's microphone. */
@Composable
private fun RoomHeard(people: List<VoicePerson>, mic: Mic, canTell: Boolean, micSays: Boolean) {
    val before = remember { arrayOf<Pair<List<VoicePerson>, Mic>?>(null) }
    val micBefore = remember { arrayOf(mic) }
    var told by remember { mutableIntStateOf(0) }
    var news by remember { mutableStateOf(emptyList<RoomNews>()) }
    SideEffect {
        val was = before[0]
        val oldMic = micBefore[0]
        micBefore[0] = mic
        // Where nothing can be told the list is forgotten: the first one after that is where it begins again.
        before[0] = (people to mic).takeIf { canTell }
        val now = buildList {
            if (was != null && canTell) {
                val (old, _) = was
                val ids = old.map { it.person.id }.toSet()
                val newIds = people.map { it.person.id }.toSet()
                if (people.size <= FEW && old.size <= FEW) {
                    people.filter { !it.isYou && it.person.id !in ids }.forEach { add(RoomNews.Joined(it.person.name)) }
                    old.filter { !it.isYou && it.person.id !in newIds }.forEach { add(RoomNews.Left(it.person.name)) }
                }
            }
            // The person's own press, also while the call is paused; a microphone that went away or was refused is its banner's.
            if (micSays && setOf(oldMic, mic) == setOf(Mic.On, Mic.Muted)) add(RoomNews.Microphone(mic == Mic.On))
        }
        if (now.isNotEmpty()) { news = now; told++ }
    }
    val words = news.map { when (it) { is RoomNews.Joined -> Words.s413NameJoined(isolated(it.name)); is RoomNews.Left -> Words.s413NameLeft(isolated(it.name)); is RoomNews.Microphone -> if (it.on) Words.s413MicrophoneOn() else Words.voiceAnnounceMuted() } }
    Heard(told.takeIf { it > 0 }, words.joinToString(" ").ifEmpty { null })
}
private sealed interface RoomNews {
    data class Joined(val name: String) : RoomNews { override fun toString() = printed(name) }
    data class Left(val name: String) : RoomNews { override fun toString() = printed(name) }
    data class Microphone(val on: Boolean) : RoomNews
}
/** Up to so many people the room tells who comes and goes; with more only on request. */
private const val FEW = 5

/** One at a time, as the boards draw them: what is happening, and its button. */
@Composable
private fun RoomBannerView(banner: RoomBanner, room: String, send: (RoomAction) -> Unit) {
    val place = Modifier.padding(start = Sizes.marginBanner, top = Sizes.bannerMarginTop, end = Sizes.marginBanner)
    val watch = Words.voiceRoomWatch()
    when (banner) {
        is RoomBanner.SharingRuns -> BannerBlock(BannerKind.News, Words.voiceRoomNameIsSharingAScreen(isolated(banner.by)), place, second = Words.voiceRoomQualityNWatching(banner.quality, banner.watchers), button = watch, onButton = { send(RoomAction.Watch) })
        is RoomBanner.ShareStarted -> BannerBlock(BannerKind.News, Words.voiceRoomNameStartedSharingAScreen(isolated(banner.by)), place, second = banner.quality, button = watch, onButton = { send(RoomAction.Watch) })
        is RoomBanner.ShareOnMobileData -> BannerBlock(BannerKind.News, Words.voiceRoomNameIsSharingAScreen(isolated(banner.by)), place, second = Words.voiceRoomWatchingUsesMobileData(), button = watch, onButton = { send(RoomAction.Watch) })
        is RoomBanner.ShareEnded -> BannerBlock(BannerKind.News, Words.voiceRoomNameStoppedSharing(isolated(banner.by)), place)
        is RoomBanner.SharerLeft -> BannerBlock(BannerKind.News, Words.voiceRoomNameLeftRoomSoThe(isolated(banner.by), isolated(room)), place)
        is RoomBanner.Weak -> BannerBlock(BannerKind.Warning, Words.voiceDockWeak(), place, second = Words.voiceRoomVoiceComesFirstThePicture())
        RoomBanner.Rejoining -> BannerBlock(BannerKind.Warning, Words.voiceAnnounceRejoining(isolated(room)), place)
        is RoomBanner.Moved -> BannerBlock(BannerKind.News, Words.voiceModMoved(isolated(room)), place, button = banner.back?.let { Words.voiceRoomBackToRoom(isolated(it)) }, onButton = { send(RoomAction.GoBack) })
        RoomBanner.MutedByModerator -> BannerBlock(BannerKind.News, Words.voiceModMutedMarker(), place, second = Words.voiceRoomYouCanListenOnlyA())
        RoomBanner.NoMicrophone -> BannerBlock(BannerKind.News, Words.voiceMicMissing(), place)
        RoomBanner.MicrophoneBlocked -> BannerBlock(BannerKind.Warning, Words.voiceMicDenied(), place, button = Words.settingsTitle(), onButton = { send(RoomAction.OpenSettings) })
        is RoomBanner.PausedSafetyNumber -> BannerBlock(BannerKind.Warning, Words.voicePaused(isolated(banner.name)), place, button = Words.settingsRedesignSafetyCompare(), onButton = { send(RoomAction.Compare) })
        RoomBanner.PausedUncheckedDevice -> BannerBlock(BannerKind.Warning, Words.voiceHeld(), place)
        RoomBanner.OnHoldForPhoneCall -> BannerBlock(BannerKind.Warning, Words.voiceRoomOnHoldDuringYourPhone(), place, second = Words.voiceRoomNothingYouSayIsSent())
    }
}

/** The call is over for this phone: why, and what can be done. Nobody of the room is shown any more. */
@Composable
private fun ColumnScope.Ended(end: RoomEnd, state: RoomState, send: (RoomAction) -> Unit) {
    val room = isolated(state.room)
    val (title, text) = when (end) {
        RoomEnd.Lost -> Words.jTheConnectionWasLost() to Words.voiceRoomThisPhoneIsNoLonger(room)
        // For a reason the engine does not give: a title that claims none.
        RoomEnd.Over -> Words.voiceRoomThisCallHasEnded() to Words.voiceRoomThisPhoneIsNoLonger(room)
        RoomEnd.Closed -> Words.voiceRoomThisCallHasEnded() to Words.voiceRoomRoomWasClosedForEveryone(room)
        is RoomEnd.TakenOver -> Words.afkTakenOver() to Words.voiceRoomThisPhoneLeftRoomYou(room, isolated(end.device))
        RoomEnd.Disconnected -> Words.voiceModDisconnected() to Words.removedNotice(room)
        RoomEnd.Removed -> Words.removedNotice(isolated(state.server)) to Words.voiceRoomTheCallEndedForYou()
    }
    Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(Sizes.marginRow), Arrangement.Center, Alignment.CenterHorizontally) {
        Box(Modifier.size(Sizes.roomAvatar7To12).border(1.dp, Dilla.colors.controlEdge, CircleShape), Alignment.Center) { Sign(Icons.callEnd, Sizes.headerIcon, Dilla.colors.textQuiet) }
        Column(Modifier.padding(top = Sizes.marginRow).semantics(mergeDescendants = true) { heading() }, Arrangement.spacedBy(Sizes.chipGap), Alignment.CenterHorizontally) {
            DillaText(title, Type.large, color = Colors.text, align = TextAlign.Center)
            DillaText(text, Type.`interface`, color = Dilla.colors.textQuiet, align = TextAlign.Center)
        }
    }
    Column(Modifier.navigationBarsPadding().padding(horizontal = Sizes.marginRow).padding(bottom = Sizes.marginRow), Arrangement.spacedBy(Sizes.chipGap)) {
        when (end) {
            RoomEnd.Lost -> DillaButton(Words.voiceRoomRejoinRoom(room), { send(RoomAction.Rejoin) })
            is RoomEnd.TakenOver -> DillaButton(Words.voiceRoomMoveItBackToThis(), { send(RoomAction.MoveBack) })
            else -> Unit
        }
        DillaButton(if (end == RoomEnd.Removed) Words.shellBannerDismiss() else Words.shellLightboxClose(), { send(RoomAction.Close) }, kind = ButtonKind.Secondary)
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
