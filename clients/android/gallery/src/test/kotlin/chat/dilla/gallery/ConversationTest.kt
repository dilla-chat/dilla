package chat.dilla.gallery

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.style.TextOverflow
import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationRow
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationState
import chat.dilla.conversation.News
import chat.dilla.conversation.NewsPlace
import chat.dilla.conversation.Older
import chat.dilla.conversation.Place
import chat.dilla.conversation.StartAt
import chat.dilla.conversation.Typing
import chat.dilla.conversation.WhyFailed
import chat.dilla.design.Colors
import androidx.compose.ui.text.font.FontWeight
import chat.dilla.design.Fonts
import chat.dilla.design.Sizes
import chat.dilla.gallery.Written.message
import chat.dilla.gallery.Written.text
import chat.dilla.model.CallBar
import chat.dilla.model.CallBarState
import chat.dilla.model.CallPlace
import chat.dilla.model.Change
import chat.dilla.model.ChangeStep
import chat.dilla.model.ConnectionLine
import chat.dilla.model.FieldClosed
import chat.dilla.model.FieldState
import chat.dilla.model.FileCard
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageActionKind
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageMark
import chat.dilla.model.MessageRow
import chat.dilla.model.PictureRef
import chat.dilla.model.PictureState
import chat.dilla.model.ReplyLine
import chat.dilla.model.Span
import chat.dilla.model.Suggestion
import chat.dilla.model.UploadKind
import chat.dilla.model.UploadStep
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The conversation: how it opens, what holds its place, and what is heard of it. */
class ConversationTest : OnPhone(conversation) {
    private val mira = Cast.mira.person()
    private val ada = Cast.ada.person()
    private val sent = mutableListOf<ConversationAction>()
    private fun row(at: Int, own: Boolean = false) = ConversationRow.Message(message("m$at", if (own) ada else mira, "20:11", text("number $at")))
    private fun sending(at: Int) = row(at, own = true).let { it.copy(message = it.message.copy(marks = setOf(MessageMark.Sending))) }
    private fun rows(range: IntRange) = range.map { row(it) }
    private fun state(rows: List<ConversationRow>, older: Older = Older.None, startAt: StartAt = StartAt.Newest) = channel.copy(typing = null, content = Content.Rows(rows, older, startAt))
    private var shown by mutableStateOf(channel)
    /** What the page tells by itself about where the person is, apart from what they do. */
    private val ends = mutableListOf<Boolean>()
    private fun take(action: ConversationAction) { if (action is ConversationAction.AtNewest) ends += action.isThere else sent += action }
    private fun page(state: ConversationState, width: Int = 412, height: Int = 915, text: Float = 1f, keyboard: Int = 0, test: () -> Unit) {
        shown = state
        sent.clear()
        ends.clear()
        show({ ConversationScreen(shown) { _, action -> take(action) } }, width, height, text, keyboard, test)
    }
    private fun change(to: ConversationState) { compose.runOnIdle { shown = to }; compose.waitForIdle() }
    private fun list() = compose.onNode(hasScrollToIndexAction())
    /** Where the message is drawn, from the top of the phone; null where it is not. */
    private fun top(at: Int): Float? = topOf("number $at")
    private fun topOf(words: String): Float? = parts().firstOrNull { node -> node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == words } == true && node.config.getOrNull(SemanticsActions.GetTextLayoutResult) != null }?.takeIf { it.boundsInRoot.height > 0 }?.positionInRoot?.y
    private fun seen(range: IntRange) = range.filter { at -> top(at) != null }
    /** What the places for a reader say. They are there before there is anything to say. */
    private fun told(): String = parts().filter { it.config.getOrNull(SemanticsProperties.LiveRegion) != null && it.size.height <= it.density }.also { assertEquals(10, it.size) }.joinToString("") { it.config.getOrNull(SemanticsProperties.Text).orEmpty().joinToString() }

    @Test fun itOpensAtTheNewestMessage() = page(state(rows(1..200))) { assertEquals(200, seen(1..200).last()) }

    /** What comes twice is one message, and one that failed. */
    @Test fun whatComesTwiceIsToldOnce() {
        val failed = row(5, own = true).let { it.copy(message = it.message.copy(marks = setOf(MessageMark.NotSent))) }
        fun toldOf(vararg come: ConversationRow): String { var said = ""; page(state(rows(1..3))) { change(state(rows(1..3) + come)); said = told() }; return said }
        for (row in listOf(row(4), failed)) {
            assertTrue(toldOf(row).isNotEmpty())
            assertEquals(toldOf(row), toldOf(row, row))
        }
    }

    @Test fun itOpensAtWhatIsNew() {
        page(state(rows(1..100) + ConversationRow.New + rows(101..200), startAt = StartAt.New)) {
            val line = checkNotNull(topOf("New messages"))
            assertTrue("at $line", line < content.height / 3f)
            assertTrue("${seen(1..200)}", top(101) != null && top(100) != null && top(200) == null)
        }
        // With less than a page of it, the newest is at the bottom, and nothing stands under it.
        page(state(rows(1..100) + ConversationRow.New + rows(101..102), startAt = StartAt.New)) {
            val near = checkNotNull(top(102))
            change(state(rows(1..102)))
            page(state(rows(1..100) + ConversationRow.New + rows(101..102))) { assertEquals(near, checkNotNull(top(102)), 1f) }
        }
    }

    @Test fun itOpensAtTheMessageSomebodyWasLedTo() = page(state(rows(1..300), startAt = StartAt.Message("m150"))) {
        assertTrue("${seen(1..300)}", top(150) != null && top(149) != null && top(151) != null)
        button("viewing older messages").performClick()
        compose.waitForIdle()
        assertEquals(300, seen(1..300).last())
        assertTrue("${said()}", said().none { "viewing older" in it })
    }

    /** Who is typing takes a line from the list, and no more. */
    @Test fun whoTypesChangesNothingOfWhereItOpens() {
        val new = state(rows(1..100) + ConversationRow.New + rows(101..200), startAt = StartAt.New)
        val led = state(rows(1..300), startAt = StartAt.Message("m150"))
        for ((page, words) in listOf(new to "New messages", led to "number 150")) {
            var at = 0f
            page(page) { at = checkNotNull(topOf(words)) }
            page(page.copy(typing = Typing.Many)) { assertEquals(words, at, checkNotNull(topOf(words)), Sizes.typingLineHeight.value) }
        }
    }

    /** At the bottom while somebody typed is at the newest, also a few points up: who comes back is not led to the old line again. */
    @Test fun whoTypesIsNoPlaceToComeBackTo() = leaving(state(rows(1..60) + ConversationRow.New + rows(61..100), startAt = StartAt.New).copy(typing = Typing.Many)) { away ->
        button("viewing older messages").performClick()
        compose.waitForIdle()
        val lowest = checkNotNull(top(100))
        list().performSemanticsAction(SemanticsActions.ScrollBy) { it(0f, 10f) }
        compose.waitForIdle()
        assertEquals("a few points up", lowest + 10f, checkNotNull(top(100)), 1f)
        away(shown.copy(typing = null))
        assertEquals(100, seen(1..100).last())
    }

    @Test fun whoTypesIsNoRowOnTheWayUp() {
        // Two rows up nothing says so.
        page(state(rows(1..100))) {
            list().performScrollToIndex(2)
            compose.waitForIdle()
            for (typing in listOf(null, Typing.Many, null)) { change(shown.copy(typing = typing)); assertTrue("$typing: ${said()}", said().none { "viewing older" in it }) }
        }
        // Almost at the bottom is at the bottom: what comes is seen, and not announced.
        page(state(rows(1..100)).copy(typing = Typing.Many)) {
            val slop = 30f
            list().performTouchInput { swipeDown(startY = centerY, endY = centerY + viewConfiguration.touchSlop + slop * density, durationMillis = 800) }
            compose.waitForIdle()
            change(state(rows(1..101)).copy(typing = Typing.Many))
            assertEquals(101, seen(1..101).last())
            assertTrue("${said()}", said().none { "viewing older" in it })
        }
    }

    /** Whoever holds the messages lets the oldest go as new ones come, but not from under somebody who reads there. */
    @Test fun itTellsWhetherSomebodyIsAtTheEnd() {
        page(state(rows(1..100))) {
            assertEquals(listOf(true), ends)
            change(state(rows(1..101)))
            change(shown.copy(typing = Typing.Many))
            change(shown.copy(typing = null))
            assertEquals("what comes there changes nothing", listOf(true), ends)
            list().performScrollToIndex(1)
            compose.waitForIdle()
            assertEquals(listOf(true, false), ends)
            list().performScrollToIndex(40)
            compose.waitForIdle()
            assertEquals("once is enough", listOf(true, false), ends)
            button("viewing older messages").performClick()
            compose.waitForIdle()
            assertEquals(listOf(true, false, true), ends)
        }
        page(state(rows(1..100) + ConversationRow.New + rows(101..200), startAt = StartAt.New)) { assertEquals("it opened further up", listOf(false), ends) }
        // Turned, or back from another page: whoever holds the messages may be a new one.
        leaving(state(rows(1..100))) { away ->
            list().performScrollToIndex(40)
            compose.waitForIdle()
            ends.clear()
            away(state(rows(1..105)))
            assertEquals(listOf(false), ends)
        }
    }

    @Test fun whoTypesAsksForNoOlderOnes() = page(state(rows(1..5), Older.Offered)) {
        for (typing in listOf(null, Typing.Many, null, Typing.One("Mira"))) change(shown.copy(typing = typing))
        assertEquals(listOf<ConversationAction>(ConversationAction.LoadOlder), sent)
    }

    /** At the largest text the title has the header alone, in one line, and a reader still has all of it. */
    /** Round 5 (R5-3): a page that could not be loaded says so, keeps its field, and offers to try again where that helps; never "nothing here yet" or a wait. */
    @Test fun aPageThatFailedSaysSoAndOffersToTryAgainWhereThatHelps() {
        page(channel.copy(typing = null, content = Content.Failed(WhyFailed.Open("E_NETWORK"), canRetry = true))) {
            compose.onNode(hasText("The messages could not be loaded.")).assertExists()
            compose.onNode(hasText("You can write now; it is sent later.")).assertExists()
            compose.onNode(hasText("nothing here yet", substring = true, ignoreCase = true)).assertDoesNotExist()
            compose.onNode(hasText("Message #general", substring = true)).assertExists()
            compose.onNode(hasText("Try again") and hasClickAction()).performClick()
            assertEquals(listOf<ConversationAction>(ConversationAction.OpenAgain), sent)
        }
    }

    /** Where trying again cannot help, the page says why without the button, and there is no field to write into. */
    @Test fun aPageThatCannotBeReadHasNoTryAgain() {
        page(channel.copy(typing = null, content = Content.Failed(WhyFailed.FeedRefused, canRetry = false))) {
            compose.onNode(hasText("chat.midgard.example refused this channel’s messages.", substring = true)).assertExists()
            compose.onNode(hasText("Try again")).assertDoesNotExist()
            compose.onNode(hasText("Message #general", substring = true)).assertDoesNotExist()
        }
        page(channel.copy(typing = null, content = Content.Failed(WhyFailed.FeedInvalid, canRetry = false))) {
            compose.onNode(hasText("These messages did not pass Dilla’s check.")).assertExists()
            compose.onNode(hasText("If it stays like this when you open the channel again, tell the host.")).assertExists()
            compose.onNode(hasText("Contact the host") and hasClickAction()).performClick()
            assertEquals("the info page, which names the host", listOf<ConversationAction>(ConversationAction.OpenInfo), sent)
            compose.onNode(hasText("Message #general", substring = true)).assertDoesNotExist()
        }
    }

    /** R5-3-waiting-to-be-let-back-in: out of the conversation with nothing of it here, a turning ring and that it rejoins by itself. */
    @Test fun aPhoneThatIsOutWaitsWithoutAnythingToDo() {
        page(channel.copy(typing = null, content = Content.Rows(emptyList()), field = FieldState.Closed(FieldClosed.WaitsToBeLetIn))) {
            compose.onNode(hasText("This phone is waiting to be let back into this conversation.")).assertExists()
            compose.onNode(hasText("It rejoins by itself. Nobody has to add it. Messages show when it is back in.")).assertExists()
            compose.onNode(hasClickAction() and hasText("Try again")).assertDoesNotExist()
        }
    }

    /** Round 5's three text sizes, each with what the design draws there: the smallest (0.85), the normal one and the large one (1.3). */
    private val roundFiveSizes = listOf(0.85f, 1f, 1.3f)

    /** Round 5 (R5-V-spacing): a conversation's header is 48, 52 and 64 high, its title JetBrains Mono 700; the field 44, 48 and 56, its words in the phone's own face. */
    @Test fun theHeaderAndTheFieldHaveRoundFivesSizes() {
        val titles = listOf(13f, 16f, 22f)
        for ((text, header, field) in roundFiveSizes.zip(listOf(48f to 44f, 52f to 48f, 64f to 56f)) { at, (h, f) -> Triple(at, h, f) }) page(state(rows(1..3)), text = text) {
            assertEquals("the header at text $text", Bars.STATUS + header, list().fetchSemanticsNode().inDp().top, 1f)
            assertEquals("the field at text $text", field, field().fetchSemanticsNode().inDp().height, 1f)
            val title = part(Cast.Channels.general).layout().layoutInput.style
            assertEquals("the title in JetBrains Mono", Fonts.mono to FontWeight.Bold, title.fontFamily to title.fontWeight)
            assertEquals("the title's size at text $text", titles[roundFiveSizes.indexOf(text)], title.fontSize.value, 0.1f)
            val typed = parts().first { node -> SemanticsActions.GetTextLayoutResult in node.config && node.config.getOrNull(SemanticsProperties.Text)?.any { it.text.startsWith("Message #") } == true }.layout().layoutInput.style
            assertNotEquals("the field's words in the phone's own face", Fonts.mono, typed.fontFamily)
        }
    }

    /**
     * Round 5 (R5-B): from the header's line to the first day line one line of the body, 18, 22 and 30 (message-list-top), and as
     * much from the day line to the first group (message-between-groups), when the conversation is scrolled to its beginning.
     */
    @Test fun theTopOfAConversationHasOneLineAbove() {
        for ((text, line) in roundFiveSizes.zip(listOf(18f, 22f, 30f))) page(state(listOf(ConversationRow.Day("monday", "Monday 21 December")) + rows(1..40)), text = text) {
            list().performScrollToIndex(40)
            list().performTouchInput { swipeDown(startY = height * 0.2f, endY = height * 0.9f, durationMillis = 300) }
            compose.waitForIdle()
            val top = list().fetchSemanticsNode().inDp().top
            val day = parts().first { node -> SemanticsActions.GetTextLayoutResult in node.config && node.config.getOrNull(SemanticsProperties.Text)?.any { it.text.equals("Monday 21 December", ignoreCase = true) } == true }.inDp()
            assertEquals("above the first day line at text $text", line, day.top - top, 1f)
            val name = parts().filter { node -> SemanticsActions.GetTextLayoutResult in node.config && node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == mira.name } == true }.minOf { it.inDp().top }
            assertEquals("from the day line to the first group at text $text", line, name - day.bottom, 1f)
        }
    }

    /**
     * Round 5 (R5-1 xxxl, rail-folds-above): up to the large text (1.3) the avatar stands in the rail and the body hangs 68 from the
     * edge; above it the avatar goes into the name's line, its top the top of that line, and the body takes the whole width from the side padding.
     */
    @Test fun aboveTheLargeTextTheAvatarGoesIntoTheNamesLine() {
        fun drawn(words: String) = parts().first { node -> SemanticsActions.GetTextLayoutResult in node.config && node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == words } == true }.inDp()
        for ((text, folds) in listOf(1.3f to false, 1.5f to true, 2f to true)) open("R5-1-conversation-dark-xxxl", text = text) {
            val (name, avatar, body) = listOf(mira.name, "MI", Cast.Messages.packingList).map(::drawn)
            assertTrue("the avatar before the name at text $text: $avatar, $name", avatar.right <= name.left)
            if (folds) {
                assertEquals("the body takes the whole width at text $text", Sizes.listSide.value, body.left, 1f)
                assertEquals("the avatar in the name's line, its top the line's top, at text $text", name.top + Sizes.railAvatarLarge.value / 2, avatar.center.y, 2f)
            } else {
                assertEquals("the body hangs from the rail at text $text", Sizes.railIndentLarge.value, body.left, 1f)
                assertEquals("the name stands over the body", body.left, name.left, 1f)
            }
        }
    }

    /** R5-1-group-measured, at the normal text: the board's nine measures, in dp. */
    @Test fun theMessageGroupHasTheBoardsMeasures() = open("R5-1-group-measured") {
        fun all(words: String) = parts().filter { node -> SemanticsActions.GetTextLayoutResult in node.config && node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == words } == true }.map { it.inDp() }.sortedBy { it.top }
        val name = all(Cast.bjorn.name).first()
        // The quote's text is its tallest line; the quoted name stands in the middle of it.
        val (raid, quoted) = all(Cast.Messages.raidQuestion).let { it.first() to it.last() }
        val troll = all(Cast.Messages.trollTookEverything).single()
        assertEquals("the avatar, 32 round, in the rail", Sizes.listSide.value + Sizes.railAvatar.value / 2, all("BJ").first().center.x, 0.5f)
        assertEquals("the body hangs 58 from the edge", Sizes.railIndent.value, raid.left, 0.5f)
        assertEquals("the time 8 after the name", Sizes.messageNameTime.value, all("19:52").first().left - name.right, 0.5f)
        assertEquals("the body 2 under the name's line", Sizes.messageNameBody.value, raid.top - name.bottom, 0.5f)
        assertEquals("the next message of the group 6 under", Sizes.messageWithinGroup.value, troll.top - raid.bottom, 0.5f)
        assertEquals("the next group a line of the body under", Sizes.messageBetweenGroups.value, all("You").single().top - troll.bottom, 0.5f)
        assertEquals("the quote 3 under the name", Sizes.quoteAbove.value, quoted.top - all(mira.name).single().bottom, 0.5f)
        assertEquals("“Shared by” 4 under the group", Sizes.sharedByAbove.value, all("Shared by ${mira.name}").single().top - all(Cast.Messages.keyUnderTheMat).single().bottom, 0.5f)
    }

    /** R5-2-reply-quotes: a quote stands under the author's name in one line, a long one ends in "…"; a deleted original says so; the strip says what is answered. */
    @Test fun aReplyQuoteStandsUnderTheNameInOneLine() = open("R5-2-reply-quotes") {
        fun laid(words: String) = parts().first { node -> SemanticsActions.GetTextLayoutResult in node.config && node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == words } == true }
        val quote = laid(Cast.Messages.raidTonight)
        val drawn = quote.layout()
        assertEquals("one line, shortened", 1 to true, drawn.lineCount to drawn.isLineEllipsized(0))
        val (name, body) = laid(mira.name).inDp() to laid(Cast.Messages.packingList).inDp()
        assertTrue("under the name, above the body", name.bottom <= quote.inDp().top && quote.inDp().bottom <= body.top)
        assertEquals("a long name in one line", 1, laid(Cast.kariNordmann.name).layout().lineCount)
        compose.onNode(hasText("the original message was deleted")).assertExists()
        assertTrue("${said()}", "Replying to ${Cast.bjorn.name}" in said())
    }

    @Test fun aLongTitleKeepsToOneLine() {
        val name = Cast.Channels.longName
        for ((place, about) in listOf(Place.Channel(name, "Midgard Crew", 5) to "Midgard Crew · 5 members", Place.Group(name, 4) to "4 people")) page(state(rows(1..3)).copy(place = place), 360, 640, text = 2f) {
            val title = stops().single { node -> SemanticsProperties.Heading in node.config && name in node.speech().joinToString() }
            assertTrue("${title.speech()}", about in title.speech().joinToString())
            val drawn = part(name).layout()
            assertEquals("$name in one line, shortened", 1 to true, drawn.lineCount to drawn.isLineEllipsized(0))
            assertTrue("$about is not drawn", parts().none { node -> SemanticsActions.GetTextLayoutResult in node.config && node.config.getOrNull(SemanticsProperties.Text)?.any { about in it.text } == true })
            val first = checkNotNull(parts().first { SemanticsActions.ScrollToIndex in it.config }.inDp())
            assertEquals("the header is 64 high", Bars.STATUS + 64f, first.top, 1f)
        }
    }

    /** Two people can have one name, so at the largest text the handle stands under it, each in one line. */
    @Test fun twoPeopleOfOneNameAreToldApart() {
        val person = mira.copy(name = "Kari Nordmann", handle = "kari.nordmann.of.midgard")
        for ((width, height) in listOf(360 to 640, 412 to 915)) page(state(rows(1..3)).copy(place = Place.Dm(person, "@${person.handle} · online")), width, height, text = 2f) {
            assertTrue("${said()}", "Kari Nordmann, @kari.nordmann.of.midgard · online" in said())
            assertEquals("the name and the handle", listOf(1, 1), listOf("Kari Nordmann", "@${person.handle}").map { part(it).layout().lineCount })
            assertEquals("its end tells them apart", TextOverflow.MiddleEllipsis, part("@${person.handle}").layout().layoutInput.overflow)
            val first = checkNotNull(parts().first { SemanticsActions.ScrollToIndex in it.config }.inDp())
            assertEquals("the header is 92 high", Bars.STATUS + 92f, first.top, 1f)
        }
    }

    /** The name of a server is somebody's words: signs in it that turn the line stay in it. */
    @Test fun theServersNameKeepsToItself() = page(state(rows(1..3)).copy(place = Place.Channel("general", "מידגרד", 5))) {
        val laid = mutableListOf<TextLayoutResult>()
        for (part in parts()) part.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.let { compose.runOnUiThread { it(laid) } }
        assertTrue("${drawn()}", laid.any { it.layoutInput.text.text.startsWith("\u2068מידגרד\u2069 · ") })
    }

    @Test fun halfAPageUpItSaysSo() = page(state(rows(1..99) + ConversationRow.Message(message("long", mira, "20:11", text("rope ".repeat(600)))))) {
        list().performTouchInput { swipeDown(startY = height * 0.2f, endY = height * 0.5f, durationMillis = 2_000) }
        compose.waitForIdle()
        assertTrue("less than half: ${said()}", said().none { "viewing older" in it })
        list().performTouchInput { swipeDown(startY = height * 0.2f, endY = height * 0.7f, durationMillis = 2_000) }
        compose.waitForIdle()
        assertTrue("within the same message: ${seen(1..99)}", seen(1..99).isEmpty())
        assertTrue("${said()}", said().any { "viewing older" in it })
    }

    /** From what is pinned, or from the original of an answer, while the page is open: also to one where they have been before. */
    @Test fun whoeverIsLedToAMessageGoesThere() = page(state(rows(1..300))) {
        fun lead(to: Int, number: Int) = change(state(rows(1..300), startAt = StartAt.Message("m$to", number)))
        lead(150, 1)
        assertTrue("${seen(1..300)}", top(150) != null && top(149) != null && top(151) != null)
        list().performScrollToIndex(0)
        change(state(rows(1..301), startAt = StartAt.Message("m150", 1)))
        assertTrue("a new message leads nowhere: ${seen(1..301)}", top(150) == null)
        lead(150, 2)
        assertTrue("again: ${seen(1..300)}", top(150) != null)
        // It has not come yet: the page waits where it is, and goes once it is there.
        change(state(rows(1..300), Older.Loading, StartAt.Message("m-20", 3)))
        assertTrue("${seen(1..300)}", top(150) != null)
        change(state(rows(-50..300), startAt = StartAt.Message("m-20", 3)))
        assertTrue("${seen(-50..300)}", top(-20) != null)
    }

    private fun ground(at: Int): Int {
        val edge = stops().first { stop -> stop.speech().any { "number $at" in it } }.boundsInRoot
        return painted(parts().first()).getPixel(edge.left.toInt() + 1, edge.top.toInt() + 1)
    }

    /** From a search or a notification, and older than what this phone has loaded: the page opens at the newest, and goes there once it is there. */
    @Test fun itGoesToAMessageThatComesAfterThePage() = page(state(rows(101..200), Older.Loading, StartAt.Message("m50"))) {
        assertEquals(200, seen(1..200).last())
        assertEquals("nothing is tinted before", Colors.ground.toArgb(), ground(200))
        change(state(rows(60..200), Older.Loading, StartAt.Message("m50")))
        assertEquals("not yet", 200, seen(1..200).last())
        change(state(rows(20..200), Older.Loading, StartAt.Message("m50")))
        assertTrue("${seen(1..200)}", top(50) != null && top(49) != null && top(51) != null)
        assertNotEquals(Colors.ground.toArgb(), ground(50))
        assertTrue("${said()}", said().none { "no longer available" in it })
    }

    /** Whoever does something else meanwhile has given it up, and is not taken away from there. */
    @Test fun whoeverGoesOnIsNotLedAwayLater() {
        val waiting = state(rows(101..200), Older.Loading, StartAt.Message("m50"))
        val here = mapOf<String, () -> Unit>(
            "scrolled" to { list().performTouchInput { swipeDown(startY = height * 0.3f, endY = height * 0.6f, durationMillis = 500) } },
            "scrolled by a reader" to { list().performSemanticsAction(SemanticsActions.ScrollBy) { it(0f, -300f) } },
            "wrote" to { field().performTextInput("a") },
        )
        for ((what, act) in here) page(waiting) {
            act()
            compose.waitForIdle()
            compose.mainClock.advanceTimeBy(1_000)
            compose.waitForIdle()
            val before = seen(1..200)
            change(state(rows(20..200), Older.None, StartAt.Message("m50")))
            assertEquals(what, before, seen(1..200))
            assertTrue("$what: ${said()}", said().none { "no longer available" in it })
            // Asked again, it leads there.
            change(state(rows(20..200), Older.None, StartAt.Message("m50", 1)))
            assertTrue("$what: ${seen(1..200)}", top(50) != null)
        }
    }

    /** All has come, and it is not among it. */
    @Test fun aMessageThatNeverComesIsSaidOnce() = page(state(rows(101..200), Older.Loading, StartAt.Message("m50"))) {
        fun told() = said().count { "That message is no longer available" in it }
        assertEquals(0, told())
        val all = state(rows(80..200), Older.None, StartAt.Message("m50"))
        change(all)
        assertEquals("${said()}", 1, told())
        assertEquals("where one was", 200, seen(1..200).last())
        compose.mainClock.advanceTimeBy(20_000)
        compose.waitForIdle()
        assertEquals("${said()}", 0, told())
        change(all.copy(typing = Typing.Many))
        assertEquals(0, told())
        // And when it is asked for again.
        change(state(rows(80..200), Older.None, StartAt.Message("m50", 1)))
        assertEquals(1, told())
    }

    /** What was answered is removed while the answer stands there. */
    @Test fun aQuoteGoesWithItsMessage() {
        fun quoting(line: ReplyLine) = state(rows(1..2) + of(text("agreed")) { it.copy(replyTo = line) })
        page(quoting(ReplyLine.To("Lin", excerptOf("a secret")))) {
            assertTrue("${said()}", said().any { "a secret" in it })
            change(quoting(ReplyLine.Deleted))
            assertTrue("${said()}", said().none { "a secret" in it } && said().any { "the original message was deleted" in it })
        }
    }

    @Test fun theMessageSomebodyWasLedToIsTintedForAMoment() = page(state(rows(1..300), startAt = StartAt.Message("m150"))) {
        val edge = stops().first { stop -> stop.speech().any { "number 150" in it } }.boundsInRoot
        fun ground() = painted(parts().first()).getPixel(edge.left.toInt() + 1, edge.top.toInt() + 1)
        assertNotEquals(Colors.ground.toArgb(), ground())
        compose.mainClock.advanceTimeBy(2_500)
        compose.waitForIdle()
        assertEquals(Colors.ground.toArgb(), ground())
    }

    @Test fun theViewStaysOnTheMessageWhenOlderOnesLoad() = page(state(rows(101..200), Older.Offered)) {
        assertFalse(ConversationAction.LoadOlder in sent)
        list().performScrollToIndex(95)
        compose.waitForIdle()
        assertEquals("once", 1, sent.count { it == ConversationAction.LoadOlder })
        change(state(rows(101..200), Older.Loading))
        val at = seen(101..200).first()
        val before = checkNotNull(top(at))
        change(state(rows(1..200), Older.Offered))
        assertEquals(before, checkNotNull(top(at)), 1f)
        assertEquals("the oldest are far again", 1, sent.count { it == ConversationAction.LoadOlder })
    }

    @Test fun nothingJumpsWhenMessagesComeIn() = page(state(rows(1..100))) {
        val newest = checkNotNull(top(100))
        change(state(rows(1..101)))
        assertEquals("at the bottom the new one is seen", newest, checkNotNull(top(101)), 1f)
        list().performScrollToIndex(40)
        compose.waitForIdle()
        val at = seen(1..101).last()
        val before = checkNotNull(top(at))
        change(state(rows(1..102)))
        assertEquals("further up nothing moves", before, checkNotNull(top(at)), 1f)
        // What somebody writes is seen, wherever they were.
        change(state(rows(1..102) + sending(103)))
        assertTrue("${seen(1..103)}", top(103) != null)
    }

    /** What came while a finger was down stands there once it is up. */
    @Test fun nothingMovesUnderAFinger() = page(state(rows(1..100))) {
        val before = checkNotNull(top(100))
        list().performTouchInput { down(center) }
        change(state(rows(1..101)))
        assertEquals(before, checkNotNull(top(100)), 1f)
        list().performTouchInput { up() }
        compose.waitForIdle()
        assertEquals(before, checkNotNull(top(101)), 1f)
    }

    @Test fun theKeyboardKeepsTheLastMessageInView() = page(state(rows(1..100))) {
        showKeyboard()
        val last = parts().first { node -> node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == "number 100" } == true }
        assertWhole("the last message", last, height = 915)
        assertWhole("the field", field().fetchSemanticsNode(), height = 915)
    }

    @Test fun aThousandRowsAreNotAllBuilt() = page(state(rows(1..1000))) {
        assertTrue("${seen(1..1000).size}", parts().count { node -> node.config.getOrNull(SemanticsActions.CustomActions) != null } < 60)
    }

    /** The lines between them are no messages. How many there are nobody knows while older ones are not here. */
    @Test fun aReaderHearsHowManyMessagesThereAre() {
        fun count() = list().fetchSemanticsNode().asAndroidAsks(compose)?.collectionInfo?.rowCount
        val day = ConversationRow.Day("today", "Today")
        page(state(listOf(ConversationRow.Beginning, day) + rows(1..3) + ConversationRow.New + rows(4..5))) {
            assertEquals(5, count())
            val at = stops().mapNotNull { it.asAndroidAsks(compose)?.collectionItemInfo?.rowIndex }
            assertEquals(listOf(0, 1, 2, 3, 4), at.sorted())
        }
        page(state(rows(1..5), Older.Offered)) { assertEquals(-1, count()) }
    }

    /** Of others it knows the last 50, which is more than come between two looks. Of more it cannot know what is new, and says how many it found. (N4 of 9a's review: the size) */
    @Test fun itKnowsTheLastFiftyMessagesOfOthers() {
        fun heard(kept: Int): String { var words = ""; page(state(rows(1..60))) { change(state(rows(1..kept) + row(61))); words = told() }; return words }
        assertEquals("the 50th is known", "Mira: number 61", heard(11))
        assertEquals("the 51st is not", "11 new messages", heard(10))
    }
    /** An edit that hides its words takes them out of what is said, as a removal does. */
    @Test fun anEditThatHidesItsWordsIsNotHeardWithThem() = page(state(rows(1..3))) {
        change(state(rows(1..3) + of(text("the boss drops a hat"))))
        assertEquals("Mira: the boss drops a hat", told())
        change(state(rows(1..3) + of(text(Span.Plain("the boss drops "), Span.Spoiler("a hat")))))
        assertEquals("", told())
    }
    /** After a long time away hundreds come at once. Whoever is further up stays with what they read. */
    @Test fun hundredsAtOnceMoveNobodyFurtherUp() = page(state(rows(1..300))) {
        list().performScrollToIndex(40)
        compose.waitForIdle()
        val at = seen(1..300).last()
        val before = checkNotNull(top(at))
        change(state(rows(1..800)))
        assertEquals(before, checkNotNull(top(at)), 1f)
        // And while the oldest leave the engine's page, as many as come or not.
        change(state(rows(101..1300)))
        assertEquals(before, checkNotNull(top(at)), 1f)
    }

    @Test fun aNewMessageIsSpokenOnce() {
        fun with(body: MessageBody, change: (MessageRow) -> MessageRow = { it }) = state(rows(1..3) + ConversationRow.Message(change(message("new", mira, "20:12", body))))
        fun heard(state: ConversationState): String {
            var words = ""
            page(state(rows(1..3))) { assertEquals("", told()); change(state); words = told() }
            return words
        }
        assertEquals("Mira: hello", heard(with(text("hello"))))
        assertEquals("Mira: Hidden text", heard(with(text(Span.Spoiler("the end")))))
        assertEquals("nobody is named", "", heard(with(MessageBody.Blocked(null))))
        assertEquals("", heard(with(MessageBody.Deleted())))
        assertEquals("Mira: 2 pictures", heard(with(text("")) { it.copy(files = (1..2).map { at -> FileCard.Picture("$at", PictureRef("$at"), PictureState.Ready) }) }))
        assertEquals("your own you know", "", heard(state(rows(1..3) + row(4, own = true))))
        assertEquals("older ones are not new", "", heard(state(rows(-9..3))))
        page(state(rows(1..3))) {
            change(state(rows(1..4)))
            assertEquals("Mira: number 4", told())
            compose.mainClock.advanceTimeBy(10_000)
            compose.waitForIdle()
            assertEquals("it does not stay for whoever goes through the page", "", told())
        }
    }

    @Test fun nobodyIsSeenTypingWithoutAConnection() {
        page(channel.copy(typing = Typing.One("Mira"))) {
            assertTrue("${said()}", said().any { it == "Mira is typing…" })
            change(channel.copy(typing = Typing.One("Mira"), connection = ConnectionLine.Offline))
            assertTrue("${said()}", said().none { "typing" in it })
        }
    }

    @Test fun whatIsNotThereIsSaid() {
        page(channel.copy(content = Content.Loading(slow = false))) { assertTrue("${said()}", said().any { it == "loading messages…" }) }
        page(channel.copy(content = Content.Loading(slow = true))) { assertTrue("${said()}", said().any { it == "checking with the server…" } && said().any { "Nothing is wrong with your messages." in it }) }
        page(channel.copy(content = Content.WaitsForConnection)) { assertTrue("${said()}", said().any { it == "waiting for the connection…" }) }
        page(state(emptyList()).copy(content = Content.Rows(emptyList(), joinedLater = false))) { assertTrue("${said()}", said().any { it.startsWith("Welcome to #general") && it.endsWith("nothing here yet.") } && said().none { "before this device" in it }) }
        page(channel.copy(content = Content.Rows(emptyList()))) { assertTrue("${said()}", said().any { it == "Messages sent before this device joined are not shown." }) }
        // Nobody is told to write where they may not.
        page(channel.copy(content = Content.WaitsForConnection, field = FieldState.Closed(FieldClosed.ReadOnly("general")))) { assertTrue("${said()}", said().none { "You can write now" in it } && said().any { "checked them with the server" in it }) }
        // Meanwhile a person can write.
        page(channel.copy(content = Content.Loading(slow = true))) { assertWhole("the field", field().fetchSemanticsNode(), keyboard = false, height = 915) }
    }

    @Test fun theHeaderLeadsOn() {
        page(channel) {
            for (name in listOf("Back to Midgard Crew", "Threads", "Channel info and members")) stops().first { it.speech().firstOrNull() == name }.press()
            assertEquals(listOf(ConversationAction.Back, ConversationAction.OpenThreads, ConversationAction.OpenInfo), sent)
        }
        page(channel.copy(place = Place.Dm(mira, "@mira · online"))) {
            for (name in listOf("Back to messages", "Call Mira", "Conversation info")) stops().first { it.speech().firstOrNull() == name }.press()
            assertEquals(listOf(ConversationAction.Back, ConversationAction.Call, ConversationAction.OpenInfo), sent)
        }
        page(channel.copy(place = Place.Group("Sam, Lin", people = 3))) { assertTrue("${said()}", said().any { "Sam, Lin" in it && "3 people" in it }) }
    }

    @Test fun aCallThatWasMissedCanBeReturned() = page(state(rows(1..2) + ConversationRow.MissedCall("call", "19:02"))) {
        assertTrue("${said()}", said().any { it == "Missed call · 19:02" })
        button("Call back").performClick()
        assertEquals(listOf<ConversationAction>(ConversationAction.CallBack("call")), sent)
    }

    @Test fun newsFromElsewhereGoByThemselves() {
        val news = News("n1", mira, "Mira", NewsPlace.Dm, "now")
        page(channel) {
            change(channel.copy(news = news))
            assertEquals("Mira · Direct message", told())
            compose.mainClock.advanceTimeBy(1_000)
            assertTrue(sent.isEmpty())
            compose.mainClock.advanceTimeBy(60_000)
            compose.waitForIdle()
            assertEquals(listOf<ConversationAction>(ConversationAction.NewsGone("n1")), sent)
        }
        page(channel.copy(news = news)) {
            button("Direct message").performClick()
            assertEquals(ConversationAction.OpenNews("n1"), sent.first())
        }
        page(channel.copy(news = news.copy(where = NewsPlace.Channel("loot", "Midgard Crew")))) {
            assertTrue("${said()}", said().any { "Mira" in it && "#loot" in it })
            button("#loot · Midgard Crew").performTouchInput { swipeUp() }
            compose.waitForIdle()
            assertEquals(listOf<ConversationAction>(ConversationAction.NewsGone("n1")), sent)
        }
    }

    /** T-48: under 500 high the header shrinks and the bar of the call has one line. */
    @Test fun aLowWindowLeavesRoomForMessages() {
        val inCall = channel.copy(callBar = CallBar(CallPlace.Room("Lounge", "Midgard Crew"), time = null, CallBarState.Connected))
        fun high(words: String, height: Int): Float { var high = 0f; page(inCall, height = height) { high = stops().first { stop -> stop.speech().any { words in it } }.inDp().height }; return high }
        for (words in listOf("Voice connected", "4 members")) assertTrue(words, high(words, 480) < high(words, 915))
        fun top(height: Int): Float { var top = 0f; page(state(rows(1..50)), height = height) { top = list().fetchSemanticsNode().inDp().top }; return top }
        assertEquals((Sizes.header - Sizes.touchTarget).value, top(915) - top(480), 0.5f)
        page(inCall, height = 480) {
            assertTrue("${said()}", said().any { "general" in it && "4 members" in it })
            assertTrue(list().fetchSemanticsNode().inDp().height >= 200)
        }
    }

    /** T-48: lines of text run at most 72 characters. */
    @Test fun linesAreNotTooLongOnAWidePhone() {
        val words = "word ".repeat(60).trim()
        page(state(listOf(ConversationRow.Message(message("long", mira, "20:11", text(words))))), width = 915, height = 412) {
            val layout = part(words).layout()
            assertTrue(layout.lineCount > 1)
            for (line in 0 until layout.lineCount) assertTrue(layout.getLineEnd(line) - layout.getLineStart(line) <= 73)
            assertTrue("and use the room", layout.getLineEnd(0) > 60)
        }
    }

    @Test fun whatIsDoneWithAMessageSaysWithWhich() = page(state(rows(1..3))) {
        val second = stops().first { stop -> stop.speech().any { "number 2" in it } }
        compose.runOnUiThread { second.config[SemanticsActions.CustomActions].first().action() }
        assertEquals(listOf<ConversationAction>(ConversationAction.Act("m2", MessageAction.OpenActions)), sent)
    }

    private fun drawn() = parts().filter { it.config.getOrNull(SemanticsActions.GetTextLayoutResult) != null }.flatMap { it.config.getOrNull(SemanticsProperties.Text).orEmpty() }.map { it.text }
    private fun of(body: MessageBody, change: (MessageRow) -> MessageRow = { it }) = ConversationRow.Message(change(message("new", mira, "20:12", body)))

    /** Of a newer Dilla: with nothing in its place it would look like a message without a text. */
    @Test fun whatIsUnknownHasAWord() {
        val words = "something this app cannot show"
        for (body in listOf(text(""), MessageBody.Text(emptyList()), MessageBody.Blocked(shown = text(" ")))) page(state(rows(1..3) + of(body))) {
            assertTrue("$body: ${drawn()}", words in drawn())
            assertTrue("${said()}", said().any { "Mira, 20:12" in it && words in it })
        }
        page(state(rows(1..3) + of(text("")) { it.copy(files = listOf(FileCard.Picture("p", PictureRef("p"), PictureState.Ready))) })) { assertFalse("a picture is something", words in drawn()) }
        page(state(rows(1..3))) { change(state(rows(1..3) + of(text("")))); assertEquals("Mira: $words", told()) }
    }

    /** What this phone does not have may still be there. */
    @Test fun aMissingOriginalIsNotSaidToBeDeleted() {
        for ((reply, words) in listOf(ReplyLine.Missing to "the original message cannot be shown here", ReplyLine.Deleted to "the original message was deleted")) page(state(rows(1..3) + of(text("agreed")) { it.copy(replyTo = reply) })) {
            assertTrue("${drawn()}", words in drawn())
            assertTrue("${said()}", said().any { "agreed" in it && words in it })
            val (at, from) = parts().first { part -> part.config.getOrNull(SemanticsProperties.Text)?.any { it.text == words } == true }.boundsInRoot.center to list().fetchSemanticsNode().boundsInRoot.topLeft
            list().performTouchInput { click(at - from) }
            compose.waitForIdle()
            assertTrue("a finger opens nothing either", sent.isEmpty())
            assertTrue("it leads nowhere", stops().flatMap { it.config.getOrNull(SemanticsActions.CustomActions).orEmpty() }.none { "original" in it.label })
        }
    }

    @Test fun whatIsFromTheArchiveIsOnlyHeard() = page(state(rows(1..3) + of(text("agreed")) { it.copy(marks = setOf(MessageMark.FromArchive)) })) {
        assertTrue("${said()}", said().any { "agreed" in it && "From your archive" in it })
        assertTrue("${drawn()}", drawn().none { "archive" in it })
    }

    @Test fun whoeverTypesMovesNobodyWhoReads() = page(state(rows(1..100))) {
        val typing = { count: Int, name: Typing? -> state(rows(1..count)).copy(typing = name) }
        change(typing(100, Typing.One("Mira")))
        assertTrue("${said()}", said().any { it == "Mira is typing…" })
        change(typing(100, null))
        // Under a finger at the newest.
        val newest = checkNotNull(top(100))
        list().performTouchInput { down(center) }
        change(typing(100, Typing.One("Mira")))
        assertEquals(newest, checkNotNull(top(100)), 1f)
        list().performTouchInput { up() }
        compose.waitForIdle()
        assertTrue("at the bottom it is seen once the finger is up", said().any { it == "Mira is typing…" })
        list().performScrollToIndex(40)
        compose.waitForIdle()
        val at = seen(1..100).last()
        val before = checkNotNull(top(at))
        for (name in listOf(null, Typing.Many, Typing.One("Mira ".repeat(12)), null)) { change(typing(100, name)); assertEquals("$name", before, checkNotNull(top(at)), 1f) }
        change(typing(101, Typing.Many))
        assertEquals(before, checkNotNull(top(at)), 1f)
    }

    /** A name of 64 characters must not push out what the line says. */
    @Test fun aLongNameLeavesTheLineItsWords() = page(state(rows(1..3)).copy(typing = Typing.One("M".repeat(64)))) {
        assertTrue("${said()}", said().any { it == "M".repeat(24) + "… is typing…" })
    }

    @Test fun whatOthersWriteIsHeardWhateverStandsLast() {
        val unsent = row(50, own = true).let { it.copy(message = it.message.copy(marks = setOf(MessageMark.NotSent))) }
        page(state(rows(1..3) + unsent)) {
            change(state(rows(1..4) + unsent))
            assertEquals("Mira: number 4", told())
            compose.mainClock.advanceTimeBy(10_000)
            change(state(rows(1..4)))
            assertEquals("what was there is not new once the unsent one is discarded", "", told())
            change(state(rows(1..4) + row(5, own = true) + row(6)))
            assertEquals("Mira: number 6", told())
            change(state(rows(1..4) + row(5, own = true) + rows(6..8) + row(9, own = true)))
            assertEquals("2 new messages", told())
        }
        page(state(emptyList())) { change(state(rows(1..1))); assertEquals("the first of all", "Mira: number 1", told()) }
        page(state(emptyList()).copy(content = Content.Loading(slow = false))) { change(state(rows(1..5))); assertEquals("what was there before is not new", "", told()) }
        page(state(listOf(row(5, own = true)))) { change(state(rows(1..4) + row(5, own = true))); assertEquals("older ones are not new", "", told()) }
        // Who removes a message removes what is said of it.
        page(state(rows(1..3))) {
            change(state(rows(1..3) + of(text("a secret"))))
            assertEquals("Mira: a secret", told())
            change(state(rows(1..3) + of(MessageBody.Deleted())))
            assertEquals("", told())
        }
    }

    @Test fun whoeverHearsThePageIsToldThatItTakesLonger() {
        page(channel.copy(content = Content.Loading(slow = false))) { assertEquals("loading messages…", told()); change(channel.copy(content = Content.Loading(slow = true))); assertEquals("checking with the server…", told()) }
        page(channel.copy(content = Content.Loading(slow = true))) { assertEquals("the page says it already", "", told()) }
    }

    /** While the page is put away under another, messages come below the place where somebody was. */
    @Test fun thePlaceIsAMessageAndNotANumber() {
        fun of(count: Int) = state(rows(1..60) + ConversationRow.New + rows(61..count), startAt = StartAt.New)
        leaving(of(100)) { away ->
            list().performScrollToIndex(50)
            compose.waitForIdle()
            val at = seen(1..100).last()
            val before = checkNotNull(top(at))
            away(of(105))
            assertEquals(before, checkNotNull(top(at)), 1f)
            button("viewing older messages").performClick()
            compose.waitForIdle()
            away(of(110))
            assertEquals("at the newest it stays at the newest, and does not open at the line again", 110, seen(1..110).last())
        }
    }
    /** The page goes under another one, and comes back as the state that `away` is given. */
    private fun leaving(start: ConversationState, test: (away: (ConversationState) -> Unit) -> Unit) {
        var isThere by mutableStateOf(true)
        shown = start
        sent.clear()
        ends.clear()
        show({ val kept = rememberSaveableStateHolder(); if (isThere) kept.SaveableStateProvider("page") { ConversationScreen(shown) { _, action -> take(action) } } }) {
            test { back -> compose.runOnIdle { isThere = false }; compose.waitForIdle(); compose.runOnIdle { shown = back; isThere = true }; compose.waitForIdle() }
        }
    }

    /** What was written on one's own computer meanwhile, or stood there before, takes nobody away from what they read. */
    @Test fun onlyWhatIsSentFromHereLeadsToTheNewest() = page(state(rows(1..100) + sending(101) + sending(102))) {
        list().performScrollToIndex(40)
        compose.waitForIdle()
        val at = seen(1..100).last()
        val before = checkNotNull(top(at))
        change(state(rows(1..100) + sending(101)))
        assertEquals("discarded", before, checkNotNull(top(at)), 1f)
        change(state(rows(1..100) + row(101, own = true) + row(103, own = true)))
        assertEquals("written elsewhere", before, checkNotNull(top(at)), 1f)
    }

    @Test fun whatComesOutOfSightIsShown() = page(state(rows(1..99) + ConversationRow.Message(message("long", mira, "20:11", text("rope ".repeat(150)))))) {
        list().performTouchInput { swipeDown(startY = centerY, endY = centerY + 260f, durationMillis = 800) }
        compose.waitForIdle()
        assertTrue("a little way up nothing says so", said().none { "viewing older" in it })
        change(state(rows(1..99) + ConversationRow.Message(message("long", mira, "20:11", text("rope ".repeat(150)))) + row(101)))
        assertTrue("${said()}", said().any { "viewing older" in it })
    }

    @Test fun olderOnesThatDidNotComeAreAskedForByAPerson() = page(state(rows(1..5), Older.Failed)) {
        assertEquals(emptyList<ConversationAction>(), sent)
        assertTrue("${said()}", said().none { "loading" in it })
        assertEquals("it did not fail just now", "", told())
        assertEquals(-1, list().fetchSemanticsNode().asAndroidAsks(compose)?.collectionInfo?.rowCount)
        button("Try again").performClick()
        assertEquals(listOf<ConversationAction>(ConversationAction.LoadOlder), sent)
    }

    @Test fun nothingOfAMessageIsPrinted() {
        val printed = "${channel.copy(news = News("n1", mira, "Mira", NewsPlace.Channel("loot", "Midgard Crew"), "now"))} ${ConversationAction.Act("m1", MessageAction.OpenActions)}"
        for (text in listOf("raid tonight", "Mira", "Björn", "general", "Midgard", "loot")) assertFalse("$text in $printed", text in printed)
    }

    /** It has its own line above the field: the list ends higher while it is there, and lower again after it. */
    @Test fun whoTypesTakesALineBelowTheList() = page(state(rows(1..100))) {
        fun high() = list().fetchSemanticsNode().inDp().height
        val (before, newest) = high() to checkNotNull(top(100))
        change(shown.copy(typing = Typing.One("Mira")))
        val line = stops().first { it.speech().firstOrNull() == "Mira is typing…" }
        assertEquals(before - Sizes.typingLineHeight.value, high(), 0.5f)
        assertEquals("the newest rises with it", newest - Sizes.typingLineHeight.value * line.density, checkNotNull(top(100)), 1f)
        assertTrue("below the list", line.inDp().top >= list().fetchSemanticsNode().inDp().bottom - 0.5f)
        change(shown.copy(typing = null))
        assertEquals(before, high(), 0.5f)
        assertEquals(newest, checkNotNull(top(100)), 1f)
    }

    @Test fun whoTypesIsSeenAlsoWhereNothingWasWritten() {
        for (joinedLater in listOf(true, false)) page(channel.copy(content = Content.Rows(emptyList(), joinedLater = joinedLater), typing = Typing.Many)) { assertTrue("${said()}", "Several people are typing…" in said()) }
    }

    /** The place where the first message will come, as one stop. */
    @Test fun whereNobodyHasWrittenItSaysWhatThisIs() {
        val empty = Content.Rows(emptyList(), joinedLater = false)
        for ((place, words) in listOf(
            Place.Channel("general", "Midgard Crew", 5) to "Welcome to #general, This is where the channel begins., nothing here yet.",
            Place.Dm(mira, "@mira · online") to "Mira, @mira, This is the start of your conversation.",
            Place.Group("Sam, Lin", people = 3) to "Sam, Lin, This is the start of your conversation.",
        )) page(channel.copy(place = place, content = empty, typing = null)) {
            assertEquals("${said()}", 1, said().count { it == words })
            assertTrue("above the field", stops().first { it.speech().joinToString() == words }.inDp().bottom > content.height / 2f / content.resources.displayMetrics.density)
        }
        // It stays above the first message, in a channel and with a person.
        page(state(listOf(ConversationRow.Beginning) + rows(1..1)).copy(place = Place.Dm(mira, "online"))) { assertTrue("${said()}", said().any { "This is the start of your conversation." in it }) }
    }

    @Test fun olderOnesThatFailAreToldOnceAndMoveNothing() = page(state(rows(1..100), Older.Loading)) {
        list().performScrollToIndex(99)
        compose.waitForIdle()
        val at = seen(1..100).last()
        val before = checkNotNull(top(at))
        change(state(rows(1..100), Older.Failed))
        assertEquals("Older messages could not be loaded.", told())
        assertEquals(before, checkNotNull(top(at)), 1f)
        assertTrue("${said()}", "Older messages could not be loaded." in said())
        assertEquals("nobody asked", 0, sent.count { it == ConversationAction.LoadOlder })
        // Pulled again and again at the top it is not asked for.
        list().performTouchInput { swipeDown() }
        compose.waitForIdle()
        assertEquals(0, sent.count { it == ConversationAction.LoadOlder })
        list().performScrollToIndex(0)
        compose.waitForIdle()
        assertEquals(0, sent.count { it == ConversationAction.LoadOlder })
        list().performScrollToIndex(100)
        compose.waitForIdle()
        assertEquals("whoever comes back asks", 1, sent.count { it == ConversationAction.LoadOlder })
    }

    @Test fun whoHasLeftCannotBeCalled() = page(channel.copy(place = Place.Dm(mira, "@mira · online"), field = FieldState.Closed(FieldClosed.HasLeft("Mira")))) {
        assertTrue("${said()}", "Mira has left. You can read this conversation, but no longer write in it." in said())
        assertTrue("${said()}", said().none { "Call" in it || "online" in it } && "Mira, @mira" in said())
    }

    @Test fun whoIsLetBackInIsToldSo() {
        val out = state(rows(1..3)).copy(field = FieldState.Closed(FieldClosed.WaitsToBeLetIn))
        page(out) {
            assertTrue("${said()}", said().any { it.startsWith("This phone is waiting to be let back into this conversation.") } && "You can write here again when this phone is back in." in said())
            assertEquals("", told())
            change(out.copy(field = channel.field))
            assertEquals("This phone is back in. You can write here again.", told())
        }
        page(state(rows(1..3)).copy(field = FieldState.Closed(FieldClosed.TimedOut("21:30")))) { change(shown.copy(field = channel.field)); assertEquals("after another reason nobody was out", "", told()) }
    }

    @Test fun whatFailsIsToldOnce() {
        fun failed(at: Int, vararg marks: MessageMark) = row(at, own = true).let { it.copy(message = it.message.copy(marks = marks.toSet())) }
        fun notDeleted(at: Int) = row(at, own = true).let { it.copy(message = it.message.copy(changes = listOf(Change("x1", MessageActionKind.Delete, ChangeStep.Failed)))) }
        page(state(rows(1..3) + sending(4) + sending(5))) {
            assertEquals("", told())
            change(state(rows(1..3) + failed(4, MessageMark.NotSent) + sending(5)))
            assertEquals("not sent", told())
            compose.mainClock.advanceTimeBy(10_000)
            change(state(rows(1..3) + failed(4, MessageMark.NotSent) + row(5, own = true)))
            assertEquals("what is known is not told again", "", told())
            change(state(rows(1..3) + sending(4) + row(5, own = true)))
            change(state(rows(1..3) + failed(4, MessageMark.NotSent) + row(5, own = true)))
            assertEquals("after another try it is", "not sent", told())
            change(state(rows(1..3) + row(5, own = true)))
            assertEquals("given up", "", told())
        }
        page(state(rows(1..3) + row(4, own = true))) { change(state(rows(1..3) + notDeleted(4))); assertEquals("Delete · not saved", told()) }
        page(state(rows(1..3) + sending(4) + row(5, own = true))) { change(state(rows(1..3) + failed(4, MessageMark.NotSent) + notDeleted(5))); assertEquals("2 failed", told()) }
        page(state(rows(1..3) + failed(4, MessageMark.NotSent))) {
            assertEquals("what had failed before is not news", "", told())
            change(state(listOf(notDeleted(-1)) + rows(1..3) + failed(4, MessageMark.NotSent)))
            assertEquals("nor in older ones", "", told())
        }
    }

    /** With a call, files, an answer and four lines there is just room for the whole call bar. Somebody who types may not take it away, nor move anything else. */
    @Test fun whoTypesMovesNothingButTheList() {
        val open = channel.field as FieldState.Open
        val files = listOf("map.jpg", "sunset.jpg").map { FileCard.Upload(it, it, PictureRef(it), UploadStep.Ready("2 MB"), isCleaned = true, kind = UploadKind.Picture) }
        val names = listOf(Typing.One("Mira"), Typing.One("Nameaslongasnamescangetas"), Typing.Many)
        for ((text, lines) in listOf(1f to 4, 1f to 1, 2f to 1)) for (withFiles in listOf(true, false)) for (keyboard in listOf(0, KEYBOARD, 280)) for (up in listOf(false, true)) {
            val field = open.copy(text = List(lines) { "line $it" }.joinToString("\n"), reply = ReplyLine.To("Mira", excerptOf("send me the map")), files = if (withFiles) files else emptyList(), mostFiles = 10)
            page(state(rows(1..100)).copy(typing = null), 360, 640, text, keyboard) {
                if (up) { list().performScrollToIndex(60); compose.waitForIdle() }
                change(shown.copy(callBar = CallBar(CallPlace.Room("Lounge", "Midgard Crew"), null, CallBarState.Connected), field = field))
                val where = "at $text, $lines lines, files $withFiles, a keyboard of $keyboard, up $up"
                fun places() = listOf("Voice connected", "Back to", "Send", "Cancel reply").associateWith { words ->
                    compose.onAllNodes(hasText(words, substring = true) or hasContentDescription(words, substring = true)).fetchSemanticsNodes().filter { it.layoutInfo.isPlaced && it.boundsInRoot.height > 0 }.map { it.boundsInRoot }
                }
                fun read() = (1..100).mapNotNull { at -> top(at)?.let { at to it } }.toMap()
                val (before, reads) = places() to read()
                for (typing in names + null) {
                    change(shown.copy(typing = typing))
                    compose.mainClock.advanceTimeBy(500)
                    assertEquals("$where, $typing", before, places())
                    if (up) for ((at, y) in read()) reads[at]?.let { assertEquals("$where, $typing, number $at", it, y, 1f) }
                    if (typing is Typing.One) stops().firstOrNull { it.speech().any { words -> "is typing" in words } }?.let { assertTrue("$where: one line, ${it.inDp()}", it.inDp().height < 22 * text + 1) }
                }
            }
        }
    }

    /** Whatever makes it low. But whoever has gone up to read something keeps that. */
    @Test fun theNewestStandAsLinesOnlyForWhoIsThere() {
        val open = channel.field as FieldState.Open
        val names = List(4) { Suggestion.Someone(mira.copy(id = idOf("m$it"))) }
        val field = open.copy(text = "ask @mi", reply = ReplyLine.To("Mira", excerptOf("send me the map")), suggestions = names)
        for (up in listOf(false, true)) page(state(rows(1..100)).copy(field = open), 360, 640, 2f, KEYBOARD) {
            if (up) { list().performScrollToIndex(60); compose.waitForIdle() }
            val at = seen(1..100)
            change(shown.copy(field = field))
            val isList = compose.onAllNodes(hasScrollToIndexAction()).fetchSemanticsNodes().any { it.layoutInfo.isPlaced }
            assertEquals("up $up", up, isList)
            if (up) assertTrue("what was read is there: ${seen(1..100)} of $at", seen(1..100).any { it in at }) else assertTrue("${said()}", said().any { it.endsWith("number 100") })
            change(shown.copy(field = open))
            assertEquals("and all is as it was", at, seen(1..100))
        }
    }

    @Test fun whoIsBackInIsToldOnlyThen() {
        val out = state(rows(1..3)).copy(field = FieldState.Closed(FieldClosed.WaitsToBeLetIn))
        page(out) {
            change(out.copy(field = channel.field))
            assertEquals("This phone is back in. You can write here again.", told())
            compose.mainClock.advanceTimeBy(10_000)
            change(shown.copy(field = FieldState.Closed(FieldClosed.TimedOut("21:30"))))
            change(shown.copy(field = channel.field))
            assertEquals("this time nobody was out", "", told())
        }
    }
}
