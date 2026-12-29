package chat.dilla.gallery

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTouchInput
import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationRow
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationSheet
import chat.dilla.conversation.ConversationState
import chat.dilla.gallery.Written.message
import chat.dilla.gallery.Written.text
import chat.dilla.gallery.Written.unsent
import chat.dilla.model.Editing
import chat.dilla.model.Emoji
import chat.dilla.model.FieldState
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageActionKind
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageMark
import chat.dilla.model.MessageRow
import chat.dilla.model.Reaction
import chat.dilla.model.Reactor
import chat.dilla.model.ReplyLine
import chat.dilla.model.Span
import java.time.Duration
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.robolectric.shadows.ShadowSystemClock

/** What is offered for a message that a finger is held on. */
class HeldMessageTest : OnPhone(conversation) {
    private val mira = Cast.mira.person()
    private val bjorn = Cast.bjorn.person()
    private val ada = Cast.ada.person()
    private val thumbsUp = Emoji.Sign("👍", Cast.Reactions.thumbsUp)
    private val party = Emoji.Sign("🎉", Cast.Reactions.party)
    private val sent = mutableListOf<ConversationAction>()
    private var shown by mutableStateOf(channel)
    /** What the app does with each action, after it is noted. */
    private var answer: (ConversationAction) -> Unit = {}
    private fun with(vararg rows: MessageRow, sheet: ConversationSheet? = null) = channel.copy(typing = null, content = Content.Rows(rows.map { ConversationRow.Message(it) }), sheet = sheet)
    private fun row(id: String, words: String = "text of $id") = message(id, ada, "20:11", text(words))
    private fun page(state: ConversationState, text: Float = 1f, test: () -> Unit) {
        shown = state
        sent.clear()
        answer = {}
        show({ ConversationScreen(shown) { _, action -> if (action !is ConversationAction.AtNewest) { sent += action; answer(action) } } }, text = text, test = test)
    }
    private fun change(to: ConversationState) { compose.runOnIdle { shown = to }; compose.waitForIdle() }
    private fun tap(name: String) = compose.onNode((hasText(name) or hasContentDescription(name)) and hasClickAction()).performClick()
    private fun isThere(words: String) = compose.onAllNodes(hasText(words, substring = true) or hasContentDescription(words, substring = true)).fetchSemanticsNodes().any { it.layoutInfo.isPlaced }
    private fun sheet() = compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsProperties.PaneTitle)).fetchSemanticsNodes().map { it.config[SemanticsProperties.PaneTitle] }

    @Test fun theSheetKeepsItsMessageWhenTheListMoves() = page(with(row("a"), row("b"), row("c"))) {
        val actions = ConversationSheet.Actions("b", recent)
        compose.onNode(hasText("text of b", substring = true)).performTouchInput { longClick() }
        assertEquals(listOf<ConversationAction>(ConversationAction.Act("b", MessageAction.OpenActions)), sent)
        change(shown.copy(sheet = actions))
        assertEquals(listOf("Message actions"), sheet())
        change(with(row("x"), row("y"), row("a"), row("b"), sheet = actions))
        sent.clear()
        tap("Delete")
        assertEquals(listOf<ConversationAction>(ConversationAction.Act("b", MessageAction.Do(MessageActionKind.Delete))), sent)
        change(shown.copy(sheet = ConversationSheet.AskDelete("b")))
        assertEquals(listOf("Delete this message?"), sheet())
        sent.clear()
        tap("Delete")
        assertEquals(listOf<ConversationAction>(ConversationAction.Delete("b")), sent)
    }

    /** It is gone, or somebody has deleted it, or its last reaction was taken back: there is nothing left to press. */
    @Test fun aSheetGoesWithItsMessage() {
        val reacted = row("b").copy(reactions = listOf(Reaction(thumbsUp, 1, yours = false, listOf(Reactor(mira, isYou = false)))))
        for (sheet in listOf(ConversationSheet.Actions("b", recent), ConversationSheet.AskDelete("b"), ConversationSheet.WhoReacted("b", thumbsUp))) {
            for (after in listOf(arrayOf(row("a")), arrayOf(row("a"), reacted.copy(body = MessageBody.Deleted, reactions = emptyList(), actions = emptyList())))) {
                page(with(row("a"), reacted, sheet = sheet)) {
                    assertEquals("$sheet", 1, sheet().size)
                    sent.clear()
                    change(with(*after, sheet = sheet))
                    assertEquals("$sheet", emptyList<String>(), sheet())
                    assertEquals("$sheet", emptyList<ConversationAction>(), sent)
                }
            }
        }
    }

    @Test fun twoQuickTapsInTheSheetAreOne() = page(with(row("a"), sheet = ConversationSheet.Actions("a", recent))) {
        repeat(2) { compose.onNode(hasContentDescription("React with party")).performTouchInput { click() } }
        assertEquals("a second one would take it away again", listOf<ConversationAction>(ConversationAction.Act("a", MessageAction.React(party))), sent)
    }

    /** Which message it is about is seen and heard, and what is hidden in it is not. */
    @Test fun theSheetSaysWhichMessage() {
        page(with(row("a", "in. I bring the good shields"), sheet = ConversationSheet.Actions("a", recent))) { assertTrue(isThere("Ada: in. I bring the good shields")) }
        page(with(message("a", mira, "20:11", text(Span.Plain("the boss is "), Span.Spoiler("a troll"))), sheet = ConversationSheet.Actions("a", recent))) {
            assertTrue(isThere("Hidden text"))
            assertTrue("nothing of it", !isThere("a troll"))
        }
    }

    @Test fun whatIsNotSentAndWhoMayNotWriteHaveLittleToChoose() {
        val quiet = listOf(MessageActionKind.CopyText, MessageActionKind.MarkUnread, MessageActionKind.Report)
        for ((actions, words) in listOf(unsent to listOf("Copy text", "Retry", "Discard"), quiet to listOf("Copy text", "Mark unread", "Report this message"))) {
            page(with(row("a").copy(actions = actions), sheet = ConversationSheet.Actions("a", recent))) {
                assertEquals(words, compose.onAllNodes(hasClickAction()).fetchSemanticsNodes().filter { it.layoutInfo.isPlaced }.mapNotNull { it.config.getOrNull(SemanticsProperties.Text)?.joinToString() }.filter { said -> words.any { it.equals(said, ignoreCase = true) } }.map { said -> words.first { it.equals(said, ignoreCase = true) } })
                assertTrue("no row to react with", !isThere("React with"))
            }
        }
    }

    private fun by(count: Int, vararg people: Reactor) = Reaction(thumbsUp, count, yours = people.any { it.isYou }, people.toList())
    private val you = Reactor(ada, isYou = true)
    private val her = Reactor(mira, isYou = false)
    private val him = Reactor(bjorn, isYou = false)

    @Test fun whoReactedIsSaidAsFarAsItIsKnown() {
        val cases = listOf(
            by(1, you) to listOf("You reacted with 👍"),
            by(1, her) to listOf("Mira reacted with 👍"),
            by(2, you, her) to listOf("Mira and you reacted with 👍"),
            by(3, you, her, him) to listOf("Mira, Björn and you reacted with 👍"),
            by(7, you, her, him) to listOf("Mira, Björn and 5 others reacted with 👍", "and 4 more"),
            by(4) to listOf("and 4 more"),
            // Once the engine knows everybody.
            by(4, you, her, him, Reactor(Cast.lin.person(), isYou = false)) to listOf("Mira, Björn and 2 others reacted with 👍", "Lin"),
        )
        for ((reaction, words) in cases) {
            page(with(row("a").copy(reactions = listOf(reaction)), sheet = ConversationSheet.WhoReacted("a", thumbsUp))) {
                assertEquals(listOf("Who reacted"), sheet())
                for (word in words) assertTrue("$word: ${said()}", isThere(word))
                if (reaction.people.size == reaction.count) assertTrue("nobody is left out", !isThere("more"))
                if (reaction.people.isEmpty()) assertTrue("nobody is named", !isThere("reacted with"))
            }
        }
    }

    /** One begins with what was held, and can go on to the others. */
    @Test fun everyReactionCanBeLookedAt() = page(with(row("a").copy(reactions = listOf(by(2, you, her), Reaction(party, 1, yours = false, listOf(him)))), sheet = ConversationSheet.WhoReacted("a", party))) {
        assertTrue(isThere("Björn reacted with 🎉"))
        tap("Thumbs up, 2 reactions, including yours")
        assertTrue("${said()}", isThere("Mira and you reacted with 👍"))
        assertEquals("only looked at", emptyList<ConversationAction>(), sent)
        // The one that is looked at is taken back meanwhile.
        change(with(row("a").copy(reactions = listOf(Reaction(party, 1, yours = false, listOf(him)))), sheet = shown.sheet))
        assertTrue("${said()}", isThere("Björn reacted with 🎉"))
    }

    @Test fun aChangeThatWasNotSavedIsNotThrownAwayInPassing() {
        val field = channel.field as FieldState.Open
        page(with(row("a")).copy(field = field.copy(text = "the good shields", editing = Editing.Failed("E_NETWORK"), writing = 1), sheet = ConversationSheet.AskThrowAway(1))) {
            assertEquals(listOf("Throw your change away?"), sheet())
            tap("Keep writing")
            assertEquals(listOf<ConversationAction>(ConversationAction.CloseSheet), sent)
            sent.clear()
            tap("Throw away")
            assertEquals(listOf<ConversationAction>(ConversationAction.ThrowChangeAway(1)), sent)
            val asked = shown
            change(asked.copy(field = field.copy(text = "another change", editing = Editing.Failed("E_NETWORK"), writing = 3)))
            assertEquals("that is about another change", emptyList<String>(), sheet())
            change(asked)
            // Somebody has deleted the message meanwhile, and the draft is back: the question is about nothing.
            change(shown.copy(field = field.copy(text = "a draft", writing = 2)))
            assertEquals(emptyList<String>(), sheet())
        }
    }

    /** What is drawn for the eye stands beside what is said, and a reader passes it by. */
    private fun isDrawn(words: String) = parts().any { node -> node.layoutInfo.isPlaced && node.isHidden && node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == words } == true }
    private fun failed(change: String, what: MessageActionKind) = MessageMark.NotSaved(change, what)

    /** A removal, a reaction or a pin that did not arrive is said at the message, and can be tried again. */
    @Test fun whatDidNotArriveIsSaidAtTheMessage() {
        // Also at one that this device cannot read.
        for (body in listOf(text("text of a"), MessageBody.Unreadable)) {
            page(with(row("a").copy(body = body, marks = setOf(MessageMark.Saving)))) {
                assertTrue("$body: ${said()}", said().any { "saving…" in it })
                assertTrue("$body: it is seen", isDrawn("saving…"))
            }
            page(with(row("a").copy(body = body, marks = setOf(failed("change 1", MessageActionKind.Delete))))) {
                assertTrue("$body: ${said()}", said().any { "Delete · not saved" in it })
                assertTrue("$body: it is seen", isDrawn("Delete · not saved"))
                assertTrue("it is no message that was not sent", !isThere("not sent"))
                tap("retry")
                tap("discard")
                assertEquals("a quick tap on the other is none", 1, sent.size)
                later()
                tap("discard")
                assertEquals(listOf<ConversationAction>(ConversationAction.Act("a", MessageAction.RetryChange("change 1")), ConversationAction.Act("a", MessageAction.DiscardChange("change 1"))), sent)
            }
        }
    }

    /** Two changes of one message have failed. What a person gives up is the one that they read, and never the message. */
    @Test fun eachFailedChangeIsGivenUpByItself() {
        val waiting = mutableListOf("change 1" to MessageActionKind.Pin, "change 2" to MessageActionKind.Delete)
        fun now() = row("a").copy(marks = waiting.take(1).map { (id, what) -> failed(id, what) }.toSet())
        fun start() = page(with(now())) {
            answer = { action ->
                val change = ((action as ConversationAction.Act).action as MessageAction.DiscardChange).id
                waiting.removeAll { it.first == change }
                shown = with(now())
            }
            assertTrue("${said()}", said().any { "Pin · not saved" in it })
            compose.onNode(hasText("discard") and hasClickAction()).performTouchInput { click(); advanceEventTime(80); click() }
            compose.waitForIdle()
            assertEquals("two quick taps are one", listOf<ConversationAction>(ConversationAction.Act("a", MessageAction.DiscardChange("change 1"))), sent)
            assertTrue("the other is there and says what it is: ${said()}", said().any { "Delete · not saved" in it })
            assertTrue("and so is the message", isThere("text of a"))
            ShadowSystemClock.advanceBy(Duration.ofMillis(700))
            tap("discard")
            assertEquals("a slower second tap was meant for the first", 1, sent.size)
            later()
            tap("discard")
            assertEquals(ConversationAction.Act("a", MessageAction.DiscardChange("change 2")), sent.last())
            assertTrue("nothing failed is left: ${said()}", !isThere("not saved"))
        }
        start()
    }

    /** The app may need longer than that: whoever taps again as the next one comes has not read it. */
    @Test fun theNextChangeIsReadBeforeItCanBeGivenUp() = page(with(row("a").copy(marks = setOf(failed("change 1", MessageActionKind.Edit))))) {
        tap("discard")
        ShadowSystemClock.advanceBy(Duration.ofSeconds(3))
        change(with(row("a").copy(marks = setOf(failed("change 2", MessageActionKind.Edit)))))
        ShadowSystemClock.advanceBy(Duration.ofMillis(300))
        tap("discard")
        assertEquals(1, sent.size)
        later()
        tap("discard")
        assertEquals(ConversationAction.Act("a", MessageAction.DiscardChange("change 2")), sent.last())
    }

    /** One's own message that was not sent is given up as itself, and a change by its own id. */
    @Test fun aChangeIsNotItsMessage() = page(with(row("a").copy(marks = setOf(MessageMark.NotSent, failed("change 1", MessageActionKind.Edit)), actions = unsent))) {
        assertTrue("${said()}", isThere("not sent") && !isThere("not saved · "))
        tap("discard")
        change(with(row("a").copy(marks = setOf(failed("change 1", MessageActionKind.Edit)))))
        later()
        tap("discard")
        assertEquals(listOf<ConversationAction>(ConversationAction.Act("a", MessageAction.Do(MessageActionKind.Discard)), ConversationAction.Act("a", MessageAction.DiscardChange("change 1"))), sent)
    }

    /** Whoever answers or changes a message writes next. Only that opens the keyboard, and not what the draft held or what becomes of it. */
    @Test fun theFieldIsReadyForAnAnswer() {
        fun hasFocus() = compose.onNode(hasSetTextAction()).fetchSemanticsNode().config.getOrNull(SemanticsProperties.Focused) == true
        val field = channel.field as FieldState.Open
        fun answers(words: String) = field.copy(reply = ReplyLine.To("Ada", excerptOf(words)))
        page(with(row("a")).copy(field = answers("text of a"))) {
            assertTrue("a draft that answers opens no keyboard", !hasFocus())
            change(shown.copy(field = answers("another text")))
            assertTrue("nor when its original was changed", !hasFocus())
            change(shown.copy(field = field.copy(reply = ReplyLine.Deleted)))
            assertTrue("nor when that was deleted", !hasFocus())
        }
        for ((button, after) in listOf("Reply" to answers("text of a"), "Edit" to field.copy(text = "text of a", editing = Editing.Open, writing = 1))) {
            // Also where the draft answers the same message already.
            for (before in listOf(field, answers("text of a"))) page(with(row("a"), sheet = ConversationSheet.Actions("a", recent)).copy(field = before)) {
                answer = { shown = shown.copy(field = after, sheet = null) }
                tap(button)
                compose.waitForIdle()
                assertTrue("$button, before it ${before.reply}", hasFocus())
            }
        }
    }

    /** The tabs stay where they are while somebody looks, whoever reacts meanwhile. */
    @Test fun theReactionsKeepTheirPlaces() {
        fun of(party: Int) = with(row("a").copy(reactions = listOf(by(2, you, her), Reaction(this.party, party, yours = false, listOf(him)))), sheet = ConversationSheet.WhoReacted("a", null))
        fun tabs() = compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsProperties.Selected)).fetchSemanticsNodes().filter { it.layoutInfo.isPlaced }.sortedBy { it.boundsInRoot.left }.map { it.speech().joinToString() }
        page(of(1)) {
            assertEquals(listOf("Thumbs up, 2 reactions, including yours", "Party, 1 reaction"), tabs())
            change(of(5))
            assertEquals(listOf("Thumbs up, 2 reactions, including yours", "Party, 5 reactions"), tabs())
        }
    }

    /** A list of actions grows with what it holds, and never over the bar of the page: with the longest list and the largest letters it scrolls. */
    @Test fun theBarOfThePageStaysInSight() {
        val state = with(row("a", "long words ".repeat(40)).copy(actions = MessageActionKind.entries), sheet = ConversationSheet.Actions("a", recent))
        for ((width, height, text) in listOf(Triple(412, 915, 1f), Triple(360, 640, 2f))) {
            var bar = 0f
            show({ ConversationScreen(state.copy(sheet = null)) { _, _ -> } }, width, height, text) { bar = compose.onNode(hasContentDescription("Back to Midgard Crew")).fetchSemanticsNode().inDp().bottom }
            show({ ConversationScreen(state) { _, _ -> } }, width, height, text) {
                val top = compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsProperties.PaneTitle)).fetchSemanticsNode().inDp().top
                assertTrue("at $width x $height, $text: the sheet begins at $top, the bar ends at $bar", top >= bar - 1)
            }
        }
    }

    /** A list that ends at a line between two rows looks as if that were all. */
    @Test fun nothingOfTheSheetIsBelowItsEdge() {
        page(with(row("a", "in. I bring the good shields").let { it.copy(actions = it.actions + MessageActionKind.Pin) }, sheet = ConversationSheet.Actions("a", recent))) {
            val rows = compose.onAllNodes(hasClickAction()).fetchSemanticsNodes().filter { it.layoutInfo.isPlaced && it.config.getOrNull(SemanticsProperties.Text) != null }
            for (row in rows) assertEquals("${row.config[SemanticsProperties.Text]}", row.size.height.toFloat(), row.boundsInRoot.height, 1f)
            assertTrue("${rows.size}", rows.size >= 7)
        }
    }

    /** With the largest letters on the smallest phone every one of them can be reached. */
    @Test fun allOfTheSheetCanBeReached() = show({ ConversationScreen(with(row("a", "long words ".repeat(40)).copy(actions = MessageActionKind.entries), sheet = ConversationSheet.Actions("a", recent))) { _, action -> sent += action } }, 360, 640, 2f) {
        compose.onNode(hasText("Block Ada") and hasClickAction()).performScrollTo()
        compose.onNode(hasText("Block Ada") and hasClickAction()).performClick()
        assertEquals(ConversationAction.Act("a", MessageAction.Do(MessageActionKind.Block)), sent.last())
    }
}
