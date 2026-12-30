package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredWidthIn
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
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
import chat.dilla.design.isolated
import chat.dilla.design.safeName
import chat.dilla.design.spokenName
import chat.dilla.model.FileCard
import chat.dilla.model.FileState
import chat.dilla.model.LinkPreview
import chat.dilla.model.Media
import chat.dilla.model.MediaKind
import chat.dilla.model.MediaStep
import chat.dilla.model.MessageAction
import chat.dilla.model.PictureRef
import chat.dilla.model.PictureState
import chat.dilla.model.UploadKind
import chat.dilla.model.UploadStep
import java.io.File
import kotlin.math.min

/** The pictures of a message side by side, then its files. [silent]: in a message, whose one stop says them and has their taps among its actions. */
@Composable
fun Attachments(files: List<FileCard>, onAction: (MessageAction) -> Unit, modifier: Modifier = Modifier, silent: Boolean = false) = Column(modifier.fillMaxWidth(), Arrangement.spacedBy(Sizes.attachmentGap)) {
    val tiles = files.tiles()
    // Two in a row.
    if (tiles.isNotEmpty()) Column(verticalArrangement = Arrangement.spacedBy(Sizes.pictureGridGap)) {
        for (side in tiles.chunked(2)) Row(Modifier.height(IntrinsicSize.Max), Arrangement.spacedBy(Sizes.pictureGridGap)) {
            for (tile in side) PictureTile(tile, silent, Modifier.weight(1f).fillMaxHeight()) { onAction(tile.tap) }
        }
    }
    for (file in files) when (file) {
        is FileCard.Picture -> Unit
        is FileCard.File -> {
            if (file.media?.kind == MediaKind.Video) VideoTile(file, silent) { onAction(MessageAction.OpenPicture(file.id)) }
            FileRow(file, silent, onAction)
        }
        is FileCard.Upload -> UploadRow(file, silent, { onAction(MessageAction.RetryFile(file.id)) }, { onAction(MessageAction.RemoveFile(file.id)) })
    }
}

/** What a reader hears of the files of a message, in the order in which they are drawn. */
@Composable
internal fun List<FileCard>.spoken(): List<String> = tiles().map { it.spoken() } + mapNotNull { file ->
    when (file) { is FileCard.Picture -> null; is FileCard.File -> "${safeName(file.name)} · ${file.about()}"; is FileCard.Upload -> "${safeName(file.name)} · ${file.step.words().first}" }
}
/** What can be pressed there. A button that stands beside a name is called with it. */
@Composable
internal fun List<FileCard>.parts(): List<Part> = tiles().map { Part(it.spoken(), it.tap) } + flatMap { file ->
    when (file) {
        is FileCard.Picture -> emptyList()
        is FileCard.File -> if (file.state == FileState.Gone) emptyList() else listOfNotNull(
            file.media?.let { Part(Words.shellAttachmentOpen(safeName(file.name)), MessageAction.OpenPicture(file.id)) }.takeIf { file.media?.kind == MediaKind.Video },
            file.media?.let { Part(file.play(it), it.tap(file.id)) }, Part(file.save(), MessageAction.SaveFile(file.id)),
        )
        is FileCard.Upload -> listOfNotNull(Part(file.retry(), MessageAction.RetryFile(file.id)).takeIf { file.step is UploadStep.Failed }, Part(Words.shellTrayRemove(safeName(file.name)), MessageAction.RemoveFile(file.id)))
    }
}
@Composable
private fun FileCard.File.save() = "${safeName(name)} · ${Words.settingsEditingSave()}"
@Composable
internal fun FileCard.File.play(media: Media) = "${safeName(name)} · ${if (media.step.isOn) Words.mediaControlPause() else Words.mediaControlPlay()}"
internal val MediaStep.isOn get() = this is MediaStep.Playing || this == MediaStep.Loading
internal fun Media.tap(file: String): MessageAction = if (step.isOn) MessageAction.Pause(file) else MessageAction.Play(file)
@Composable
private fun FileCard.Upload.retry() = "${safeName(name)} · ${Words.commandsRetry()}"

