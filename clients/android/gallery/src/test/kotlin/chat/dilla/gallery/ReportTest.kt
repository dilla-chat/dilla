package chat.dilla.gallery

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.click
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationRow
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationSheet
import chat.dilla.conversation.ConversationState
import chat.dilla.conversation.JustBlocked
import chat.dilla.gallery.Written.message
import chat.dilla.gallery.Written.text
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageMark
import chat.dilla.people.ReportAction
import chat.dilla.people.ReportState
import chat.dilla.people.ReportStep
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Reporting a message, and blocking its author. */
class ReportTest : OnPhone(people) {
    private val sent = mutableListOf<ConversationAction>()
    private var shown by mutableStateOf(inChannel)
    private fun speech() = stops().map { it.speech().joinToString(" · ") }
    private fun says(words: String) = speech().any { words in it }
    private fun reports() = sent.filterIsInstance<ConversationAction.OnReport>().map { it.action }
    private fun page(state: ConversationState, test: () -> Unit) {
        sent.clear()
        shown = state
        show({ ConversationScreen(shown) { _, action -> sent += action } }, test = test)
    }
    private fun change(to: ConversationState) { compose.runOnIdle { shown = to }; compose.waitForIdle() }
    private fun reporting(step: ReportStep = ReportStep.Asking, alsoBlock: Boolean = false) = inChannel.copy(sheet = ConversationSheet.Report(report.copy(step = step, alsoBlock = alsoBlock, message = report.message.takeIf { step == ReportStep.Asking || step == ReportStep.Sending })))

    /** The list moves between the press and the sheet: the sheet shows and sends the pressed one. */
    @Test fun theReportNamesTheMessageThatWasPressed() = page(reporting()) {
        val newer = message("newer", Cast.tor.person(), "20:20", text(Cast.Messages.lastChance))
        change(reporting().copy(content = (inChannel.content as chat.dilla.conversation.Content.Rows).let { it.copy(rows = it.rows + ConversationRow.Message(newer)) }))
        assertTrue("${speech()}", says(Cast.Messages.cheapGold))
        button("Send report").performClick()
        assertEquals(listOf<ReportAction>(ReportAction.Send(report.id, alsoBlock = false)), reports())
    }
    /** Two quick taps give one action, and while it is on its way nothing is sent. */
    @Test fun aReportIsNeverSentTwice() = page(reporting(alsoBlock = true)) {
        button("Send report and block Tor").performTouchInput { click(); click() }
        compose.waitForIdle()
        assertEquals(1, reports().count { it is ReportAction.Send })
        change(reporting(ReportStep.Sending, alsoBlock = true))
        assertTrue("${speech()}", says("Sending…") && speech().none { it.startsWith("Send report") })
    }
    @Test fun blockingIsNotTickedForYou() = page(reporting()) {
        assertTrue("${speech()}", says("Also block Tor · Tor’s messages fold away and Tor can’t ring you. Tor is not told.") && says("Send report") && !says("Send report and block"))
        button("Also block Tor").performClick()
        assertEquals(listOf<ReportAction>(ReportAction.AlsoBlock(true)), reports())
    }
    /** The instance is named, and nothing but the message is sent. */
    @Test fun theSheetSaysWhoReadsIt() = page(reporting()) {
        for (it in listOf("Report this message", "What is sent", "This one message as Tor sent it, with your name and the time. No reason, no note, and nothing else from #general.", "Who reads it",
            "The people who run chat.midgard.example. Not the moderators of Midgard Crew. Tor is not told, but would see it if Tor helps run this instance.", "Sending opens this one message to them. That is your choice.")) assertTrue("$it in ${speech()}", says(it))
    }
    @Test fun whatBecameOfItIsSaid() {
        page(reporting(ReportStep.Sent(blocked = true))) {
            assertTrue("${speech()}", says("Report sent") && says("The people who run chat.midgard.example can now read that message. There is no answer in the app.") && says("Tor is blocked. In a voice channel you still hear Tor until you mute Tor for yourself."))
            button("Done").performClick()
            assertEquals(listOf<ReportAction>(ReportAction.Close), reports())
        }
        page(reporting(ReportStep.Sent(blocked = false))) { assertTrue("${speech()}", says("Report sent") && !says("is blocked")) }
        page(reporting(ReportStep.Deleted(blocked = false))) {
            assertTrue("${speech()}", says("This message was deleted") && says("It was deleted while you were reporting it, so there is nothing left to send."))
            button("Block Tor").performClick()
            assertEquals(listOf<ReportAction>(ReportAction.Block(report.author.id)), reports())
        }
        page(reporting(ReportStep.Deleted(blocked = true))) { assertTrue("${speech()}", says("Close") && speech().none { it == "Block Tor" }) }
        page(reporting(ReportStep.Refused("E-403"))) {
            assertTrue("${speech()}", says("The report was not accepted") && says("chat.midgard.example refused it (E-403). Try again, or tell the host another way."))
            button("Try again").performClick()
            assertEquals(listOf<ReportAction>(ReportAction.TryAgain), reports())
        }
        page(reporting(ReportStep.Offline)) { assertTrue("${speech()}", says("Not sent: no connection") && says("The report was not sent and is not kept. Send it again when you are connected.") && says("Try again")) }
    }
    @Test fun whatTheHostNoLongerHoldsCanOnlyBeBlocked() = page(tooLate) {
        for (it in listOf("This message can no longer be reported", "chat.midgard.example no longer holds it, so there is nothing to send. In direct messages the host keeps a message only until everyone’s devices have it, and 30 days at most.",
            "You can still block Tor.", "Blocked people can’t ring you, and their messages don’t count as unread. They are not told.")) assertTrue("$it in ${speech()}", says(it))
        assertTrue("an iPhone is not this phone", !says("iPhone"))
        button("Block Tor").performClick()
        button("Close").performClick()
        assertEquals(listOf(ReportAction.Block(report.author.id), ReportAction.Close), reports())
    }
    /** A report stays while its message goes: it says so itself. */
    @Test fun aReportOutlivesItsMessage() = page(reporting()) {
        change(reporting(ReportStep.Deleted(blocked = false)).let { state -> state.copy(content = (state.content as chat.dilla.conversation.Content.Rows).let { rows -> rows.copy(rows = rows.rows.map { row -> if (row is ConversationRow.Message && row.message.id == report.id) ConversationRow.Message(row.message.copy(body = MessageBody.Deleted(), actions = emptyList())) else row }) }) })
        assertTrue("${speech()}", says("This message was deleted"))
    }

