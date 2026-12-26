package chat.dilla.gallery

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.activity.compose.setContent
import androidx.test.core.app.ActivityScenario
import chat.dilla.components.Attachments
import chat.dilla.components.ChannelRow
import chat.dilla.components.DmRowView
import chat.dilla.components.MessageField
import chat.dilla.components.MessageView
import chat.dilla.components.PreviewCard
import chat.dilla.components.Reactions
import chat.dilla.design.DillaTheme
import chat.dilla.design.LookSettings
import chat.dilla.design.isolated
import chat.dilla.design.plain
import chat.dilla.design.safeName
import chat.dilla.home.DmPreview
import chat.dilla.home.DmRow
import chat.dilla.home.HomeRow
import chat.dilla.home.LastMessage
import chat.dilla.model.Emoji
import chat.dilla.model.FieldPlace
import chat.dilla.model.FieldState
import chat.dilla.model.FileCard
import chat.dilla.model.FileState
import chat.dilla.model.Link
import chat.dilla.model.LinkPreview
import chat.dilla.model.Mark
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageActionKind
import chat.dilla.model.MessageBody
import chat.dilla.model.PictureRef
import chat.dilla.model.Reaction
import chat.dilla.model.ReplyLine
import chat.dilla.model.Span
import chat.dilla.model.UploadStep
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.GraphicsMode
import org.robolectric.annotation.Config

