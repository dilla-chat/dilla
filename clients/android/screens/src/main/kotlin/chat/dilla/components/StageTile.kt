package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.semantics.traversalIndex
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
import chat.dilla.design.isolated
import chat.dilla.model.StageAction
import chat.dilla.model.StageTileState
import chat.dilla.model.TilePhase
import kotlin.math.min

/** Words on a picture: on their own dark ground, so that they can be read over anything. */
@Composable
internal fun PictureChip(modifier: Modifier = Modifier, height: Dp = Sizes.stageChip, content: @Composable RowScope.() -> Unit) {
    val shape = RoundedCornerShape(Sizes.radiusSmall)
    Row(
        modifier.heightIn(min = height).background(Dilla.colors.chipOnPicture, shape).border(1.dp, Dilla.colors.chipOnPictureEdge, shape).padding(horizontal = Sizes.stageChipPadding),
        Arrangement.spacedBy(Sizes.stageChipGap), Alignment.CenterVertically, content,
    )
}

/** Whose picture it is, as a reader hears it. */
@Composable
private fun StageTileState.spoken(): String = when { isCamera -> Words.voiceRoomNameCamera(by); phase == TilePhase.Live -> Words.s413NameSScreenLive(by); else -> Words.callStageScreenOf(by) }
@Composable
private fun StageTileState.drawn(): String = if (isCamera) Words.voiceRoomNameCamera(isolated(by)) else Words.callStageScreenOf(isolated(by))

/** A shared screen or a camera, across the width and never cropped. [controls]: with the words and the buttons on it, which a tap shows and hides. */
@Composable
fun StageTile(state: StageTileState, controls: Boolean, onAction: (StageAction) -> Unit, modifier: Modifier = Modifier) {
    val quality = if (state.lowered) Words.voiceRoomQualityLowerQuality(state.quality) else state.quality
    val phase = when (state.phase) { TilePhase.Starting -> Words.voiceRoomStarting(); TilePhase.Paused -> Words.voiceRoomPicturePaused(); TilePhase.Live -> null }
    val name = listOfNotNull(state.spoken(), phase, Words.callStageWatchingSpoken(state.watchers).takeIf { state.watchers > 0 }, quality).joinToString(" · ")
    val toggle = Words.voiceRoomShowOrHideTheControls()
    Box(modifier.fillMaxWidth().aspectRatio(Sizes.stageWidth / Sizes.stageHeight).background(Colors.stageTile).semantics { isTraversalGroup = true }) {
        if (state.phase != TilePhase.Starting) Dilla.pictures.Picture(state.picture, Modifier.matchParentSize())
        Box(Modifier.matchParentSize().clickable(null, null, role = Role.Button) { onAction(StageAction.ToggleControls) }.semantics { contentDescription = toggle })
        // Read first, and found by a finger where the name is drawn. A tap there goes through it.
        Box(Modifier.fillMaxWidth().height(Sizes.touchTarget).semantics { contentDescription = name; traversalIndex = -1f })
        if (phase != null) PictureChip(Modifier.align(Alignment.Center)) {
            if (state.phase == TilePhase.Starting) Spinner()
            DillaText(phase, Type.extraSmall, Modifier.unspoken(), Colors.text)
        }
        if (controls) {
            Row(Modifier.align(Alignment.TopCenter).fillMaxWidth().padding(Sizes.stageInset), Arrangement.spacedBy(Sizes.stageChipGap, Alignment.End)) {
                Box(Modifier.weight(1f)) {
                    PictureChip {
                        DillaText(state.drawn(), Type.extraSmall.copy(weight = SEMI_BOLD), Modifier.weight(1f, fill = false).unspoken(), Colors.text, shorten = Shortening.Name, maxLines = 1)
                        if (state.phase == TilePhase.Live) TagView(if (state.isCamera) Tag.Cam else Tag.Live, silent = true)
                    }
                }
                if (state.watchers > 0) PictureChip {
                    Sign(Icons.watchers, Sizes.serverSwitchIcon, Colors.text)
                    DillaText("${state.watchers}", Type.extraSmall, Modifier.unspoken(), Colors.text)
                }
            }
            val out = (Sizes.touchTarget - Sizes.stageButton) / 2
            Row(Modifier.align(Alignment.BottomCenter).fillMaxWidth().padding(start = Sizes.stageInset, end = Sizes.stageInset - out, bottom = Sizes.stageInset - out), verticalAlignment = Alignment.Bottom) {
                Box(Modifier.weight(1f).padding(bottom = out)) { PictureChip { DillaText(quality, Type.extraSmall, Modifier.unspoken(), Colors.text) } }
                Row(horizontalArrangement = Arrangement.spacedBy(Sizes.stageChipPadding - out * 2)) {
                    PictureButton(Words.voiceRoomMakeItSmallAndKeep(), Icons.makeSmall) { onAction(StageAction.MakeSmall) }
                    PictureButton(Words.s413FullScreen(), Icons.fullScreen) { onAction(StageAction.FullScreen) }
                }
            }
        }
    }
}

@Composable
private fun PictureButton(name: String, icon: Int, onClick: () -> Unit) {
    val shape = RoundedCornerShape(Sizes.radiusButton)
    SignButton(name, onClick) { Box(Modifier.size(Sizes.stageButton).background(Dilla.colors.chipOnPicture, shape).border(1.dp, Dilla.colors.chipOnPictureEdge, shape), Alignment.Center) { Sign(icon, Sizes.callBarIcon, Colors.text) } }
}

/** Under the picture: how loud it is, or that it has no sound, and the way out of watching. */
@Composable
fun StageControls(state: StageTileState, percent: Int, onAction: (StageAction) -> Unit, modifier: Modifier = Modifier) {
    val large = Dilla.look.stacks
    val stop: @Composable () -> Unit = {
        val shape = RoundedCornerShape(Sizes.radiusButton)
        Box(
            Modifier.heightIn(min = Sizes.touchTarget).border(1.dp, Dilla.colors.controlEdge, shape).clickable(null, Touch.raised(Sizes.radiusButton), role = Role.Button) { onAction(StageAction.Stop) }.padding(horizontal = Sizes.fieldPadding, vertical = Sizes.rowPreviewGap),
            Alignment.Center,
        ) { DillaText(Words.voiceRoomStopWatching(), Type.interfaceLarge, color = Colors.text) }
    }
    Column(modifier.fillMaxWidth().padding(horizontal = Sizes.fieldPadding, vertical = Sizes.rowGap)) {
        Row(horizontalArrangement = Arrangement.spacedBy(Sizes.rowGap), verticalAlignment = Alignment.CenterVertically) {
            Sign(if (state.hasSound) Icons.speaker else Icons.soundOff, Sizes.callBarIcon, Colors.textStrong)
            if (state.hasSound) Slider(Words.callStageMenuStreamVolume(), percent, { onAction(StageAction.Volume(it)) }, Modifier.weight(1f), 0..WHOLE.toInt(), Type.extraSmall, Dilla.colors.textQuiet, Sizes.rowGap)
            else DillaText(if (state.isCamera) Words.voiceRoomACameraHasNoSound() else Words.voiceRoomThisShareHasNoSound(), Type.extraSmall, Modifier.weight(1f), Dilla.colors.textQuiet)
            if (!large) stop()
        }
        if (large) stop()
    }
}