    @Test fun aReportedMessageSaysSo() = page(inChannel.copy(content = withTor { copy(marks = setOf(MessageMark.Reported)) })) { assertTrue("${speech()}", says("You reported this message")) }
    @Test fun whoWasJustBlockedCanBeUnblockedAtOnce() = page(inChannel.copy(content = withTor { copy(body = MessageBody.Blocked(null)) }, justBlocked = JustBlocked(report.author.id, "Tor"))) {
        assertTrue("${speech()}", says("Tor is blocked.") && says("Blocked message — show") && !says(Cast.Messages.cheapGold))
        button("Unblock").performClick()
        assertEquals(listOf<ConversationAction>(ConversationAction.Unblock(report.author.id)), sent.filterNot { it is ConversationAction.AtNewest })
        sent.clear()
        compose.mainClock.advanceTimeBy(7_000)
        compose.waitForIdle()
        assertEquals("it goes by itself, as a toast", listOf<ConversationAction>(ConversationAction.CloseBlocked), sent.filterNot { it is ConversationAction.AtNewest })
    }

    private fun ConversationState.torIs(change: chat.dilla.model.MessageRow.() -> chat.dilla.model.MessageRow) = copy(content = (content as chat.dilla.conversation.Content.Rows).let { rows -> rows.copy(rows = rows.rows.map { row -> if (row is ConversationRow.Message && row.message.id == report.id) ConversationRow.Message(row.message.change()) else row }) })
    private fun drawn() = parts().flatMap { it.config.getOrNull(androidx.compose.ui.semantics.SemanticsProperties.Text).orEmpty().map { text -> text.text } }

