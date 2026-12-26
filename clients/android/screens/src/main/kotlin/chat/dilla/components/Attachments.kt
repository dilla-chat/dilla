package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.at
import chat.dilla.design.spokenName
import chat.dilla.design.isolated
import chat.dilla.design.safeName
import chat.dilla.model.FileCard
import chat.dilla.model.FileState
import chat.dilla.model.LinkPreview
import chat.dilla.model.MessageAction
import chat.dilla.model.PictureState
import chat.dilla.model.UploadStep
import java.io.File
import kotlin.math.min

/** The pictures of a message side by side, then its files. */
@Composable
fun Attachments(files: List<FileCard>, onAction: (MessageAction) -> Unit, modifier: Modifier = Modifier) = Column(modifier.fillMaxWidth(), Arrangement.spacedBy(Sizes.attachmentGap)) {
    val pictures = files.filterIsInstance<FileCard.Picture>()
    if (pictures.isNotEmpty()) PictureGrid(pictures, onAction)
    for (file in files) when (file) {
        is FileCard.Picture -> Unit
        is FileCard.File -> FileRow(file) { onAction(MessageAction.SaveFile(file.id)) }
        is FileCard.Upload -> UploadRow(file, { onAction(MessageAction.RetryFile(file.id)) }, { onAction(MessageAction.RemoveFile(file.id)) })
    }
}

/** Two in a row and four at most: the last says how many more there are. */
@Composable
private fun PictureGrid(pictures: List<FileCard.Picture>, onAction: (MessageAction) -> Unit) = Column(verticalArrangement = Arrangement.spacedBy(Sizes.pictureGridGap)) {
    val more = pictures.size - MOST_TILES
    for ((row, side) in pictures.take(MOST_TILES).chunked(2).withIndex()) Row(Modifier.height(IntrinsicSize.Max), Arrangement.spacedBy(Sizes.pictureGridGap)) {
        for ((at, picture) in side.withIndex()) {
            val number = row * 2 + at + 1
            PictureTile(picture, Words.s413PictureNOfTotal(number, pictures.size), if (number == MOST_TILES) more else 0, Modifier.weight(1f).fillMaxHeight(), onAction)
        }
    }
}
private const val MOST_TILES = 4

@Composable
private fun PictureTile(tile: FileCard.Picture, called: String, more: Int, modifier: Modifier, onAction: (MessageAction) -> Unit) {
    val state = tile.state
    val asks = when (state) { PictureState.Ready, PictureState.Loading -> null; is PictureState.Waits -> Words.d5SizeTapToLoad(state.size); PictureState.NotSaved -> Words.s47NotSavedTapToLoad() }
    val name = listOfNotNull(called, asks, Words.d4NMore(more).takeIf { more > 0 }).joinToString(" · ")
    Box(
        modifier.heightIn(min = Sizes.pictureTile).clip(RoundedCornerShape(Sizes.radiusButton)).background(Colors.surfaceHigh)
            .clickable(null, Touch.raised(Sizes.radiusButton), role = Role.Button) { onAction(if (asks == null) MessageAction.OpenPicture(tile.id) else MessageAction.LoadPicture(tile.id)) }.semantics { spokenName = name },
        Alignment.Center,
    ) {
        if (state == PictureState.Ready) Dilla.pictures.Picture(tile.picture, Modifier.matchParentSize())
        if (more > 0) {
            Box(Modifier.matchParentSize().background(Dilla.colors.chipOnPicture))
            DillaText(Words.d4N(more), Type.medium.copy(weight = Type.body.weight), Modifier.unspoken(), Colors.text)
        } else if (state == PictureState.Loading) Spinner()
        else if (asks != null) DillaText(asks, Type.extraSmall, Modifier.padding(Sizes.chipGap).unspoken(), Colors.textStrong, TextAlign.Center)
    }
}

@Composable
private fun safeName(name: String) = safeName(name, Words.shellAttachmentUnnamed())

