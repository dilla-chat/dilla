package chat.dilla.gallery

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.hasText
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.font.FontWeight
import chat.dilla.design.Fonts
import chat.dilla.home.DmsScreen
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Round 5's list of DMs (R5-2): names in JetBrains Mono, bold where something is unread; previews in the phone's own face. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w412dp-h915dp-xhdpi")
class DmListTest : OnStage() {
    private fun layoutOf(words: String): TextLayoutResult = compose.onAllNodes(hasText(words, substring = true), useUnmergedTree = true).fetchSemanticsNodes().first().let { node ->
        mutableListOf<TextLayoutResult>().also { node.config[SemanticsActions.GetTextLayoutResult].action?.invoke(it) }.single()
    }

    @Test fun namesAndPreviewsHaveRoundFivesFaces() {
        show { DmsScreen(dms) {} }
        val unread = layoutOf(Cast.mira.name).layoutInput.style
        val read = layoutOf(Cast.kari.name).layoutInput.style
        assertEquals("a name in JetBrains Mono", Fonts.mono, unread.fontFamily)
        assertEquals("bold with something unread", FontWeight.Bold, unread.fontWeight)
        assertEquals("semibold without", FontWeight.SemiBold, read.fontWeight)
        val preview = layoutOf(Cast.Messages.sendTheMap).layoutInput.style
        assertNotEquals("the preview in the phone's own face", Fonts.mono, preview.fontFamily)
        // "You:" before a preview in JetBrains Mono, the words after it not.
        val mine = layoutOf(Cast.Messages.atTheBridge).layoutInput.text
        assertTrue("${mine.spanStyles}", mine.spanStyles.any { it.start == 0 && it.item.fontFamily == Fonts.mono && mine.text.substring(it.start, it.end).endsWith(":") })
    }
}