    /** Removed while the sheet asks: its words leave the page at once, for the eye and for a reader, before anything is sent. */
    @Test fun aMessageRemovedWhileAskedLeavesAtOnce() = page(reporting()) {
        change(reporting().torIs { copy(body = MessageBody.Deleted(), actions = emptyList()) })
        assertTrue("${speech()}", says("This message was deleted") && !says(Cast.Messages.cheapGold) && drawn().none { "carry-shop" in it })
        assertTrue("nothing can be sent", speech().none { it.startsWith("Send report") })
    }
    /** Whoever is blocked already is not offered a block, also where the page itself finds the message deleted. */
    @Test fun aBlockedAuthorIsNotOfferedABlockAgain() {
        val blocked = reporting().copy(sheet = ConversationSheet.Report(report.copy(author = report.author.copy(isBlocked = true))))
        page(blocked) {
            change(blocked.torIs { copy(body = MessageBody.Deleted(), actions = emptyList()) })
            assertTrue("${speech()}", says("This message was deleted") && speech().none { it == "Block Tor" } && says("Close"))
        }
    }
    /** An edit while it asks: the newest words; what is sent is the message, by its id. */
    @Test fun anEditIsShownAsItIsNow() = page(reporting()) {
        change(reporting().torIs { copy(body = text(Cast.Messages.lastChance)) })
        assertTrue("${speech()}", says(Cast.Messages.lastChance) && !says(Cast.Messages.cheapGold))
        button("Send report").performClick()
        assertEquals(listOf<ReportAction>(ReportAction.Send(report.id, alsoBlock = false)), reports())
    }
    /** A message of a picture alone says what it holds. */
    @Test fun aPictureAloneIsNamed() = page(reporting().torIs { copy(body = text(""), files = listOf(chat.dilla.model.FileCard.Picture("p", chat.dilla.model.PictureRef("p"), chat.dilla.model.PictureState.Ready))) }) {
        assertTrue("${speech()}", says("Tor · 20:02 · #general · a picture"))
    }
    /** Nobody reports their own message: such a sheet is not drawn. */
    @Test fun nobodyReportsTheirOwn() {
        val own = message("own", Cast.ada.person(), "20:05", text(Cast.Messages.shields))
        page(inChannel.copy(sheet = ConversationSheet.Report(ReportState.of(own, Cast.Channels.general, Cast.midgard.name, Cast.Hosts.midgard))).let { state -> state.copy(content = (state.content as chat.dilla.conversation.Content.Rows).let { it.copy(rows = it.rows + ConversationRow.Message(own)) }) }) {
            assertTrue("${speech()}", !says("Report this message") && !says("What is sent"))
        }
    }
    /** Whoever moves by a screen reader gets the time the phone asks for, as a toast with a button does. */
    @Test fun theBlockWaitsAsLongAsThePhoneAsks() {
        sent.clear()
        shown = inChannel.copy(content = withTor { copy(body = MessageBody.Blocked(null)) }, justBlocked = JustBlocked(report.author.id, "Tor"))
        val slower = object : androidx.compose.ui.platform.AccessibilityManager {
            override fun calculateRecommendedTimeoutMillis(originalTimeoutMillis: Long, containsIcons: Boolean, containsText: Boolean, containsControls: Boolean) = if (containsControls) originalTimeoutMillis * 3 else originalTimeoutMillis
        }
        show({ androidx.compose.runtime.CompositionLocalProvider(androidx.compose.ui.platform.LocalAccessibilityManager provides slower) { ConversationScreen(shown) { _, action -> sent += action } } }) {
            compose.mainClock.advanceTimeBy(7_000)
            compose.waitForIdle()
            assertTrue("$sent", ConversationAction.CloseBlocked !in sent)
            compose.mainClock.advanceTimeBy(12_000)
            compose.waitForIdle()
            assertTrue("$sent", ConversationAction.CloseBlocked in sent)
        }
    }

    /** Path 8: a message is held, reported, and its author blocked with it; then it is shown once more. */
    @Test fun pathEightCanBeWalkedByTouch() = gallery("walk" to "8") {
        compose.onNode(androidx.compose.ui.test.hasText(Cast.Messages.cheapGold, substring = true)).performTouchInput { longClick() }
        compose.waitForIdle()
        button("Report this message").performClick()
        button("Also block Tor").performClick()
        button("Send report and block Tor").performClick()
        compose.waitForIdle()
        assertTrue("${speech()}", says("Report sent") && says("Tor is blocked."))
        button("Done").performClick()
        compose.waitForIdle()
        assertTrue("${speech()}", says("Blocked message — show") && !says(Cast.Messages.cheapGold))
        button("Blocked message — show").performClick()
        compose.waitForIdle()
        assertTrue("and back: it can be read again", says(Cast.Messages.cheapGold))
    }
}

