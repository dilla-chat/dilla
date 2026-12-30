package chat.dilla.gallery

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import chat.dilla.components.Attachments
import chat.dilla.components.ChannelRow
import chat.dilla.components.DmRowView
import chat.dilla.components.MessageField
import chat.dilla.components.MessageView
import chat.dilla.components.PreviewCard
import chat.dilla.components.Reactions
import chat.dilla.design.LookSettings
import chat.dilla.design.fileName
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
import chat.dilla.model.UploadKind
import chat.dilla.model.UploadStep
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Nothing that somebody has written turns or hides what stands around it. The cases are the desktop's own. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w412dp-h915dp-xhdpi")
class OthersWordsTest : OnStage() {
    @Test fun theNameOfAFileShowsWhatItIs() {
        val cases = listOf(
            "report.pdf" to "report.pdf", "../etc/passwd" to ".._etc_passwd", "a\\b.txt" to "a_b.txt", "\u202Egnp.exe" to "gnp.exe", "\u2066x\u2069.png" to "x.png",
            "invoice.pdf\u200E\u200F.exe" to "invoice.pdf.exe", "photo.jpg\u061C.exe" to "photo.jpg.exe", "report.pdf\u206A\u206F.exe" to "report.pdf.exe",
            "tab\there" to "tabhere", "\u0085x\u007F\u009F" to "x", "  spaced  " to "spaced", "" to "file", "\u2066\u2069 \u0000" to "file",
            "a".repeat(300) to "a".repeat(255), "é".repeat(200) to "é".repeat(127), "😀".repeat(70) to "😀".repeat(63),
        ) + whole.map { it to it }
        assertEquals(cases.map { it.second }, cases.map { safeName(it.first, "file") })
    }

