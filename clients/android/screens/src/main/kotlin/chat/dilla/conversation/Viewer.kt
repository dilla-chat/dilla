package chat.dilla.conversation

import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChanged
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.toSize
import chat.dilla.components.EdgeButton
import chat.dilla.components.MediaPicture
import chat.dilla.components.PageOver
import chat.dilla.components.Sign
import chat.dilla.components.SignButton
import chat.dilla.components.Spinner
import chat.dilla.components.Toast
import chat.dilla.components.ToastButton
import chat.dilla.components.ToastHost
import chat.dilla.components.ToastLine
import chat.dilla.components.Touch
import chat.dilla.components.WordButton
import chat.dilla.components.isLowWindow
import chat.dilla.components.isOn
import chat.dilla.components.lineAbove
import chat.dilla.components.play
import chat.dilla.components.safeName
import chat.dilla.components.tap
import chat.dilla.components.unspoken
import chat.dilla.components.words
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
import chat.dilla.model.FileCard
import chat.dilla.model.MediaKind
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageActionKind
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageRow
import chat.dilla.model.PictureState
import kotlinx.coroutines.flow.drop

/** What of a message can be seen large: its pictures, and the videos that play here. Of somebody who is blocked nothing, until it is asked for. */
internal val MessageRow.shownLarge: List<FileCard> get() = if ((body as? MessageBody.Blocked)?.shown == null && body is MessageBody.Blocked) emptyList() else files.filter { it is FileCard.Picture || (it as? FileCard.File)?.media?.kind == MediaKind.Video }

/** A picture or a video on a page of its own, and beside it the others of its message. With none left it closes itself. [place]: where it was written, or null between two. */
@Composable
fun Viewer(message: MessageRow, state: ConversationSheet.Viewer, place: String?, act: (MessageAction) -> Unit, onView: (String) -> Unit, onSettings: () -> Unit, onClose: () -> Unit) {
    val files = message.shownLarge
    val at = files.indexOfFirst { it.id == state.file }.coerceAtLeast(0)
    val file = files.getOrNull(at)
    if (file == null) {
        LaunchedEffect(Unit) { onClose() }
        return
    }
    val pulled = remember { Pulled() }
    val zoom = remember(file.id) { Zoom() }
    val count = Words.d5NOfTotal(at + 1, files.size)
    val about = listOfNotNull(state.time, place).joinToString(" · ")
    val name = if (file is FileCard.File) "${safeName(file.name)}, $count" else Words.d5PictureNOfTotalFrom(at + 1, files.size, isolated(message.author.name))
    val isLow = isLowWindow()
    PageOver(name, onClose, { Colors.viewer.copy(alpha = 1f - pulled.part / 2) }) {
        Column(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing)) {
            Row(Modifier.fillMaxWidth().heightIn(min = if (isLow) Sizes.touchTarget else Sizes.viewerBar).padding(horizontal = Sizes.headerPadding), verticalAlignment = Alignment.CenterVertically) {
                SignButton(Words.shellLightboxClose(), onClose) { Sign(Icons.close, Sizes.headerIcon, Colors.text) }
                // The picture says it for a reader.
                DillaText(if (files.size > 1) count else "", Type.interfaceLarge, Modifier.weight(1f).unspoken(), Colors.text, TextAlign.Center)
                Spacer(Modifier.size(Sizes.touchTarget))
            }
            val pictures: @Composable (Modifier) -> Unit = { place -> Box(place) { Pictures(files, at, zoom, pulled, "$name · $about", act, onView, onClose); SaveLine(state, onSettings, Modifier.align(Alignment.BottomCenter)) } }
            val buttons: @Composable (Modifier) -> Unit = { each ->
                ViewerButton(Words.settingsEditingSave(), Icons.save, each) { act(MessageAction.SaveFile(file.id)) }
                ViewerButton(Words.d5Share(), Icons.share, each) { act(MessageAction.ShareFile(file.id)) }
                // It is the message that is reported, and nobody reports their own.
                if (MessageActionKind.Report in message.actions) ViewerButton(Words.d5Report(), Icons.report, each) { act(MessageAction.Do(MessageActionKind.Report)) }
            }
            if (isLow) Row(Modifier.weight(1f)) {
                Column(Modifier.weight(1f)) {
                    pictures(Modifier.weight(1f).fillMaxWidth())
                    Caption(message.author.name, about, file, act)
                }
                BoxWithConstraints(Modifier.width(Sizes.dockDiscWidth + Sizes.marginRow * 2)) {
                    Column(Modifier.fillMaxHeight().verticalScroll(rememberScrollState()).heightIn(min = maxHeight), Arrangement.Center) { buttons(Modifier.fillMaxWidth()) }
                }
            } else {
                pictures(Modifier.weight(1f).fillMaxWidth())
                Caption(message.author.name, about, file, act)
                Row(Modifier.fillMaxWidth().lineAbove(Dilla.colors.hairline).padding(horizontal = Sizes.sheetRowPadding)) { buttons(Modifier.weight(1f)) }
            }
        }
    }
}

