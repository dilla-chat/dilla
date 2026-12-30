package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.SharePicture
import chat.dilla.design.Shortening
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.spokenName
import chat.dilla.model.StageTileState
import chat.dilla.model.TilePhase

/**
 * What this person watches, small, over another page. A tap leads back to it, the cross ends the watching and not the call. Which corner
 * it stands in, and that it follows the finger there, is the page's to do.
 */
@Composable
fun FloatingPicture(state: StageTileState, onOpen: () -> Unit, onStop: () -> Unit, modifier: Modifier = Modifier, width: Dp = Sizes.floatingPictureWidth) {
    val shape = RoundedCornerShape(Sizes.radiusFloatingPicture)
    val name = when {
        state.phase != TilePhase.Live -> listOfNotNull(state.spoken(), state.phase.word()).joinToString(" · ")
        state.isCamera -> Words.j3HomeDuringNameSCameraLiveRoom(state.by)
        else -> Words.j3HomeDuringNameSScreenLiveRoom(state.by)
    }
    Box(modifier.width(width).shadowed(shape, Sizes.shadowFloatingY, Sizes.shadowFloatingBlur, Sizes.shadowFloatingOpacity).aspectRatio(Sizes.floatingPictureWidth / Sizes.floatingPictureHeight).semantics { isTraversalGroup = true }) {
        Box(Modifier.matchParentSize().clip(shape).background(Colors.stageTile).border(1.dp, Dilla.colors.controlEdge, shape).clickable(null, Touch.filled(Sizes.radiusFloatingPicture), role = Role.Button, onClick = onOpen).semantics { spokenName = name }) {
            SharePicture(state.picture, Modifier.matchParentSize().padding(1.dp).clip(shape))
            PictureChip(Modifier.align(Alignment.BottomStart).padding(Sizes.floatingPictureInset), Sizes.floatingPictureLabel) {
                DillaText(state.drawn(), Type.micro.copy(weight = Type.body.weight, tracking = 0f, capitals = false), Modifier.unspoken(), Colors.text, shorten = Shortening.Name, maxLines = 1)
            }
        }
        CloseOnPicture(Words.voiceRoomStopWatchingTheCallGoes(), onStop, Modifier.align(Alignment.TopEnd))
    }
}

/** The cross in the corner of a picture, on a disc of its own ground. */
@Composable
internal fun CloseOnPicture(name: String, onClick: () -> Unit, modifier: Modifier = Modifier) = SignButton(name, onClick, modifier) {
    Box(Modifier.size(Sizes.floatingPictureClose).background(Dilla.colors.chipOnPicture, CircleShape).border(1.dp, Dilla.colors.chipOnPictureEdge, CircleShape), Alignment.Center) { Sign(Icons.close, Sizes.categoryIcon, Colors.text) }
}
