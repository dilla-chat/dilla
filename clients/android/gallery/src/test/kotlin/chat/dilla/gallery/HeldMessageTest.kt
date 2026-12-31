package chat.dilla.gallery

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performTouchInput
import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationRow
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationSheet
import chat.dilla.conversation.ConversationState
import chat.dilla.design.Colors
import chat.dilla.design.Sizes
import chat.dilla.gallery.Written.message
import chat.dilla.gallery.Written.text
import chat.dilla.gallery.Written.unsent
import chat.dilla.model.Change
import chat.dilla.model.ChangeOffer
import chat.dilla.model.ChangeStep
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
            for (after in listOf(arrayOf(row("a")), arrayOf(row("a"), reacted.copy(body = MessageBody.Deleted(), reactions = emptyList(), actions = emptyList())))) {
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

    /** Somebody has removed it while one chose: the sheet closes and one says why, once. Who closes a sheet themselves is told nothing. */
    @Test fun aMessageThatGoesUnderItsSheetIsSaidOnce() {
        val words = "That message is no longer available"
        val gone = row("b").copy(body = MessageBody.Deleted(), actions = emptyList())
        for (sheet in listOf(ConversationSheet.Actions("b", recent), ConversationSheet.AskDelete("b"))) page(with(row("a"), row("b"), sheet = sheet)) {
            assertTrue(!isThere(words))
            change(with(row("a"), gone, sheet = sheet))
            assertTrue("$sheet", isThere(words))
            compose.mainClock.advanceTimeBy(20_000)
            compose.waitForIdle()
            assertTrue(!isThere(words))
            change(with(row("a"), gone))
            assertTrue(!isThere(words))
        }
        page(with(row("a"), row("b"), sheet = ConversationSheet.AskDelete("b"))) {
            change(with(row("a"), row("b")))
            change(with(row("a"), gone))
            assertTrue(!isThere(words))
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
            by(0, her) to emptyList(),
            by(1, her) to listOf("Mira reacted with 👍"),
            by(2, you, her) to listOf("Mira and you reacted with 👍"),
            by(3, you, her, him) to listOf("Mira, Björn and you reacted with 👍"),
            by(7, you, her, him) to listOf("Mira, Björn, you and 4 more reacted with 👍", "you", "and 4 more"),
            by(4, her) to listOf("Mira and 3 more reacted with 👍", "and 3 more"),
            by(2, her) to listOf("Mira and 1 more reacted with 👍", "and 1 more"),
            by(4) to listOf("4 people"),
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

    /** The sheet is answered by the way out that keeps the change, and it goes when it is about nothing any more. */
    @Test fun aChangeIsNotThrownAwayInPassing() {
        val field = channel.field as FieldState.Open
        for (editing in listOf(Editing.Open, Editing.Failed("E_NETWORK"))) page(with(row("a")).copy(field = field.copy(text = "the good shields", editing = editing, writing = 1), sheet = ConversationSheet.AskThrowAway(1))) {
            assertEquals(listOf("Throw your change away?"), sheet())
            tap("Keep editing")
            assertEquals(listOf<ConversationAction>(ConversationAction.CloseSheet), sent)
            sent.clear()
            tap("Throw away")
            assertEquals(listOf<ConversationAction>(ConversationAction.ThrowChangeAway(1)), sent)
            val asked = shown
            change(asked.copy(field = field.copy(text = "another change", editing = editing, writing = 3)))
            assertEquals("that is about another change", emptyList<String>(), sheet())
            change(asked)
            // Somebody has deleted the message meanwhile, and the draft is back: the question is about nothing.
            change(shown.copy(field = field.copy(text = "a draft", writing = 2)))
            assertEquals(emptyList<String>(), sheet())
        }
    }

    private fun failed(change: String, what: MessageActionKind) = Change(change, what, ChangeStep.Failed)
    private fun saving(change: String, what: MessageActionKind) = Change(change, what, ChangeStep.Saving)
    private fun of(vararg changes: Change) = with(row("a").copy(changes = changes.toList()))
    private fun pass(ms: Long) { compose.mainClock.advanceTimeBy(ms); compose.waitForIdle() }

    /** A removal, a reaction or a pin that did not arrive is said at the message, and can be tried again. */
    @Test fun whatDidNotArriveIsSaidAtTheMessage() {
        // Also at one that this device cannot read.
        for (body in listOf(text("text of a"), MessageBody.Unreadable)) page(with(row("a").copy(body = body, changes = listOf(failed("change 1", MessageActionKind.Delete))))) {
            assertTrue("$body: ${said()}", said().any { it.endsWith("1 change not saved") } && "Delete · not saved" in said())
            assertTrue("it is no message that was not sent", !isThere("not sent"))
            assertEquals("for a reader they are the message's too", listOf("Retry Delete", "Discard Delete"), actions().filter { "Delete" in it && it != "Delete" })
            tap("retry")
            tap("discard")
            assertEquals("a quick tap on the other is none", 1, sent.size)
            later()
            tap("discard")
            assertEquals(listOf<ConversationAction>(ConversationAction.Act("a", MessageAction.RetryChange("change 1")), ConversationAction.Act("a", MessageAction.DiscardChange("change 1"))), sent)
        }
    }
    private fun actions() = stops().flatMap { stop -> stop.config.getOrNull(SemanticsActions.CustomActions).orEmpty().map { it.label } }

    /** Most changes arrive at once, and nothing moves for them. One that fails is seen at once. */
    @Test fun aChangeOnItsWayIsShownAfterASecond() = page(of()) {
        change(of(saving("change 1", MessageActionKind.Pin)))
        pass(900)
        assertTrue("${said()}", !isThere("saving"))
        pass(200)
        assertTrue("${said()}", "Pin · saving…" in said())
        assertTrue("the message itself is not on its way", said().none { "text of a" in it && "saving" in it })
        change(of(saving("change 2", MessageActionKind.Pin)))
        assertTrue("another one waits for itself: ${said()}", !isThere("saving"))
        change(of(failed("change 2", MessageActionKind.Pin)))
        assertTrue("${said()}", "Pin · not saved" in said())
        change(of(saving("change 3", MessageActionKind.Edit).copy(text = "the changed text")))
        pass(1_200)
        assertTrue("nothing is lost yet, so its text is not shown: ${said()}", "Edit · saving…" in said() && !isThere("changed text"))
    }

    /** Each says what it is by what it carries. Without that by its kind alone. */
    @Test fun twoOfAKindAreToldApart() = page(of(
        failed("1", MessageActionKind.React).copy(emoji = party), failed("2", MessageActionKind.React).copy(emoji = thumbsUp, removes = true), failed("3", MessageActionKind.React),
        failed("4", MessageActionKind.Edit).copy(text = "one"), failed("5", MessageActionKind.Edit).copy(text = "two"),
    )) {
        assertEquals("${said()}", listOf("Add reaction party · not saved", "Remove reaction thumbs up · not saved", "Add reaction · not saved", "Edit · not saved", "“one”", "Edit · not saved", "“two”"), said().filter { "not saved" in it && "text of a" !in it || it.startsWith("“") })
        assertTrue("it is drawn as itself", isDrawnOrSaid("Reaction 🎉 · not saved"))
        assertTrue("${said()}", said().any { "5 changes not saved" in it })
        assertEquals("a reader has the first four as actions of the message", 8, actions().count { it.startsWith("Retry") || it.startsWith("Discard") })
    }
    private fun isDrawnOrSaid(words: String) = parts().any { node -> node.layoutInfo.isPlaced && node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == words } == true }

    /** What is tried again keeps its place and height, says so at once and has no buttons. */
    @Test fun whatIsTriedAgainKeepsItsPlace() {
        for (text in listOf(1f, 2f)) {
            val edit = failed("1", MessageActionKind.Edit).copy(text = "the changed text")
            val pin = failed("2", MessageActionKind.Pin)
            page(of(edit, pin), text) {
                fun top(words: String) = stops().single { it.speech().joinToString() == words }.positionInRoot.y
                val before = listOf(top("Edit · not saved"), top("“the changed text”"), top("Pin · not saved"))
                change(of(edit.copy(step = ChangeStep.Saving), pin))
                assertEquals("at $text", before, listOf(top("Edit · saving…"), top("“the changed text”"), top("Pin · not saved")))
                assertEquals("only the other can be tried", 1, stops().count { it.speech() == listOf("retry") })
                assertTrue("${said()}", said().any { "1 change not saved" in it })
                change(of(pin))
                assertTrue("it has arrived: ${said()}", !isThere("Edit · ") && !isThere("changed text"))
            }
        }
    }

    private fun buttons() = stops().filter { SemanticsActions.OnClick in it.config }.flatMap { it.speech() }.filter { it in listOf("retry", "copy the text", "copied", "discard") }

    /** Something newer stands there, or nobody knows after a new start. It cannot be tried again, but what was written is not lost. */
    @Test fun whatMayBeOvertakenCanBeCopied() {
        val edit = failed("1", MessageActionKind.Edit).copy(text = "older", offers = ChangeOffer.Discard)
        for (large in listOf(1f, 2f)) page(of(edit), large) {
            assertEquals(listOf("copy the text", "discard"), buttons())
            assertEquals(listOf("Copy the unsaved text", "Discard Edit"), actions().filter { ("Edit" in it || "unsaved" in it) && it != "Edit" })
            tap("copy the text")
            assertEquals(listOf<ConversationAction>(ConversationAction.Act("a", MessageAction.CopyChange("1"))), sent)
        }
        // It says so for two seconds, and "discard" does not come under the finger meanwhile. A reader is told once, also after the action of the message.
        for (large in listOf(1f, 2f)) page(of(edit, failed("2", MessageActionKind.Edit).copy(text = "newer", offers = ChangeOffer.Discard)), large) {
            fun discards() = compose.onAllNodes(hasText("discard") and hasClickAction()).fetchSemanticsNodes().map { it.boundsInRoot }
            fun told() = compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsProperties.LiveRegion)).fetchSemanticsNodes().count { node -> node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == "copied" } == true }
            val before = discards()
            assertEquals(0, told())
            compose.onAllNodes(hasText("copy the text") and hasClickAction()).onFirst().performClick()
            compose.waitForIdle()
            assertEquals("the one that was pressed, and there is nothing to press now", listOf("discard", "copy the text", "discard") to true, buttons() to ("copied" in said()))
            assertEquals(before to 1, discards() to told())
            pass(1_800)
            assertEquals("the row, and what a reader is told", 2, said().count { it == "copied" })
            pass(300)
            assertEquals("${said()}", 1, said().count { it == "copied" })
            // The other one a moment later: the same word is said again, so it has to go first.
            later()
            compose.onAllNodes(hasText("copy the text") and hasClickAction())[1].performClick()
            compose.waitForIdle()
            assertEquals("the first has been said", 0, told())
            pass(200)
            assertEquals("and now the second", 1, told())
            pass(5_000)
            assertEquals(0, told())
            compose.runOnUiThread { compose.onNode(hasText("text of a", substring = true)).fetchSemanticsNode().config[SemanticsActions.CustomActions].last { it.label == "Copy the unsaved text" }.action() }
            compose.waitForIdle()
            assertEquals(listOf("copy the text", "discard", "discard") to 1, buttons() to told())
        }
        // Round 5 sets a message's notes in the body's column, beside the rail: on a small phone this line may take two.
        show({ ConversationScreen(of(edit)) { _, _ -> } }, 360, 640) { assertTrue("a small phone has room for it in two lines", part("Edit · not saved").layout().lineCount <= 2) }
        // From the sheet of the message, which closes: only a reader is told.
        page(with(row("a"), sheet = ConversationSheet.Actions("a", recent))) {
            answer = { if (it is ConversationAction.Act) shown = shown.copy(sheet = null) }
            compose.onNode(hasText("Copy text") and hasClickAction()).performClick()
            pass(1_000)
            assertEquals(1, stops().count { it.speech() == listOf("copied") })
        }
        page(of(edit.copy(text = null))) { assertEquals("there is no text to copy", listOf("discard"), buttons()) }
    }

    /** While the field holds the message, both would decide about the same words. */
    @Test fun whatTheFieldHoldsIsDecidedThere() = page(of(failed("1", MessageActionKind.Edit).copy(text = "older", offers = ChangeOffer.Nothing), failed("2", MessageActionKind.Pin))) {
        assertTrue("${said()}", "Edit · not saved" in said() && said().any { "2 changes not saved" in it })
        assertEquals("those of the pin", listOf("retry", "discard"), buttons())
        assertEquals(listOf("Retry Pin", "Discard Pin"), actions().filter { it.startsWith("Retry") || it.startsWith("Discard") })
    }

    /** Why it cannot be tried again. Only where that is the reason, and to a reader in the same breath. */
    @Test fun whatWasOvertakenSaysWhy() {
        val why = "The message has changed since you wrote this."
        val edit = failed("1", MessageActionKind.Edit).copy(text = "older", offers = ChangeOffer.Overtaken)
        for (large in listOf(1f, 2f)) page(of(edit), large) {
            assertEquals(listOf("copy the text", "discard"), buttons())
            assertTrue("${said()}", "Edit · not saved · $why" in said() && "“older”" in said() && isDrawnOrSaid(why))
        }
        for (other in listOf(ChangeOffer.Discard, ChangeOffer.Retry)) page(of(edit.copy(offers = other))) { assertTrue("$other", !isThere(why)) }
    }

    /** The text is this person's own, whatever became of the message. */
    @Test fun anUnsavedTextOutlivesItsMessage() = page(of(failed("1", MessageActionKind.Edit).copy(text = "older", offers = ChangeOffer.Overtaken), failed("2", MessageActionKind.Pin))) {
        change(with(row("a").copy(body = MessageBody.Deleted(), actions = emptyList(), changes = shown.content.let { (it as Content.Rows).rows }.firstNotNullOf { (it as? ConversationRow.Message)?.message }.changes)))
        assertTrue("${said()}", isThere("message deleted") && "Edit · not saved" in said() && "“older”" in said() && !isThere("has changed since") && !isThere("Pin"))
        assertEquals(listOf("copy the text", "discard"), buttons())
        assertEquals(listOf("Copy the unsaved text", "Discard Edit"), actions())
    }

    /** Nothing else can be done any more about a message that is gone. */
    @Test fun aDeletedMessageHasNoChanges() = page(with(row("a").copy(body = MessageBody.Deleted(), actions = emptyList(), changes = listOf(failed("1", MessageActionKind.Edit), failed("2", MessageActionKind.Pin))))) {
        assertTrue("${said()}", isThere("message deleted") && !isThere("not saved"))
        assertEquals(emptyList<String>(), actions())
    }

    /** One arrives while a finger comes down, and nobody has tapped before: the button there is that of another change. */
    @Test fun aRowThatGoesByItselfLeavesTimeToRead() {
        val (pin, delete, edit) = Triple(saving("1", MessageActionKind.Pin), failed("2", MessageActionKind.Delete), failed("3", MessageActionKind.Edit))
        page(of(pin, delete, edit)) {
            pass(1_100)
            later()
            assertTrue("${said()}", "Pin · saving…" in said())
            change(of(delete, edit))
            ShadowSystemClock.advanceBy(Duration.ofMillis(300))
            fun first() = compose.onAllNodes(hasText("discard") and hasClickAction()).onFirst()
            first().performClick()
            assertEquals("nobody has read that yet", emptyList<ConversationAction>(), sent)
            ShadowSystemClock.advanceBy(Duration.ofMillis(300))
            first().performClick()
            assertEquals(listOf<ConversationAction>(ConversationAction.Act("a", MessageAction.DiscardChange("2"))), sent)
        }
        // The first one of a message, too: somebody may be about to tap what stands below it.
        page(of()) {
            change(of(delete))
            tap("discard")
            assertEquals(emptyList<ConversationAction>(), sent)
            ShadowSystemClock.advanceBy(Duration.ofMillis(600))
            tap("discard")
            assertEquals(1, sent.size)
        }
        // One that nobody sees yet moves nothing.
        page(of(delete)) {
            change(of(delete, saving("4", MessageActionKind.Pin)))
            tap("discard")
            assertEquals(1, sent.size)
        }
    }

    /** What has waited its second does not wait again because somebody has looked elsewhere. */
    @Test fun aRowIsThereAgainAfterAnotherLook() {
        val many = (1..60).map { row("m$it") }
        page(with(*many.toTypedArray(), row("a").copy(changes = listOf(saving("1", MessageActionKind.Pin))))) {
            pass(1_100)
            assertTrue("${said()}", isThere("Pin · saving…"))
            compose.onNode(hasScrollToIndexAction()).performScrollToIndex(50)
            assertTrue("it is out of sight", !isThere("Pin · saving…"))
            compose.mainClock.autoAdvance = false
            compose.onNode(hasScrollToIndexAction()).performScrollToIndex(0)
            compose.mainClock.advanceTimeByFrame()
            assertTrue("${said()}", isThere("Pin · saving…"))
            compose.mainClock.autoAdvance = true
        }
    }

    /** The first stop counts what is there now. */
    @Test fun theLengthOfAListIsThatOfNow() {
        val sheet = ConversationSheet.Actions("a", recent)
        fun first() = said().single { it.startsWith("Message actions") }
        page(with(row("a"), sheet = sheet)) {
            assertEquals("Message actions · 6 actions", first())
            change(with(row("a").let { it.copy(actions = it.actions - MessageActionKind.Edit) }, sheet = sheet))
            assertEquals("Message actions · 5 actions", first())
        }
    }

    /** While there is more below, a mark at the right says so. */
    @Test fun aMarkSaysThatTheListGoesOn() {
        for ((height, goesOn) in listOf(560 to true, 1200 to false)) show({ ConversationScreen(with(row("a").let { it.copy(actions = it.actions + MessageActionKind.Pin) }, sheet = ConversationSheet.Actions("a", recent))) { _, _ -> } }, 360, height, 2f) {
            assertEquals("at $height", goesOn, marked())
            compose.runOnUiThread { list().config[SemanticsActions.ScrollBy].action?.invoke(0f, 5_000f) }
            compose.waitForIdle()
            assertEquals("at $height, at the end", false, marked())
        }
    }
    /** Whether something of its colour is drawn where the mark goes, beside the rows. */
    private fun marked(): Boolean {
        val view = content
        val drawn = android.graphics.Bitmap.createBitmap(view.width, view.height, android.graphics.Bitmap.Config.ARGB_8888)
        compose.runOnUiThread { view.draw(android.graphics.Canvas(drawn)) }
        val row = rowsOfTheSheet().first { it.boundsInRoot.height > 0 }
        val at = (row.boundsInRoot.right - Sizes.sheetScrollMarkWidth.value * row.density / 2).toInt()
        val count = (row.boundsInRoot.top.toInt() until view.height).count { drawn.getPixel(at, it) == Colors.controlEdgePhone.toArgb() }
        return count > Sizes.sheetScrollMarkWidth.value * row.density
    }

    /** Two changes of one message have failed. What a person gives up is the one that they read, and never the message. */
    @Test fun eachFailedChangeIsGivenUpByItself() {
        val waiting = mutableListOf(failed("change 1", MessageActionKind.Pin), failed("change 2", MessageActionKind.Delete))
        page(of(*waiting.toTypedArray())) {
            answer = { action ->
                val change = ((action as ConversationAction.Act).action as MessageAction.DiscardChange).id
                waiting.removeAll { it.id == change }
                shown = of(*waiting.toTypedArray())
            }
            fun first() = compose.onAllNodes(hasText("discard") and hasClickAction()).onFirst()
            assertTrue("${said()}", "Pin · not saved" in said() && "Delete · not saved" in said())
            first().performTouchInput { click(); advanceEventTime(80); click() }
            compose.waitForIdle()
            assertEquals("two quick taps are one", listOf<ConversationAction>(ConversationAction.Act("a", MessageAction.DiscardChange("change 1"))), sent)
            assertTrue("the other is there: ${said()}", "Delete · not saved" in said() && !isThere("Pin · "))
            assertTrue("and so is the message", isThere("text of a"))
            ShadowSystemClock.advanceBy(Duration.ofMillis(700))
            first().performClick()
            assertEquals("a slower second tap was meant for the first", 1, sent.size)
            later()
            first().performClick()
            assertEquals(ConversationAction.Act("a", MessageAction.DiscardChange("change 2")), sent.last())
            assertTrue("nothing failed is left: ${said()}", !isThere("not saved"))
        }
    }

    /** The app may need longer than that: whoever taps again as the next one moves up has not read it. */
    @Test fun theNextChangeIsReadBeforeItCanBeGivenUp() = page(of(failed("change 1", MessageActionKind.Edit))) {
        tap("discard")
        ShadowSystemClock.advanceBy(Duration.ofSeconds(3))
        change(of(failed("change 2", MessageActionKind.Edit)))
        ShadowSystemClock.advanceBy(Duration.ofMillis(300))
        tap("discard")
        assertEquals(1, sent.size)
        later()
        tap("discard")
        assertEquals(ConversationAction.Act("a", MessageAction.DiscardChange("change 2")), sent.last())
    }

    /** One's own message that was not sent is given up as itself, and a change by its own id. */
    @Test fun aChangeIsNotItsMessage() = page(with(row("a").copy(marks = setOf(MessageMark.NotSent), changes = listOf(failed("change 1", MessageActionKind.Edit)), actions = unsent))) {
        assertTrue("${said()}", isThere("not sent") && !isThere("not saved"))
        tap("discard")
        change(of(failed("change 1", MessageActionKind.Edit)))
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
                assertTrue("at $width x $height, $text: the sheet begins at $top, the bar ends at $bar", top >= bar + 7)
            }
        }
    }

    /** A title says what is asked, so it is never cut; what stands below it can still be reached. */
    @Test fun theTitleOfASheetIsNeverCut() {
        val file = "a-very-long-name-of-a-file-that-somebody-sends.mov"
        val state = with(row("a"), sheet = ConversationSheet.TooLarge("video", file, "212 MB", "18 MB"))
        show({ ConversationScreen(state) { _, _ -> } }, 360, 640, text = 2f) {
            val title = parts().first { node -> SemanticsActions.GetTextLayoutResult in node.config && node.config.getOrNull(SemanticsProperties.Text)?.any { "212 MB" in it.text } == true }.layout()
            assertTrue("${title.lineCount} lines", title.lineCount > 2 && !title.hasVisualOverflow)
            assertEquals("lines of 42", 42f, (title.getLineTop(2) - title.getLineTop(1)) / title.layoutInput.density.density, 0.5f)
            for (answer in listOf("Send a smaller version", "Don’t send it")) assertWhole(answer, compose.onNode(hasText(answer, substring = true) and hasClickAction()).performScrollTo().fetchSemanticsNode(), keyboard = false)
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

    private fun list() = compose.onAllNodes(hasScrollAction()).fetchSemanticsNodes().first { SemanticsProperties.VerticalScrollAxisRange in it.config && it.layoutInfo.isPlaced && it.above().any { up -> SemanticsProperties.PaneTitle in up.config } }
    private fun rowsOfTheSheet() = compose.onAllNodes(hasClickAction()).fetchSemanticsNodes().filter { row -> row.layoutInfo.isPlaced && row.config.getOrNull(SemanticsProperties.Text) != null && row.above().any { it.id == list().id } }

    /** Where they do not all fit the last one in sight is cut in its middle, and what stands over them stays. */
    @Test fun aListThatGoesOnEndsWithinARow() {
        val state = with(row("a", "in. I bring the good shields").let { it.copy(actions = it.actions + MessageActionKind.Pin) }, sheet = ConversationSheet.Actions("a", recent))
        for (height in listOf(540, 560, 600, 640, 680)) show({ ConversationScreen(state) { _, _ -> } }, 360, height, 2f) {
            val cut = rowsOfTheSheet().filter { it.boundsInRoot.height > 0 && it.boundsInRoot.height < it.size.height - 1 }
            assertEquals("at $height", 1, cut.size)
            assertEquals("at $height: the middle", 0.5f, cut.single().run { boundsInRoot.height / size.height }, 0.03f)
            val react = compose.onNode(hasContentDescription("React with party")).fetchSemanticsNode().boundsInRoot
            compose.onNode(hasText("Delete") and hasClickAction()).performScrollTo()
            assertWhole("at $height: the last", compose.onNode(hasText("Delete") and hasClickAction()).fetchSemanticsNode(), keyboard = false, height)
            assertEquals("at $height: the emoji stay", react, compose.onNode(hasContentDescription("React with party")).fetchSemanticsNode().boundsInRoot)
        }
        // On its side there would be nothing left of the rows, and all of it scrolls.
        show({ ConversationScreen(state) { _, _ -> } }, 640, 320, 2f) {
            compose.onNode(hasText("Delete") and hasClickAction()).performScrollTo()
            assertWhole("on its side", compose.onNode(hasText("Delete") and hasClickAction()).fetchSemanticsNode(), keyboard = false, 320)
            assertTrue("the emoji have gone up", compose.onNode(hasContentDescription("React with party")).fetchSemanticsNode().boundsInRoot.height < 1)
        }
    }

    /** With the largest letters on the smallest phone every one of them can be reached. */
    @Test fun allOfTheSheetCanBeReached() = show({ ConversationScreen(with(row("a", "long words ".repeat(40)).copy(actions = MessageActionKind.entries), sheet = ConversationSheet.Actions("a", recent))) { _, action -> sent += action } }, 360, 640, 2f) {
        compose.onNode(hasText("Block Ada") and hasClickAction()).performScrollTo()
        compose.onNode(hasText("Block Ada") and hasClickAction()).performClick()
        assertEquals(ConversationAction.Act("a", MessageAction.Do(MessageActionKind.Block)), sent.last())
    }
}