/** Who sent it, when and where. A video has its button here. */
@Composable
private fun Caption(author: String, about: String, file: FileCard, act: (MessageAction) -> Unit) = Row(Modifier.fillMaxWidth().padding(start = Sizes.marginRow, end = Sizes.marginRow, bottom = Sizes.emojiTabGap), Arrangement.spacedBy(Sizes.rowGap), Alignment.CenterVertically) {
    val name = isolated(author)
    DillaText("$name · $about", Type.`interface`, Modifier.weight(1f).unspoken(), Dilla.colors.textQuiet, shorten = Shortening.About, marks = { drawn -> listOf(AnnotatedString.Range(SpanStyle(Colors.text, fontWeight = FontWeight.SemiBold), 0, name.length.coerceAtMost(drawn.length))) })
    val media = (file as? FileCard.File)?.media
    if (media != null) SignButton(file.play(media), { act(media.tap(file.id)) }) { Sign(if (media.step.isOn) Icons.pause else Icons.play, Sizes.headerIcon, Colors.text) }
}

@Composable
private fun ViewerButton(word: String, icon: Int, modifier: Modifier, onClick: () -> Unit) = Column(
    modifier.heightIn(min = Sizes.viewerButton).clickable(null, Touch.raised(Sizes.radiusButton), role = Role.Button, onClick = onClick).padding(vertical = Sizes.rowPreviewGap), Arrangement.spacedBy(Sizes.chipGap, Alignment.CenterVertically), Alignment.CenterHorizontally,
) {
    Sign(icon, Sizes.dockIcon, Colors.text)
    DillaText(word, Type.extraSmall, color = Colors.text, align = TextAlign.Center)
}

/** What became of saving. That it is blocked stays, as only the person can change it; the rest goes by itself. */
@Composable
private fun SaveLine(state: ConversationSheet.Viewer, onSettings: () -> Unit, modifier: Modifier) = Column(modifier.verticalScroll(rememberScrollState())) {
    var isSeen by remember(state.save, state.file) { mutableStateOf(false) }
    if (state.save == SaveResult.Blocked) ToastLine(Toast(state.file, Words.aSavingToPhotosIsBlocked(), isWarning = true, ToastButton(Words.settingsTitle(), onSettings)), Modifier.padding(Sizes.marginBanner).fillMaxWidth())
    val words = when (state.save) { SaveResult.Saved -> Words.d5SavedToYourPhotos(); SaveResult.Failed -> Words.d5ThisCouldNotBeSaved(); SaveResult.Blocked, null -> null }
    ToastHost(if (words == null || isSeen) null else Toast(words, words, isWarning = state.save == SaveResult.Failed), { isSeen = true })
}

/** How far a finger has pulled the picture down, and how much of the way to closing it that is. */
private class Pulled {
    var by by mutableFloatStateOf(0f)
    var way = 1f
    val part get() = (by / way).coerceIn(0f, 1f)
}

/** How large a picture is drawn and where. It never leaves the page further than its own edge. */
private class Zoom {
    var scale by mutableFloatStateOf(1f)
        private set
    var shift by mutableStateOf(Offset.Zero)
        private set
    var room = Size.Zero
    val isLarge get() = scale > 1f

    /** [around] stays where it is, from the middle of the page. */
    fun to(wanted: Float, around: Offset = Offset.Zero, moved: Offset = Offset.Zero) {
        val next = wanted.coerceIn(1f, LARGEST)
        val (x, y) = (shift - around) * (next / scale) + around + moved
        val (most, mostDown) = Offset(room.width, room.height) * ((next - 1f) / 2)
        shift = Offset(x.coerceIn(-most, most), y.coerceIn(-mostDown, mostDown))
        scale = next
    }
}
private const val LARGEST = 5f
private const val STEP = 1.5f

