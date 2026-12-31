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

    /** Round 5: inline code has 4 of room at each side, its ground over it. */
    @Test fun inlineCodeHasRoomBesideIt() {
        board()
        val layout = layoutOf(Cast.Markdown.file)
        val drawnText = layout.layoutInput.text.text
        val at = drawnText.indexOf(Cast.Markdown.file)
        val density = layout.layoutInput.density.density
        // The space before it, and the first letter after it, whatever stands between them that is not drawn.
        val space = drawnText.indexOf(Cast.Markdown.retryLivesIn) + Cast.Markdown.retryLivesIn.length
        val next = drawnText.indexOf(Cast.Markdown.changeIsHere, at)
        val room = layout.getBoundingBox(at).left - layout.getBoundingBox(space).right
        val after = layout.getBoundingBox(next).left - layout.getBoundingBox(at + Cast.Markdown.file.length - 1).right
        assertEquals("before it", 4f * density, room, 0.5f * density)
        assertTrue("and after it", after >= 4f * density - 0.5f * density)
    }

    /**
     * "Trojan source": a sender's U+202E in a code block. The engine takes the bidi controls out of every text of the body (SURFACE.md,
     * the desktop's unbidi); the phone draws and copies what it gets, unchanged, and nothing of it runs right to left.
     */
    @Test fun aCodeBlockShowsNoReversedText() {
        val sent = "if access_level != \u202E\u2066 \"user\" \u2069\u2066 {"
        // As the engine gives it: the controls gone.
        val given = sent.filterNot { it in '\u202A'..'\u202E' || it in '\u2066'..'\u2069' || it == '\u200E' || it == '\u200F' || it == '\u061C' }
        val message = rows[1].copy(body = chat.dilla.model.textOf(listOf(Block.Code(given, Cast.Markdown.language))))
        show { MessageView(message, { acted += it }) }
        assertTrue("a message of code alone is shown", drawn("cannot show").isEmpty())
        val layout = layoutOf("access_level")
        assertEquals("drawn as given", given, layout.layoutInput.text.text)
        assertTrue("left to right throughout", given.indices.all { layout.getBidiRunDirection(it) == androidx.compose.ui.text.style.ResolvedTextDirection.Ltr })
        assertTrue("in order", given.indices.zipWithNext().all { (one, other) -> layout.getHorizontalPosition(one, true) <= layout.getHorizontalPosition(other, true) })
        stops().single { stop -> stop.speech().firstOrNull() == "Copy the code" }.let { copy -> compose.onNode(androidx.compose.ui.test.SemanticsMatcher("copy") { it.id == copy.id }).performClick() }
        assertEquals("and copied as drawn: the block's own text", listOf(MessageAction.CopyCode(0)), acted)
    }

    @Test fun theBodysSpoilersAreNumberedAcrossItsBlocks() {
        val two = rows[0].copy(body = chat.dilla.model.textOf(listOf(Block.Paragraph(listOf(Span.Spoiler("one"))), Block.Quote(listOf(Span.Plain("a "), Span.Spoiler("two"))))))
        show { MessageView(two, { acted += it }) }
        // A message with few parts offers them as the actions of its stop.
        for (stop in stops()) for (action in stop.config.getOrNull(androidx.compose.ui.semantics.SemanticsActions.CustomActions).orEmpty().filter { it.label == HIDDEN }) compose.runOnIdle { action.action() }
        assertEquals("the second is the message's third piece", listOf(MessageAction.ShowHidden(0), MessageAction.ShowHidden(2)), acted)
    }

    /** One number is one secret (as the iPhone): opening a part of it opens its parts in the other blocks too, and the others stay hidden. */
    @Test fun aSpoilerOpensWhereverItsPartsStand() {
        val body = chat.dilla.model.textOf(listOf(
            Block.Paragraph(listOf(Span.Spoiler("the troll", secret = 0), Span.Plain(" and "), Span.Spoiler("the key", secret = 1))),
            Block.Quote(listOf(Span.Spoiler("is asleep", secret = 0))),
        ))
        show { MessageView(rows[0].copy(body = body, opened = rows[0].opened.copy(hidden = setOf(0))), { acted += it }) }
        assertTrue("the part that was pressed", drawn("the troll").isNotEmpty())
        assertTrue("and the part in the quote, the same secret", drawn("is asleep").isNotEmpty())
        assertTrue("another secret stays hidden", drawn("the key").isEmpty())
        assertEquals("one left to open", 1, stops().sumOf { stop -> stop.config.getOrNull(androidx.compose.ui.semantics.SemanticsActions.CustomActions).orEmpty().count { it.label == HIDDEN } })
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
