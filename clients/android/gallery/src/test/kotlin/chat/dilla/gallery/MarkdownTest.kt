package chat.dilla.gallery

import androidx.compose.foundation.layout.Column
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.text.TextLayoutResult
import chat.dilla.components.MessageView
import chat.dilla.model.Block
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageBody
import chat.dilla.model.Span
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Round 5's markdown in a message (R5-C-markdown), from the engine's body: what is drawn, what is said, what a press does. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w360dp-h640dp-xhdpi")
class MarkdownTest : OnStage() {
    private companion object { const val COPIED = "copied"; const val HIDDEN = "Hidden text. Tap to show" }
    @Before fun aReaderRuns() = screenReaderOn(RuntimeEnvironment.getApplication())

    private val rows = markdown
    private val acted = mutableListOf<MessageAction>()
    private fun board() = show { Column { for (row in rows) MessageView(row, { acted += it }) } }
    private fun drawn(words: String) = compose.onAllNodes(hasText(words, substring = true), useUnmergedTree = true).fetchSemanticsNodes()
    private fun layoutOf(words: String): TextLayoutResult =
        drawn(words).first().let { node -> mutableListOf<TextLayoutResult>().also { node.config[androidx.compose.ui.semantics.SemanticsActions.GetTextLayoutResult].action?.invoke(it) }.single() }

    @Test fun aLongBareLinkShowsTheEnginesShortTextAndAWordedOneItsHost() {
        board()
        assertTrue("the short address is drawn", drawn(Cast.Markdown.change).isNotEmpty())
        assertTrue("never the whole", drawn("bridge-troll/pull/42").isEmpty())
        assertTrue("a worded link, and its host after it", drawn("${Cast.Markdown.patchNotes} ${Cast.Markdown.patchHost}").isNotEmpty())
    }

    @Test fun aCodeBlockIsSaidWithItsLanguageAndLinesAndCopiesItsCodeAlone() {
        board()
        val code = (rows[1].body as MessageBody.Text).blocks!!.filterIsInstance<Block.Code>().single()
        assertEquals(8, code.text.lines().size)
        assertNotNull("the block is said as the design has it", stops().firstOrNull { stop -> stop.speech().any { it.startsWith("Code, ${Cast.Markdown.language}, 8 lines") } })
        val copy = stops().single { stop -> stop.speech().firstOrNull() == "Copy the code" }
        assertEquals("a button", androidx.compose.ui.semantics.Role.Button, copy.config.getOrNull(SemanticsProperties.Role))
        compose.onNode(androidx.compose.ui.test.hasContentDescriptionExactly("Copy the code").or(hasText("copy")), useUnmergedTree = false).performClick()
        assertEquals("the code alone, of its block", listOf(MessageAction.CopyCode(1)), acted)
        assertTrue("and it says so", drawn(COPIED).isNotEmpty())
    }

    @Test fun codeIsNotWrappedButScrolledSideways() {
        board()
        val longest = layoutOf(Cast.retryCode[2])
        assertEquals("each line of code is one line, also on a small phone", 8, longest.lineCount)
        assertTrue("the block scrolls sideways", compose.onAllNodes(androidx.compose.ui.test.SemanticsMatcher.keyIsDefined(SemanticsProperties.HorizontalScrollAxisRange)).fetchSemanticsNodes().isNotEmpty())
    }

    @Test fun inlineCodeIsMono() {
        board()
        val text = drawn(Cast.Markdown.file).first().config[SemanticsProperties.Text].first()
        val at = text.text.indexOf(Cast.Markdown.file)
        assertTrue(at >= 0)
        assertEquals(chat.dilla.design.Fonts.mono, text.spanStyles.single { it.start <= at && it.end > at && it.item.fontFamily != null }.item.fontFamily)
    }

    @Test fun theBodysSpoilersAreNumberedAcrossItsBlocks() {
        val two = rows[0].copy(body = chat.dilla.model.textOf(listOf(Block.Paragraph(listOf(Span.Spoiler("one"))), Block.Quote(listOf(Span.Plain("a "), Span.Spoiler("two"))))))
        show { MessageView(two, { acted += it }) }
        // A message with few parts offers them as the actions of its stop.
        for (stop in stops()) for (action in stop.config.getOrNull(androidx.compose.ui.semantics.SemanticsActions.CustomActions).orEmpty().filter { it.label == HIDDEN }) compose.runOnIdle { action.action() }
        assertEquals("the second is the message's third piece", listOf(MessageAction.ShowHidden(0), MessageAction.ShowHidden(2)), acted)
    }

    /** With more parts than a stop's actions hold, each piece is a stop of its own, numbered as the message's words. */
    @Test fun aBodyWithManyPartsNumbersItsPiecesAcrossItsBlocks() {
        val links = (1..12).flatMap { listOf(Span.Link(checkNotNull(chat.dilla.model.Link.of("good.example/$it"))), Span.Plain(" ")) }
        val many = rows[0].copy(body = chat.dilla.model.textOf(listOf(Block.Paragraph(links), Block.Quote(listOf(Span.Plain("a "), Span.Spoiler("two"))))))
        show { MessageView(many, { acted += it }) }
        for (stop in stops().filter { stop -> stop.speech().firstOrNull() == HIDDEN }) compose.onNode(androidx.compose.ui.test.SemanticsMatcher("same") { it.id == stop.id }).performClick()
        assertEquals("the spoiler after 24 pieces is the 26th", listOf(MessageAction.ShowHidden(25)), acted)
    }
}