/** A sign, two lines, and what can be done with it at the right, or with large text below. */
@Composable
private fun CardRow(modifier: Modifier, file: String, about: String, aboutColor: Color, buttons: (@Composable () -> Unit)?) {
    val large = Dilla.look.stacks
    val shape = RoundedCornerShape(Sizes.radiusCard)
    Column(modifier.fillMaxWidth().background(Colors.surface, shape).border(1.dp, Dilla.colors.cardEdge, shape).padding(start = Sizes.fileCardGap, end = Sizes.fileCardGap - Sizes.chipGap)) {
        Row(Modifier.heightIn(min = Sizes.fileCard), Arrangement.spacedBy(Sizes.fileCardGap), Alignment.CenterVertically) {
            Row(Modifier.weight(1f).padding(vertical = Sizes.chipGap).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(Sizes.fileCardGap), Alignment.CenterVertically) {
                Sign(Icons.file, Sizes.headerIcon, Colors.textStrong)
                Column(Modifier.weight(1f), Arrangement.spacedBy(Sizes.textGapSmall)) {
                    DillaText(isolated(file), Type.interfaceLarge, color = Colors.text, shorten = Shortening.File, maxLines = 1)
                    DillaText(about, Type.extraSmall, color = aboutColor)
                }
            }
            if (!large) buttons?.let { Row(verticalAlignment = Alignment.CenterVertically) { it() } }
        }
        if (large && buttons != null) FlowRow(Modifier.padding(start = Sizes.headerIcon + Sizes.fileCardGap - Sizes.toastButtonPadding)) { buttons() }
    }
}

@Composable
private fun FileRow(file: FileCard.File, onSave: () -> Unit) {
    val about = when (file.state) {
        FileState.Ready -> file.about
        FileState.CannotPlay -> Words.mediaError()
        FileState.TooLarge -> "${file.about} · ${Words.shellAttachmentTooLarge()}"
        FileState.Gone -> Words.historyAttachmentExpired()
    }
    CardRow(Modifier, safeName(file.name), about, Dilla.colors.textQuiet, if (file.state == FileState.Gone) null else ({ WordButton(Words.settingsEditingSave(), onSave) }))
}

/** What the state of a file on its way out is called, and whether it is a fault. */
@Composable
private fun UploadStep.words(): Pair<String, Boolean> = when (this) {
    is UploadStep.Uploading -> Words.shellTrayUploading() to false
    UploadStep.Paused -> Words.ePaused() to false
    UploadStep.Waiting -> Words.eWaitingForTheConnection() to false
    is UploadStep.Failed -> Words.shellTrayFailed(code) to true
    UploadStep.TooLarge -> Words.shellTrayOverLimit() to true
    is UploadStep.Ready -> Words.dEASizeReadyToSend(size) to false
}
/** How much of the line along its lower edge is filled. */
private val UploadStep.part: Float get() = when (this) { is UploadStep.Uploading -> part; is UploadStep.Failed -> 1f; else -> 0f }
private fun Modifier.progress(step: UploadStep): Modifier = drawWithContent {
    drawContent()
    val high = Sizes.previewEdge.toPx()
    drawRect(if (step is UploadStep.Failed) Colors.danger else Colors.accent, Offset(0f, size.height - high), Size(size.width * step.part, high))
}

@Composable
private fun UploadRow(file: FileCard.Upload, onRetry: () -> Unit, onRemove: () -> Unit) {
    val (words, isWrong) = file.step.words()
    val name = safeName(file.name)
    CardRow(Modifier.clip(RoundedCornerShape(Sizes.radiusCard)).progress(file.step), name, words, if (isWrong) Colors.danger else Dilla.colors.textQuiet) {
        if (file.step is UploadStep.Failed) WordButton(Words.shellMessageRetry(), onRetry)
        SignButton(Words.shellTrayRemove(name), onRemove) { Sign(Icons.close, Sizes.rowIcon, Colors.textStrong) }
    }
}

/** What goes out with the next message, above the field. */
@Composable
internal fun Tray(files: List<FileCard>, onRetry: (String) -> Unit, onRemove: (String) -> Unit, modifier: Modifier = Modifier) {
    val uploads = files.filterIsInstance<FileCard.Upload>()
    val shape = RoundedCornerShape(Sizes.radiusCard)
    Column(modifier) {
        if (uploads.any { it.step is UploadStep.Uploading || it.step == UploadStep.Paused || it.step == UploadStep.Waiting })
            DillaText(Words.shellTrayNotReady(), Type.extraSmall, Modifier.padding(start = Sizes.fieldGap, bottom = Sizes.chipGap).semantics { liveRegion = LiveRegionMode.Polite }, Dilla.colors.textQuiet)
        Column(Modifier.fillMaxWidth().background(Colors.surface, shape).border(1.dp, Dilla.colors.cardEdge, shape).padding(Sizes.chipPadding), Arrangement.spacedBy(Sizes.fieldGap)) {
            if (Dilla.look.stacks) for (file in uploads) UploadRow(file, { onRetry(file.id) }, { onRemove(file.id) })
            else Row(Modifier.horizontalScroll(rememberScrollState()), Arrangement.spacedBy(Sizes.chipPadding)) { for (file in uploads) TrayTile(file, { onRetry(file.id) }, { onRemove(file.id) }) }
            if (uploads.any { it.picture != null }) DillaText(Words.dEAThePlaceItWasTaken(), Type.extraSmall, color = Dilla.colors.textQuiet)
        }
    }
}

