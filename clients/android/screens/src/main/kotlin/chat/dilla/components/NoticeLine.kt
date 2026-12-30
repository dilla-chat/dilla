package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import chat.dilla.design.Colors
import chat.dilla.design.DillaText
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.model.Notice

/**
 * What went wrong just now, as one small line: above the tabs or above the field, never over it. A reader is told it once. It goes after a while, or with a
 * swipe; the view-model takes it away.
 */
@Composable
fun NoticeLine(notice: Notice, modifier: Modifier = Modifier) = DillaText(
    when (notice) {
        is Notice.ActionFailed -> Words.factorErrorOther(notice.code)
        Notice.Unreachable -> Words.shellBannerUnreachable()
        Notice.CouldNotSave -> Words.s47DillaCouldNotSaveThis()
    },
    Type.`interface`,
    modifier.fillMaxWidth().background(Colors.surface).semantics { liveRegion = LiveRegionMode.Polite }.padding(horizontal = Sizes.marginRow, vertical = Sizes.rowGap),
    Colors.text,
)