/** A picture among [all] of its message: the last that is drawn says how many [more] there are. */
private class Tile(val picture: FileCard.Picture, val number: Int, val all: Int, val more: Int) {
    val asks = picture.state is PictureState.Waits || picture.state == PictureState.NotSaved || picture.state is PictureState.Failed
    val tap = if (asks) MessageAction.LoadPicture(picture.id) else MessageAction.OpenPicture(picture.id)
}
private fun List<FileCard>.tiles(): List<Tile> {
    val pictures = filterIsInstance<FileCard.Picture>()
    val shown = pictures.take(Sizes.picturesShown)
    return shown.mapIndexed { at, picture -> Tile(picture, at + 1, pictures.size, if (at == shown.lastIndex) pictures.size - shown.size else 0) }
}
@Composable
internal fun PictureState.words(): String? = when (this) { PictureState.Ready -> null; PictureState.Loading -> Words.mediaLoading(); is PictureState.Waits -> Words.d5SizeTapToLoad(size); PictureState.NotSaved -> Words.s47NotSavedTapToLoad(); is PictureState.Failed -> didNotWork(code, unknown = Words.s48Failed()) { Words.shellAttachmentFailed(it) } }
@Composable
private fun Tile.spoken(): String = listOfNotNull(Words.s413PictureNOfTotal(number, all), picture.state.words(), Words.d4NMore(more).takeIf { more > 0 }).joinToString(" · ")

@Composable
private fun PictureTile(tile: Tile, silent: Boolean, modifier: Modifier, onTap: () -> Unit) {
    val name = tile.spoken()
    val words = tile.picture.state.words()
    Box(
        modifier.heightIn(min = Sizes.pictureTile).clip(RoundedCornerShape(Sizes.radiusButton)).background(Colors.surfaceHigh).clickable(null, Touch.raised(Sizes.radiusButton), role = Role.Button, onClick = onTap).semantics { spokenName = name }.silentIf(silent),
        Alignment.Center,
    ) {
        if (tile.picture.state == PictureState.Ready) Dilla.pictures.Picture(tile.picture.picture, Modifier.matchParentSize(), whole = false)
        if (tile.more > 0) {
            Box(Modifier.matchParentSize().background(Dilla.colors.chipOnPicture))
            DillaText(Words.d4N(tile.more), Type.medium.copy(weight = Type.body.weight), Modifier.unspoken(), Colors.text)
        } else if (tile.picture.state == PictureState.Loading) Spinner()
        else if (words != null) DillaText(words, Type.extraSmall, Modifier.padding(Sizes.chipGap).unspoken(), Colors.textStrong, TextAlign.Center)
    }
}

@Composable
internal fun safeName(name: String) = safeName(name, Words.shellAttachmentUnnamed())

