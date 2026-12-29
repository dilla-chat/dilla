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
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** What is offered for a message that a finger is held on. */
class HeldMessageTest : OnPhone(conversation) {
    private val mira = Cast.mira.person()
    private val bjorn = Cast.bjorn.person()
    private val ada = Cast.ada.person()
    private val thumbsUp = Emoji.Sign("👍", Cast.Reactions.thumbsUp)
    private val party = Emoji.Sign("🎉", Cast.Reactions.party)
    private val sent = mutableListOf<ConversationAction>()
    private var shown by mutableStateOf(channel)
    private fun with(vararg rows: MessageRow, sheet: ConversationSheet? = null) = channel.copy(typing = null, content = Content.Rows(rows.map { ConversationRow.Message(it) }), sheet = sheet)
    private fun row(id: String, words: String = "text of $id") = message(id, ada, "20:11", text(words))
    private fun page(state: ConversationState, text: Float = 1f, test: () -> Unit) {
        shown = state
        sent.clear()
        show({ ConversationScreen(shown) { _, action -> if (action !is ConversationAction.AtNewest) sent += action } }, text = text, test = test)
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
        page(with(row("a")).copy(field = field.copy(text = "the good shields", editing = Editing.Failed("E_NETWORK"), writing = 1), sheet = ConversationSheet.AskThrowAway)) {
            assertEquals(listOf("Throw your change away?"), sheet())
            tap("Keep writing")
            assertEquals(listOf<ConversationAction>(ConversationAction.CloseSheet), sent)
            sent.clear()
            tap("Throw away")
            assertEquals(listOf<ConversationAction>(ConversationAction.ThrowChangeAway), sent)
        }
    }

    /** A removal, a reaction or a pin that did not arrive is said at the message, and can be tried again. */
    @Test fun whatDidNotArriveIsSaidAtTheMessage() {
        page(with(row("a").copy(marks = setOf(MessageMark.Saving)))) { assertTrue("${said()}", isThere("saving…")) }
        val failed = row("a").let { it.copy(marks = setOf(MessageMark.NotSaved), actions = it.actions + listOf(MessageActionKind.Retry, MessageActionKind.Discard)) }
        page(with(failed)) {
            assertTrue("${said()}", isThere("not saved"))
            assertTrue("it is no message that was not sent", !isThere("not sent"))
            for (button in listOf("retry", "discard")) tap(button)
            assertEquals(listOf(MessageActionKind.Retry, MessageActionKind.Discard).map { ConversationAction.Act("a", MessageAction.Do(it)) }, sent)
        }
    }

    /** Whoever answers or changes a message writes next. */
    @Test fun theFieldIsReadyForAnAnswer() {
        fun hasFocus() = compose.onNode(hasSetTextAction()).fetchSemanticsNode().config.getOrNull(SemanticsProperties.Focused) == true
        val field = channel.field as FieldState.Open
        val answer = field.copy(reply = ReplyLine.To("Ada", excerptOf("text of a")))
        page(with(row("a")).copy(field = answer)) { assertTrue("a draft that answers opens no keyboard", !hasFocus()) }
        page(with(row("a"), sheet = ConversationSheet.Actions("a", recent))) {
            change(shown.copy(field = answer, sheet = null))
            assertTrue("an answer", hasFocus())
        }
        page(with(row("a"), sheet = ConversationSheet.Actions("a", recent))) {
            change(shown.copy(field = field.copy(text = "text of a", editing = Editing.Open, writing = 1), sheet = null))
            assertTrue("a change", hasFocus())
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