@Composable
private fun TrayTile(file: FileCard.Upload, onRetry: () -> Unit, onRemove: () -> Unit) {
    val (words, isWrong) = file.step.words()
    val name = safeName(file.name)
    Column(Modifier.width(Sizes.pictureTile).semantics { isTraversalGroup = true }) {
        Box(Modifier.fillMaxWidth().height(Sizes.pictureTile * TILE).clip(RoundedCornerShape(Sizes.radiusButton)).background(Colors.surfaceHigh).progress(file.step), Alignment.Center) {
            if (file.picture != null) Dilla.pictures.Picture(file.picture, Modifier.matchParentSize()) else Sign(Icons.file, Sizes.headerIcon, Colors.textStrong)
            SignButton(Words.shellTrayRemove(name), onRemove, Modifier.align(Alignment.TopEnd)) {
                Box(Modifier.size(Sizes.floatingPictureClose).background(Dilla.colors.chipOnPicture, CircleShape), Alignment.Center) { Sign(Icons.close, Sizes.categoryIcon, Colors.text) }
            }
        }
        Column(Modifier.padding(top = Sizes.rowPreviewGap).semantics(mergeDescendants = true) { traversalIndex = -1f }) {
            DillaText(isolated(name), Type.extraSmall, color = Colors.textStrong, shorten = Shortening.File, maxLines = 1)
            DillaText(words, Type.extraSmall, color = if (isWrong) Colors.danger else Dilla.colors.textQuiet)
        }
        if (file.step is UploadStep.Failed) WordButton(Words.shellMessageRetry(), onRetry, Modifier.offset(x = -Sizes.toastButtonPadding), Type.extraSmall)
    }
}
/** As high as three quarters of its width, as drawn. */
private const val TILE = 0.75f

/** What a link leads to, as its page tells it. */
@Composable
fun PreviewCard(preview: LinkPreview, onOpen: () -> Unit, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(topEnd = Sizes.radiusButton, bottomEnd = Sizes.radiusButton)
    val edge = Dilla.colors.decoration
    Row(
        modifier.fillMaxWidth().clip(shape).background(Colors.surface).drawWithContent { drawContent(); drawRect(edge, size = Size(Sizes.previewEdge.toPx(), size.height)) }.clickable(null, Touch.raised(Sizes.radiusButton), role = Role.Button, onClick = onOpen)
            .padding(start = Sizes.previewEdge + Sizes.fileCardGap, top = Sizes.previewPaddingVertical, end = Sizes.fileCardGap, bottom = Sizes.previewPaddingVertical),
        Arrangement.spacedBy(Sizes.fileCardGap),
    ) {
        Column(Modifier.weight(1f), Arrangement.spacedBy(Sizes.textGapSmall)) {
            DillaText(preview.link.host, Type.extraSmall, color = Dilla.colors.textQuiet)
            DillaText(preview.title, Type.body.copy(weight = SEMI_BOLD), color = Dilla.colors.accentSign, shorten = Shortening.Preview)
            if (preview.text != null) DillaText(preview.text, Type.`interface`, color = Colors.textStrong, shorten = Shortening.Preview, maxLines = 1)
        }
        // With large text the words need the room.
        if (preview.picture != null && !Dilla.look.stacks) Box(Modifier.size(Sizes.previewPicture).clip(RoundedCornerShape(Sizes.radiusButton))) { Dilla.pictures.Picture(preview.picture, Modifier.fillMaxSize()) }
    }
}

/** Where photos and files come from. Each opens the phone's own picker. */
enum class AttachFrom { Photos, Camera, Files }
@Composable
fun AttachSheet(onPick: (AttachFrom) -> Unit, onClose: () -> Unit) = ActionSheet(
    Words.dEAAttachUpTo1025(),
    listOf(
        SheetAction(Words.dEAPhotos(), second = Words.dEAPickFromYourLibraryDilla(), leadsOn = true) { onPick(AttachFrom.Photos) },
        SheetAction(Words.callStageBarCamera(), second = Words.dEATakeAPhotoNow(), leadsOn = true) { onPick(AttachFrom.Camera) },
        SheetAction(Words.dEAFiles(), second = Words.dEAAnyFileOnThisPhone(), leadsOn = true) { onPick(AttachFrom.Files) },
    ),
    onClose, SheetTitle.Label,
)