/** Nothing that somebody has written turns or hides what stands around it. The cases are the desktop's own. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w412dp-h915dp-xhdpi")
class OthersWordsTest {
    @get:Rule val compose = createEmptyComposeRule()

    @Test fun theNameOfAFileShowsWhatItIs() {
        val cases = listOf(
            "report.pdf" to "report.pdf", "../etc/passwd" to ".._etc_passwd", "a\\b.txt" to "a_b.txt", "\u202Egnp.exe" to "gnp.exe", "\u2066x\u2069.png" to "x.png",
            "invoice.pdf\u200E\u200F.exe" to "invoice.pdf.exe", "photo.jpg\u061C.exe" to "photo.jpg.exe", "report.pdf\u206A\u206F.exe" to "report.pdf.exe",
            "tab\there" to "tabhere", "\u0085x\u007F\u009F" to "x", "  spaced  " to "spaced", "" to "file", "\u2066\u2069 \u0000" to "file",
            "a".repeat(300) to "a".repeat(255), "é".repeat(200) to "é".repeat(127), "😀".repeat(70) to "😀".repeat(63),
        ) + whole.map { it to it }
        assertEquals(cases.map { it.second }, cases.map { safeName(it.first, "file") })
    }

    @Test fun whatIsWhollyWrittenStaysWhole() {
        for (text in whole) assertEquals(text, plain(text))
        assertEquals("two\nlines", plain("two\n\u202Elines\u0007"))
        assertEquals("\u2068abc\u2069", isolated("a\u2069\u202Eb\u200F\u061C\u2066\u202Ac"))
    }

    @Test fun onlyAnAddressThatIsShownAsItIsMayOpen() {
        val refused = listOf(
            "javascript:alert(1)", "JaVaScRiPt:alert(1)", "data:text/html,<script>alert(1)</script>", "vbscript:x", "file:///etc/passwd", "blob:https://example.com/x", "ftp://example.com", "tel:+4631", "//example.com",
            "https://user:pw@example.com", "https://user@example.com", "https://", "https:///x", "http://exa\u202Emple.com", "https://example.com/\u200Bx", "mailto:", "mailto:a@b.example?attach=/etc/passwd",
            "mailto:a@b.example?body=x", "mailto:a@b.example,c@d.example", "mailto:?to=a@b.example", "mailto:nobody", "mailto:a@b.example", "nohost", "https", "mailto:a@b.example/x", "https://good.example\\@bad.example", "https://\u0430pple.com/login",
        )
        val unseen = listOf(0x61C, 0x115F, 0x1160, 0x3164, 0xFFA0, 0xE0041, 0xE0000, 0x34F, 0x180E, 0x2800, 0x200D, 0xAD, 0xFFF9, 0x2060, 0x202E, 0x2028, 0x0A).map { String(Character.toChars(it)) }
            .flatMap { listOf("https://good.example/${it}x", "https://good.example/x$it", "https://go${it}od.example/") }
        assertEquals(emptyList<String>(), (refused + unseen).filter { Link.of(it) != null })
        val opened = listOf("https://example.com", "HTTP://example.com:8080/a?b=c#d", "https://xn--pple-43d.com/login", "https://[2001:db8::1]/x", "http://localhost:3000/", "https://example.com/räksmörgås", "https://evil.example/?moc.elgoog//:sptth", "maps.midgard.example/bridge")
        assertEquals(opened, opened.map { Link.of(it)?.shown })
        assertEquals("what opens is what is shown", opened.map { if ("://" in it) it else "https://$it" }, opened.map { Link.of(it)?.address })
        assertEquals(listOf("example.com", "example.com", "xn--pple-43d.com", "[2001:db8::1]", "localhost", "example.com", "evil.example", "maps.midgard.example"), opened.map { Link.of(it)?.host })
    }

    @Test fun aLinkOpensWhatItShows() {
        val (whole, short) = checkNotNull(Link.of("https://good.example/x")) to checkNotNull(Link.of("good.example/y"))
        val sent = mutableListOf<MessageAction>()
        show { MessageView(packing.copy(actions = emptyList(), body = MessageBody.Text(listOf(Span.Link(whole), Span.Link(short)))), { sent += it }) }
        val actions = nodes().flatMap { it.config.getOrNull(SemanticsActions.CustomActions).orEmpty() }
        assertEquals(listOf("https://good.example/x", "good.example/y"), actions.map { it.label })
        compose.runOnUiThread { actions.forEach { it.action() } }
        assertEquals(listOf<MessageAction>(MessageAction.OpenLink(whole), MessageAction.OpenLink(short)), sent)
        assertEquals("each stands alone", listOf("\u2068https://good.example/x\u2069\u2068good.example/y\u2069"), layouts().map { it.layoutInput.text.text }.filter { "good" in it })
    }

    @Test fun nobodyTurnsWhatStandsAround() {
        val bad = "\u202Egnp\u2069\u2066.exe\u200F\u0007"
        val someone = Cast.mira.person().copy(name = bad, handle = bad)
        val message = packing.copy(
            author = someone, replyTo = ReplyLine.To(bad, bad), actions = MessageActionKind.entries,
            body = MessageBody.Text(listOf(Span.Plain(bad), Span.Mention(bad, you = false), Span.Mention(bad, you = true), Span.ChannelLink(bad), Span.Code(bad), Span.Spoiler(bad), Span.Emoji(PictureRef("x"), bad))),
        )
        val files = listOf(FileCard.File("one", bad, "1 MB", FileState.Ready), FileCard.Upload("two", bad, null, UploadStep.Paused))
        show {
            Column {
                MessageView(message, {})
                Attachments(files, {})
                PreviewCard(LinkPreview(checkNotNull(Link.of("good.example")), bad, bad, picture = null), {})
                Reactions(listOf(Reaction(Emoji.Own(PictureRef("x"), bad), 1, yours = false)), true, {})
                ChannelRow(HomeRow.Channel("c", bad, LastMessage(bad, bad), Mark.None), {}, {}, {})
                DmRowView(DmRow("d", listOf(someone), bad, DmPreview.FromMember(bad, bad), "", Mark.None, muted = false, callTime = null), {}, {}, {})
                MessageField(FieldState.Open("", FieldPlace.Channel(bad)).copy(reply = ReplyLine.To(bad, bad), files = files.drop(1)), {})
            }
        }
        val harmful = Regex("[\\u202A-\\u202E\\u2066\\u2067\\u206A-\\u206F\\u200E\\u200F\\u061C\\u0007]")
        val drawn = layouts().map { it.layoutInput.text.text }
        assertTrue("$drawn", drawn.count { "gnp.exe" in it } >= 14)
        assertEquals("drawn", emptyList<String>(), drawn.filter { harmful in it || !it.isBalanced() })
        val said = nodes().flatMap { node -> node.speech() + node.config.getOrNull(SemanticsActions.CustomActions).orEmpty().map { it.label } }
        assertTrue("$said", said.count { "gnp.exe" in it } >= 14)
        assertEquals("said", emptyList<String>(), said.filter { harmful in it || '\u2068' in it || '\u2069' in it })
    }

    @Test fun aLongNameKeepsItsEnd() {
        val name = "a-very-long-name-that-says-photo.png".repeat(3) + ".exe"
        show { Column(Modifier.width(300.dp)) { Attachments(listOf(FileCard.File("one", name, "1 MB", FileState.Ready)), {}) } }
        val layout = layouts().single { name in it.layoutInput.text.text }
        assertEquals(TextOverflow.MiddleEllipsis, layout.layoutInput.overflow)
        assertEquals(1, layout.lineCount)
        show(LookSettings(2f, contrast = false, reducedMotion = false)) { Column(Modifier.width(300.dp)) { Attachments(listOf(FileCard.File("one", name, "1 MB", FileState.Ready)), {}) } }
        val large = layouts().filter { name in it.layoutInput.text.text }.maxBy { it.lineCount }
        assertTrue("whole with large text, on ${large.lineCount} lines", !large.multiParagraph.didExceedMaxLines && large.lineCount > 3)
    }

    private fun show(look: LookSettings = LookSettings(1f, contrast = false, reducedMotion = false), content: @Composable () -> Unit) {
        ActivityScenario.launch(ComponentActivity::class.java).onActivity { it.setContent { DillaTheme(look, PlaceholderPictures, content) } }
        compose.waitForIdle()
    }
    private fun nodes() = compose.onAllNodes(isRoot(), useUnmergedTree = true).fetchSemanticsNodes().flatMap { it.withAllBelow() }
    private fun layouts(): List<TextLayoutResult> = nodes().flatMap { node ->
        mutableListOf<TextLayoutResult>().also { found -> node.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.let { compose.runOnUiThread { it(found) } } }
    }
    /** Every isolate that begins ends, and none ends that did not begin. */
    private fun String.isBalanced(): Boolean {
        var open = 0
        for (sign in this) if (sign == '\u2068') open++ else if (sign == '\u2069' && --open < 0) return false
        return open == 0
    }

    private companion object {
        /** Letters from right to left, vowel signs, and an emoji of several parts. */
        val whole = listOf("שָׁלוֹם מי בא?", "مرحبا.pdf", "👩‍👩‍👧 ok", "می‌خواهم")
    }
}