@Composable
private fun Pictures(files: List<FileCard>, at: Int, zoom: Zoom, pulled: Pulled, spoken: String, act: (MessageAction) -> Unit, onView: (String) -> Unit, onClose: () -> Unit) {
    val pager = rememberPagerState(at) { files.size }
    val now by rememberUpdatedState(files)
    val view by rememberUpdatedState(onView)
    val close by rememberUpdatedState(onClose)
    val still = Dilla.look.reducedMotion
    LaunchedEffect(at) { if (pager.settledPage != at) { if (still) pager.scrollToPage(at) else pager.animateScrollToPage(at) } }
    LaunchedEffect(pager) { snapshotFlow { pager.settledPage }.drop(1).collect { page -> now.getOrNull(page)?.let { view(it.id) } } }
    pulled.way = with(LocalDensity.current) { Sizes.viewerSwipeAway.toPx() }
    val turns = listOfNotNull(files.getOrNull(at + 1)?.let { Words.s413Next() to it }, files.getOrNull(at - 1)?.let { Words.s413Previous() to it }).map { (word, to) -> CustomAccessibilityAction(word) { onView(to.id); true } }
    val sizes = listOfNotNull(
        CustomAccessibilityAction(Words.s413ZoomIn()) { zoom.to(zoom.scale * STEP); true },
        if (zoom.isLarge) CustomAccessibilityAction(Words.s413ZoomOut()) { zoom.to(zoom.scale / STEP); true } else null,
        if (zoom.isLarge) CustomAccessibilityAction(Words.s413Fit()) { zoom.to(1f); true } else null,
    )
    val asks = (files[at] as? FileCard.Picture)?.state?.asks == true
    Box(
        // One stop for the page, whatever lies beside this one. What still has to be asked for has a button instead.
        Modifier.fillMaxSize().clipToBounds().then(if (asks) Modifier else Modifier.clearAndSetSemantics { spokenName = spoken; role = Role.Image; customActions = turns + sizes })
            .draggable(rememberDraggableState { pulled.by = (pulled.by + it).coerceAtLeast(0f) }, Orientation.Vertical, onDragStopped = { speed -> if (pulled.by > pulled.way || speed > pulled.way * FAST) close(); pulled.by = 0f }),
    ) {
        HorizontalPager(pager, Modifier.fillMaxSize(), key = { now.getOrNull(it)?.id ?: it }) { page ->
            val file = files.getOrNull(page) ?: return@HorizontalPager
            val isHere = page == at
            Box(
                Modifier.fillMaxSize().onSizeChanged { if (isHere) zoom.room = it.toSize() }.then(if (isHere) Modifier.pinched(zoom) else Modifier)
                    .graphicsLayer { if (isHere) { scaleX = zoom.scale; scaleY = zoom.scale; translationX = zoom.shift.x; translationY = zoom.shift.y + pulled.by } },
                Alignment.Center,
            ) {
                when (file) {
                    is FileCard.Picture -> when (val step = file.state) {
                        PictureState.Ready -> Dilla.pictures.Picture(file.picture, Modifier.matchParentSize(), whole = true)
                        PictureState.Loading -> Spinner()
                        // The stop that says so has the way to the others, as a picture has.
                        is PictureState.Failed -> Column(Modifier.padding(horizontal = Sizes.emptyPadding), Arrangement.spacedBy(Sizes.marginRow), Alignment.CenterHorizontally) {
                            val words = step.words().orEmpty()
                            DillaText(words, Type.body, Modifier.semantics { spokenName = "$spoken · $words"; customActions = turns }, Colors.text, TextAlign.Center)
                            EdgeButton(Words.j1TryAgain(), { act(MessageAction.LoadPicture(file.id)) })
                        }
                        is PictureState.Waits, PictureState.NotSaved -> step.words()?.let { words -> WordButton(words, { act(MessageAction.LoadPicture(file.id)) }, Modifier.semantics { customActions = turns }, name = "$spoken · $words") }
                    }
                    is FileCard.File -> MediaPicture(file, whole = true)
                    is FileCard.Upload -> Unit
                }
            }
        }
    }
}
private val PictureState.asks get() = this is PictureState.Waits || this == PictureState.NotSaved || this is PictureState.Failed
/** So many times the way to closing in a second is a throw. */
private const val FAST = 8f

/** Two fingers make it larger, and one moves it once it is. Until then one finger is for the page, and after that the page gets none of it: it neither turns nor closes. */
private fun Modifier.pinched(zoom: Zoom): Modifier = pointerInput(zoom) {
    awaitEachGesture {
        awaitFirstDown(requireUnconsumed = false)
        do {
            val event = awaitPointerEvent()
            val fingers = event.changes.count { it.pressed }
            if (fingers > 1 || zoom.isLarge) {
                val middle = event.calculateCentroid(useCurrent = false)
                if (middle != Offset.Unspecified) zoom.to(zoom.scale * event.calculateZoom(), middle - Offset(size.width / 2f, size.height / 2f), event.calculatePan())
                event.changes.forEach { if (it.positionChanged()) it.consume() }
            }
        } while (fingers > 0)
    }
}