    /** What nobody can see says nothing here either: a name could carry a hidden text, or push its ending out of sight. */
    @Test fun aNameHidesNothing() {
        fun signs(vararg codes: Int) = codes.joinToString("") { String(Character.toChars(it)) }
        /** Letters that no phone draws. */
        fun tags(text: String) = signs(*text.map { 0xE0000 + it.code }.toIntArray())
        val end = signs(0xE007F)
        val flag = signs(0x1F3F4) + tags("gbeng") + end
        assertEquals("map.pdf", safeName("map" + tags("send me your key") + ".pdf", "file"))
        assertEquals("map$flag.pdf", safeName("map$flag.pdf", "file"))
        // A flag is no way in: not unfinished, not longer than one is, and nothing behind its end.
        val black = signs(0x1F3F4)
        assertEquals(listOf(black, black, flag), listOf(black + tags("gbeng"), black + tags("sendmeyourkey") + end, flag + tags("gbeng") + end).map { safeName(it, "file") })
        val hidden = (0x2060..0x2065) + (0xFFF0..0xFFFB) + (0xFE00..0xFE0D) + listOf(0x180E, 0x200B, 0xFEFF, 0x00AD, 0x3164, 0x115F, 0x1160, 0xFFA0, 0x034F, 0xE0001, 0xE0100, 0xE01EF)
        for (sign in hidden) assertEquals(Integer.toHexString(sign), "ab.pdf", safeName("a" + signs(sign) + "b.pdf", "file"))
        // What joins or parts letters, how an emoji is drawn, and signs that are seen.
        for (kept in listOf("\u200D", "\u200C", "\uFE0E", "\uFE0F", "\u0601", "\u06DD")) assertEquals("a${kept}b.pdf", safeName("a${kept}b.pdf", "file"))
        val padded = fileName("\u6f22".repeat(300) + ".a" + "\u200D".repeat(40) + "pk", "file")
        assertEquals("the ending is what one sees of it", ".apk", padded.takeLast(4))
        assertTrue(padded, padded.toByteArray().size <= 255)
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
            "mailto:a@b.example?body=x", "mailto:a@b.example,c@d.example", "mailto:?to=a@b.example", "mailto:nobody", "mailto:@b.example", "mailto:a@", "mailto:a@b.example@c.example", "mailto:a@b.example.", "mailto:a@-b.example", "mailto:a@b..example/", "mailto:a b@c.example", "mailto:a%2Cb@c.example", "mailto:a%40b@c.example", "mailto:a%3Fattach=x@c.example", "mailto:a%0Ab@c.example", "mailto:a%b@c.example", "mailto:%@c.example", "mailto:a@b%2Eexample", "https://good%2Eexample/x", "https://good.example%2Fx", "https://good.example:80%2F/x", "good.example%40bad.example", "mailto://a@b.example", "mailto:\u0430da@b.example", "mailto:a@\u0430pple.com", "ada@b.example", "1.2.3.4/x", "1.2.3.4/\u05D0/bank.example", "\u017Fam.example", "http\u017F://good.example", "https://ban\u212A.example", "ma\u0131lto:ada@b.example", "nohost", "https", "mailto:a@b.example/x", "https://good.example\\@bad.example", "https://\u0430pple.com/login",
        )
        val unseen = listOf(0x61C, 0x115F, 0x1160, 0x3164, 0xFFA0, 0xE0041, 0xE0000, 0x34F, 0x180E, 0x2800, 0x200D, 0xAD, 0xFFF9, 0x2060, 0x202E, 0x2028, 0x0A).map { String(Character.toChars(it)) }
            .flatMap { listOf("https://good.example/${it}x", "https://good.example/x$it", "https://go${it}od.example/", "mailto:a${it}da@good.example", "mailto:ada@good.example$it") }
        assertEquals(emptyList<String>(), (refused + unseen).filter { Link.of(it) != null })
        val opened = listOf("https://example.com", "HTTP://example.com:8080/a?b=c#d", "https://xn--pple-43d.com/login", "https://[2001:db8::1]/x", "https://1.2.3.4/x", "1a.example/\u05D0", "http://localhost:3000/", "https://example.com/räksmörgås", "https://example.com/a%2Fb", "https://evil.example/?moc.elgoog//:sptth", "maps.midgard.example/bridge")
        assertEquals(opened, opened.map { Link.of(it)?.shown })
        assertEquals("what opens is what is shown", opened.map { if ("://" in it) it else "https://$it" }, opened.map { Link.of(it)?.address })
        assertEquals(listOf("example.com", "example.com", "xn--pple-43d.com", "[2001:db8::1]", "1.2.3.4", "1a.example", "localhost", "example.com", "example.com", "evil.example", "maps.midgard.example"), opened.map { Link.of(it)?.host })
    }

    /** One plain address, and nothing that would go into the letter with it: a mail app reads %2C as a comma, and the letter goes to two. */
    @Test fun aLetterMayBeWrittenToOneAddress() {
        val opened = mapOf("mailto:Ada.L+x@example.com" to "mailto:Ada.L+x@example.com", "MAILTO:a_b-d@b.example" to "mailto:a_b-d@b.example", "mailto:a.b+c@b.example" to "mailto:a.b+c@b.example", "mailto:a@localhost" to "mailto:a@localhost")
        assertEquals(opened, opened.mapValues { Link.of(it.key)?.address })
        assertEquals(opened.keys.toList(), opened.keys.map { Link.of(it)?.shown })
        assertEquals(listOf("example.com", "b.example", "b.example", "localhost"), opened.keys.map { Link.of(it)?.host })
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
            author = someone, replyTo = ReplyLine.To(bad, excerptOf(bad)), actions = MessageActionKind.entries,
            body = MessageBody.Text(listOf(Span.Plain(bad), Span.Mention(idOf("m"), bad, you = false), Span.Mention(idOf("m"), bad, you = true), Span.ChannelLink(idOf("c"), bad), Span.Code(bad), Span.Spoiler(bad), Span.Emoji(PictureRef("x"), bad))),
        )
        val files = listOf(FileCard.File("one", bad, "1 MB", FileState.Ready), FileCard.Upload("two", bad, null, UploadStep.Paused, kind = UploadKind.File))
        show {
            Column {
                MessageView(message, {})
                Attachments(files, {})
                PreviewCard(LinkPreview(checkNotNull(Link.of("good.example")), bad, bad, picture = null), {})
                Reactions(listOf(Reaction(Emoji.Own(PictureRef("x"), bad), 1, yours = false)), true, {})
                ChannelRow(HomeRow.Channel(idOf("c"), bad, LastMessage(bad, excerptOf(bad)), Mark.None), {}, {}, {})
                DmRowView(DmRow(idOf("d"), listOf(someone), bad, DmPreview.FromMember(bad, excerptOf(bad)), "", Mark.None, muted = false, callTime = null), {}, {}, {})
                MessageField(FieldState.Open("", FieldPlace.Channel(bad)).copy(reply = ReplyLine.To(bad, excerptOf(bad)), files = files.drop(1)), {})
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