/** A sign, two lines, and what can be done with it at the right, or with large text below. */
@Composable
private fun CardRow(modifier: Modifier, file: String, about: String, aboutColor: Color, silent: Boolean, picture: PictureRef? = null, spoken: String? = null, sign: Int = Icons.file, isLoading: Boolean = false, press: Modifier = Modifier, buttons: (@Composable () -> Unit)?) {
    val large = Dilla.look.stacks
    val shape = RoundedCornerShape(Sizes.radiusCard)
    Column(modifier.fillMaxWidth().background(Colors.surface, shape).border(1.dp, Dilla.colors.cardEdge, shape).padding(start = Sizes.fileCardGap, end = Sizes.fileCardGap - Sizes.chipGap)) {
        Row(Modifier.heightIn(min = Sizes.fileCard), Arrangement.spacedBy(Sizes.fileCardGap), Alignment.CenterVertically) {
            Row(Modifier.weight(1f).then(press).padding(vertical = Sizes.chipGap).then(if (spoken == null) Modifier.semantics(mergeDescendants = true) {} else Modifier.clearAndSetSemantics { spokenName = spoken }).silentIf(silent), Arrangement.spacedBy(Sizes.fileCardGap), Alignment.CenterVertically) {
                if (isLoading) Box(Modifier.size(Sizes.headerIcon), Alignment.Center) { Spinner() }
                else if (picture == null) Sign(sign, Sizes.headerIcon, Colors.textStrong)
                else Dilla.pictures.Picture(picture, Modifier.size(Sizes.trayThumbnail).clip(RoundedCornerShape(Sizes.radiusRow)), whole = false)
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
private fun FileCard.File.about(): String = when (state) {
    FileState.Ready -> about
    FileState.CannotPlay -> Words.mediaError()
    FileState.TooLarge -> "$about · ${Words.shellAttachmentTooLarge()}"
    FileState.Gone -> Words.historyAttachmentExpired()
}
@Composable
private fun FileRow(file: FileCard.File, silent: Boolean, onAction: (MessageAction) -> Unit) {
    val media = file.media
    // The sign and the name are one button: what plays has no other.
    val name = media?.let { file.play(it) }
    val press = if (media == null || name == null) Modifier else Modifier.clickable(null, Touch.raised(Sizes.radiusRow), role = Role.Button) { onAction(media.tap(file.id)) }.semantics { spokenName = name }
    CardRow(
        if (media == null) Modifier else Modifier.clip(RoundedCornerShape(Sizes.radiusCard)).progress(media.step.part, Colors.accent), safeName(file.name), listOfNotNull(media?.step?.at, file.about()).joinToString(" / "), Dilla.colors.textQuiet, silent,
        sign = if (file.state != FileState.Ready) Icons.report else if (media == null) Icons.file else if (media.step.isOn) Icons.pause else Icons.play, isLoading = media?.step == MediaStep.Loading, press = press,
        buttons = if (file.state == FileState.Gone) null else ({ WordButton(Words.settingsEditingSave(), { onAction(MessageAction.SaveFile(file.id)) }, Modifier.saidBy(file.save(), silent)) }),
    )
}
private val MediaStep.at: String? get() = when (this) { is MediaStep.Playing -> at; is MediaStep.Paused -> at; MediaStep.Stopped, MediaStep.Loading -> null }
private val MediaStep.part: Float get() = when (this) { is MediaStep.Playing -> part; is MediaStep.Paused -> part; MediaStep.Stopped, MediaStep.Loading -> 0f }

/** What a video shows, over its row. A tap opens it large; the row plays it here. */
@Composable
private fun VideoTile(file: FileCard.File, silent: Boolean, onOpen: () -> Unit) {
    val name = Words.shellAttachmentOpen(safeName(file.name))
    Box(
        Modifier.fillMaxWidth().aspectRatio(VIDEO).clip(RoundedCornerShape(Sizes.radiusButton)).background(Colors.surfaceHigh).clickable(null, Touch.raised(Sizes.radiusButton), role = Role.Button, onClick = onOpen).semantics { spokenName = name }.silentIf(silent),
        Alignment.Center,
    ) { MediaPicture(file, whole = false) }
}
@Composable
internal fun BoxScope.MediaPicture(file: FileCard.File, whole: Boolean) {
    val picture = file.media?.picture
    if (picture != null) Dilla.pictures.Picture(picture, Modifier.matchParentSize(), whole) else Sign(Icons.video, Sizes.headerIcon, Colors.textStrong)
}
private const val VIDEO = 16f / 9f
/** A button that is an action of the message, under the name that it has there. */
private fun Modifier.saidBy(action: String, silent: Boolean) = if (silent) semantics { spokenName = action }.unspoken() else this

/** What the state of a file on its way out is called, and whether it is a fault. */
@Composable
private fun UploadStep.words(): Pair<String, Boolean> = when (val step = this) {
    is UploadStep.Uploading -> Words.shellTrayUploading() to false
    UploadStep.Reading -> Words.shellTrayReading() to false
    UploadStep.Preparing -> Words.shellTrayPreparing() to false
    UploadStep.Paused -> Words.ePaused() to false
    UploadStep.Waiting -> Words.eWaitingForTheConnection() to false
    is UploadStep.Failed -> didNotWork(code, unknown = Words.s48Failed()) { Words.shellTrayFailed(it) } to true
    is UploadStep.TooLarge -> (if (step.instance == null) Words.shellTrayOverLimit() else Words.eFileIsLargerThan(isolated(step.instance.shown))) to true
    is UploadStep.Ready -> Words.dEASizeReadyToSend(size) to false
}
/** Whether it only needs time. */
private val UploadStep.isOnItsWay: Boolean get() = when (this) { UploadStep.Reading, UploadStep.Preparing, is UploadStep.Uploading, UploadStep.Paused, UploadStep.Waiting -> true; is UploadStep.Failed, is UploadStep.TooLarge, is UploadStep.Ready -> false }
/** How much of the line along its lower edge is filled. */
private val UploadStep.part: Float get() = when (this) { is UploadStep.Uploading -> part; is UploadStep.Failed -> 1f; else -> 0f }
private fun Modifier.progress(step: UploadStep): Modifier = progress(step.part, if (step is UploadStep.Failed) Colors.danger else Colors.accent)
private fun Modifier.progress(part: Float, color: Color): Modifier = drawWithContent {
    drawContent()
    val high = Sizes.previewEdge.toPx()
    drawRect(color, Offset(0f, size.height - high), Size(size.width * part, high))
}

@Composable
private fun UploadRow(file: FileCard.Upload, silent: Boolean, onRetry: () -> Unit, onRemove: () -> Unit, spoken: String? = null) {
    val (words, isWrong) = file.step.words()
    val name = safeName(file.name)
    CardRow(Modifier.clip(RoundedCornerShape(Sizes.radiusCard)).progress(file.step), name, words, if (isWrong) Colors.danger else Dilla.colors.textQuiet, silent, file.picture, spoken) {
        if (file.step is UploadStep.Failed) WordButton(Words.shellMessageRetry(), onRetry, Modifier.saidBy(file.retry(), silent))
        SignButton(Words.shellTrayRemove(name), onRemove, Modifier.silentIf(silent)) { Sign(Icons.close, Sizes.rowIcon, Colors.textStrong) }
    }
}

/** What goes out with the next message, above the field. [isShort]: where there is little room it is one line of small pictures, until a tap opens it. [most]: how many a message takes; it is said from two files on. */
@Composable
internal fun Tray(files: List<FileCard>, most: Int?, areFull: Boolean, isShort: Boolean, onRetry: (String) -> Unit, onRemove: (String) -> Unit, modifier: Modifier = Modifier) {
    val uploads = files.filterIsInstance<FileCard.Upload>()
    val shape = RoundedCornerShape(Sizes.radiusCard)
    var isOpen by rememberSaveable { mutableStateOf(false) }
    Column(modifier) {
        if (areFull) DillaText(Words.shellTrayTooMany(), Type.extraSmall, Modifier.padding(start = Sizes.fieldGap, bottom = Sizes.chipGap).semantics { liveRegion = LiveRegionMode.Polite }, Colors.textStrong)
        if (isShort && !isOpen) { SmallTray(uploads) { isOpen = true }; return@Column }
        if (uploads.any { it.step.isOnItsWay })
            DillaText(Words.shellTrayNotReady(), Type.extraSmall, Modifier.padding(start = Sizes.fieldGap, bottom = Sizes.chipGap).semantics { liveRegion = LiveRegionMode.Polite }, Dilla.colors.textQuiet)
        Column(Modifier.fillMaxWidth().background(Colors.surface, shape).border(1.dp, Dilla.colors.cardEdge, shape).padding(Sizes.chipPadding), Arrangement.spacedBy(Sizes.fieldGap)) {
            if (most != null && uploads.size > 1) {
                val count = Words.e3SeveralFilesNOf10Files(uploads.size, most)
                val name = "${Words.e3SeveralFilesAttachments()}, $count"
                DillaText(count, Type.extraSmall, Modifier.semantics { spokenName = name }, Dilla.colors.textQuiet)
            }
            val spoken = uploads.mapIndexed { at, file -> if (uploads.size > 1) file.among(at + 1, uploads.size) else null }
            if (Dilla.look.stacks) uploads.forEachIndexed { at, file -> UploadRow(file, silent = false, { onRetry(file.id) }, { onRemove(file.id) }, spoken[at]) }
            else Row(Modifier.horizontalScroll(rememberScrollState()), Arrangement.spacedBy(Sizes.chipPadding)) { uploads.forEachIndexed { at, file -> TrayTile(file, spoken[at], { onRetry(file.id) }, { onRemove(file.id) }) } }
            // Every picture and video that will be sent counts, with its preview or without: while any is not known to be cleaned, nothing is said of any.
            // One that is too large will not be sent, and does not count (the design draws the line beside it, E-2.1).
            val media = uploads.filter { it.kind != UploadKind.File && it.step !is UploadStep.TooLarge }
            if (media.isNotEmpty() && media.all { it.isCleaned }) DillaText(Words.dEAThePlaceItWasTaken(), Type.extraSmall, color = Dilla.colors.textQuiet)
        }
    }
}
/** What a reader hears of one of several: what it is, which, and its size or what becomes of it. */
@Composable
private fun FileCard.Upload.among(number: Int, total: Int): String {
    val about = (step as? UploadStep.Ready)?.size ?: step.words().first
    return if (picture != null) "${Words.s413PictureNOfTotal(number, total)}, $about" else "${safeName(name)}, ${Words.d5NOfTotal(number, total)}, $about"
}
private val UploadStep.isWrong get() = this is UploadStep.Failed || this is UploadStep.TooLarge

/** With large text the words below the pictures have no room, and the count says it. */
@Composable
private fun SmallTray(files: List<FileCard.Upload>, onOpen: () -> Unit) {
    val large = Dilla.look.stacks
    val wrong = files.count { it.step.isWrong }
    val count = listOfNotNull(Words.s48NFiles(files.size), if (wrong > 0) Words.s48NFailed(wrong) else null)
    val name = count.joinToString(" · ")
    Row(
        Modifier.fillMaxWidth().heightIn(min = Sizes.touchTarget).clickable(null, Touch.raised(Sizes.radiusCard), role = Role.Button, onClick = onOpen).semantics { spokenName = name }.padding(horizontal = Sizes.fieldGap),
        Arrangement.spacedBy(Sizes.fieldGap), Alignment.CenterVertically,
    ) {
        // Those that do not fit are in the count.
        Row(Modifier.weight(1f).clipToBounds().unspoken(), Arrangement.spacedBy(Sizes.fieldGap)) {
            for (file in files) Column(Modifier.requiredWidthIn(min = Sizes.trayThumbnail)) {
                Box(Modifier.size(Sizes.trayThumbnail).clip(RoundedCornerShape(Sizes.radiusRow)).background(Colors.surfaceHigh), Alignment.Center) {
                    if (file.picture != null) Dilla.pictures.Picture(file.picture, Modifier.matchParentSize(), whole = false) else Sign(Icons.file, Sizes.rowSign, Colors.textStrong)
                }
                if (!large) DillaText(
                    when (file.step) { is UploadStep.Failed, is UploadStep.TooLarge -> Words.s48Failed(); is UploadStep.Ready -> Words.shellTrayReady(); UploadStep.Paused -> Words.ePaused(); else -> Words.s48Sending() },
                    Type.extraSmall, color = if (file.step.isWrong) Colors.danger else Dilla.colors.textQuiet, maxLines = 1,
                )
            }
        }
        Column(Modifier.unspoken(), horizontalAlignment = Alignment.End) { for (words in count) DillaText(words, Type.extraSmall, color = Dilla.colors.textQuiet) }
    }
}

@Composable
private fun TrayTile(file: FileCard.Upload, spoken: String?, onRetry: () -> Unit, onRemove: () -> Unit) {
    val (words, isWrong) = file.step.words()
    val name = safeName(file.name)
    Column(Modifier.width(Sizes.trayTileWidth).semantics { isTraversalGroup = true }) {
        Box(Modifier.fillMaxWidth().height(Sizes.trayTileHeight).clip(RoundedCornerShape(Sizes.radiusButton)).background(Colors.surfaceHigh).progress(file.step), Alignment.Center) {
            if (file.picture != null) Dilla.pictures.Picture(file.picture, Modifier.matchParentSize(), whole = false) else Sign(Icons.file, Sizes.headerIcon, Colors.textStrong)
            CloseOnPicture(Words.shellTrayRemove(name), onRemove, Modifier.align(Alignment.TopEnd))
        }
        val size = (file.step as? UploadStep.Ready)?.size.takeIf { spoken != null }
        Column(Modifier.padding(top = Sizes.rowPreviewGap).then(if (spoken == null) Modifier.semantics(mergeDescendants = true) { traversalIndex = -1f } else Modifier.clearAndSetSemantics { spokenName = spoken; traversalIndex = -1f })) {
            // Among several a picture that is ready shows what it is by itself.
            if (size == null || file.picture == null) DillaText(isolated(name), Type.extraSmall, color = Colors.textStrong, shorten = Shortening.File, maxLines = 1)
            DillaText(size ?: words, Type.extraSmall, color = if (isWrong) Colors.danger else Dilla.colors.textQuiet)
        }
        // Read before the cross, as in the rows that large text makes of the tiles.
        if (file.step is UploadStep.Failed) WordButton(Words.shellMessageRetry(), onRetry, Modifier.offset(x = -Sizes.toastButtonPadding).semantics { traversalIndex = -0.5f }, Type.extraSmall)
    }
}

internal fun LinkPreview.spoken(): String = listOfNotNull(link.host, title, text).joinToString(" · ")
/** What a link leads to, as its page tells it. [silent]: as with [Attachments]. */
@Composable
fun PreviewCard(preview: LinkPreview, onOpen: () -> Unit, modifier: Modifier = Modifier, silent: Boolean = false) {
    val name = preview.spoken()
    val shape = RoundedCornerShape(topEnd = Sizes.radiusButton, bottomEnd = Sizes.radiusButton)
    val edge = Dilla.colors.decoration
    Row(
        modifier.fillMaxWidth().clip(shape).background(Colors.surface).drawWithContent { drawContent(); drawRect(edge, size = Size(Sizes.previewEdge.toPx(), size.height)) }.clickable(null, Touch.raised(Sizes.radiusButton), role = Role.Button, onClick = onOpen).semantics { spokenName = name }.silentIf(silent)
            .padding(start = Sizes.previewEdge + Sizes.fileCardGap, top = Sizes.previewPaddingVertical, end = Sizes.fileCardGap, bottom = Sizes.previewPaddingVertical),
        Arrangement.spacedBy(Sizes.fileCardGap),
    ) {
        Column(Modifier.weight(1f), Arrangement.spacedBy(Sizes.textGapSmall)) {
            DillaText(preview.link.host, Type.extraSmall, Modifier.unspoken(), color = Dilla.colors.textQuiet)
            DillaText(preview.title, Type.body.copy(weight = SEMI_BOLD), Modifier.unspoken(), color = Dilla.colors.accentSign, shorten = Shortening.Preview)
            if (preview.text != null) DillaText(preview.text, Type.`interface`, Modifier.unspoken(), color = Colors.textStrong, shorten = Shortening.Preview, maxLines = 1)
        }
        // With large text the words need the room.
        if (preview.picture != null && !Dilla.look.stacks) Box(Modifier.size(Sizes.previewPicture).clip(RoundedCornerShape(Sizes.radiusButton))) { Dilla.pictures.Picture(preview.picture, Modifier.fillMaxSize(), whole = false) }
    }
}

/** Where photos and files come from. Each opens the phone's own picker. */
enum class AttachFrom { Photos, Camera, Files }
/** [onSettings]: the person has refused the camera, and only the phone's settings can allow it again. */
@Composable
fun AttachSheet(onPick: (AttachFrom) -> Unit, onClose: () -> Unit, onSettings: (() -> Unit)? = null) = ActionSheet(
    Words.dEAAttachUpTo1025(),
    listOf(
        SheetAction(Words.dEAPhotos(), second = Words.dEAPickFromYourLibraryDilla(), leadsOn = true) { onPick(AttachFrom.Photos) },
        if (onSettings != null) SheetAction(Words.callStageBarCamera(), hint = Words.s45BlockedOpenSettings(), second = Words.s45CameraIsBlocked(), onClick = onSettings)
        else SheetAction(Words.callStageBarCamera(), second = Words.dEATakeAPhotoNow(), leadsOn = true) { onPick(AttachFrom.Camera) },
        SheetAction(Words.dEAFiles(), second = Words.dEAAnyFileOnThisPhone(), leadsOn = true) { onPick(AttachFrom.Files) },
    ),
    onClose, SheetTitle.Label,
)
