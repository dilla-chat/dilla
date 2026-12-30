package chat.dilla.gallery

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationRow
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationSheet
import chat.dilla.conversation.ConversationState
import chat.dilla.conversation.Outdated
import chat.dilla.conversation.Pin
import chat.dilla.conversation.PinRemoved
import chat.dilla.conversation.StartAt
import chat.dilla.conversation.ThreadRow
import chat.dilla.conversation.ThreadStart
import chat.dilla.conversation.ThreadsScreen
import chat.dilla.conversation.ThreadsState
import chat.dilla.conversation.WhyGap
import chat.dilla.conversation.threadStart
import chat.dilla.gallery.Written.message
import chat.dilla.gallery.Written.text
import chat.dilla.home.HomeAction
import chat.dilla.home.HomeScreen
import chat.dilla.model.FieldClosed
import chat.dilla.model.FieldState
import chat.dilla.model.Loadable
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageActionKind
import chat.dilla.model.MessageBody
import chat.dilla.model.Span
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** What is missing, removed or not checked, and that the page says so and no more. */
class HonestyTest : OnPhone(conversation) {
    private val mira = Cast.mira.person()
    private val sent = mutableListOf<ConversationAction>()
    private var shown by mutableStateOf(channel)
    private fun row(id: String, body: MessageBody = text("text of $id")) = ConversationRow.Message(message(id, mira, "20:11", body))
    private val goneRow = row("gone", MessageBody.Deleted())
    private fun with(vararg rows: ConversationRow, startAt: StartAt = StartAt.Newest) = channel.copy(typing = null, content = Content.Rows(rows.toList(), startAt = startAt))
    private fun many(vararg last: ConversationRow): Array<ConversationRow> = ((1..40).map { row("$it") } + last).toTypedArray()
    private fun change(to: ConversationState) { compose.runOnIdle { shown = to }; compose.waitForIdle() }
    private fun page(state: ConversationState, width: Int = 412, height: Int = 915, text: Float = 1f, keyboard: Int = 0, test: () -> Unit) {
        sent.clear()
        shown = state
        show({ ConversationScreen(shown) { _, action ->
            if (action !is ConversationAction.AtNewest) sent += action
            if (action == ConversationAction.CloseAway) shown = shown.copy(wasAway = false)
        } }, width, height, text, keyboard, test = test)
    }
    private fun speech() = stops().map { it.speech().joinToString(" · ") }
    private fun says(words: String) = speech().any { words in it }
    private val notThere = "That message is no longer available"
    private val away = "away for more than 90 days"
    private val unverified = "message removed. This device could not check who removed it."

    @Test fun whoeverIsLedToARemovedMessageReadsWhy() = page(with(*many(goneRow, row("after")), startAt = StartAt.Message("gone"))) {
        assertTrue("${speech()}", says(notThere) && says("It was deleted. This is where it was.") && says("message deleted"))
    }
    /** Nobody was led there, so the row alone says it. */
    @Test fun aRemovedMessageAloneIsNoNews() = page(with(*many(goneRow, row("after")))) { assertTrue("${speech()}", !says(notThere) && says("message deleted")) }
    @Test fun aMessageThatIsThereIsNoNews() = page(with(*many(row("there")), startAt = StartAt.Message("there"))) { assertTrue("${speech()}", !says(notThere)) }

    /** "This is where it was" is true only as long as one sees where. */
    @Test fun itGoesWithThePlace() = page(with(*many(goneRow, row("after")), startAt = StartAt.Message("gone"))) {
        compose.onNode(hasScrollToIndexAction()).performScrollToIndex(38)
        compose.waitForIdle()
        assertTrue("${speech()}", !says(notThere))
        compose.onNode(hasScrollToIndexAction()).performScrollToIndex(0)
        compose.waitForIdle()
        assertTrue("it does not come again", says("message deleted") && !says(notThere))
    }
    /** From a pin or a search, while the conversation is open. */
    @Test fun itComesWhileThePageIsOpenToo() = page(with(*many(goneRow, row("after")))) {
        change(with(*many(goneRow, row("after")), startAt = StartAt.Message("gone", 1)))
        assertTrue("${speech()}", says(notThere))
        change(with(*many(row("gone"), row("after")), startAt = StartAt.Message("gone", 1)))
        assertTrue("it is there after all", !says(notThere) && says("text of gone"))
    }
    /** The rows stand where they stood: it takes its room at the other end. */
    @Test fun whatIsReadDoesNotMove() = page(with(*many()).copy(wasAway = true)) {
        fun last() = stops().first { it.speech().any { said -> "text of 40" in said } }.boundsInRoot.top
        val before = last()
        button("OK").performClick()
        compose.waitForIdle()
        assertTrue(!says(away))
        assertEquals(before, last(), 1f)
    }

    /** One at a time: what somebody has just asked for comes first, and the other is not lost. */
    @Test fun oneStandsThereAtATime() = page(with(*many(goneRow, row("after")), startAt = StartAt.Message("gone")).copy(wasAway = true)) {
        assertTrue("${speech()}", says(notThere) && !says(away))
        compose.onNode(hasScrollToIndexAction()).performScrollToIndex(38)
        compose.waitForIdle()
        assertTrue("${speech()}", says(away))
        button("OK").performClick()
        assertEquals(listOf<ConversationAction>(ConversationAction.CloseAway), sent.filter { it == ConversationAction.CloseAway })
    }
    /** With the largest letters it is higher than the page can give. */
    @Test fun itsButtonIsReachedAndTheMessagesStay() = page(with(*many()).copy(wasAway = true), 360, 640, 2f) {
        assertTrue("${speech()}", says("text of 40"))
        button("OK").performScrollTo().performClick()
        assertTrue("$sent", ConversationAction.CloseAway in sent)
    }
    /** Above a keyboard the messages are more than that. It is not lost. */
    @Test fun itWaitsForRoom() {
        page(with(*many()).copy(wasAway = true), 360, 640, 2f, keyboard = 400) { assertTrue("${speech()}", !says(away) && says("Message #general")) }
        page(with(*many()).copy(wasAway = true), 360, 640) { assertTrue(says(away)) }
    }

    /** Which of the two is too old, and nothing of what stands in the channel. */
    @Test fun aChannelThatWaitsForAnUpdateSaysWhat() {
        val waiting = channel.copy(typing = null, field = FieldState.Closed(FieldClosed.WaitsForUpdate))
        for ((old, why) in listOf(Outdated.App to "This server needs a newer client. Update the app.", Outdated.Instance to "This server needs an update before this app can connect. Ask its admin.")) page(waiting.copy(content = Content.WaitsForUpdate("chat.midgard.example", old))) {
            assertTrue("${speech()}", says(why) && says("You can write here again after the update."))
            assertEquals("nobody is told that the instance is updated once the app is", old == Outdated.Instance, says("Messages show once chat.midgard.example"))
            assertEquals("it is said once", 1, speech().count { "waiting for an update" in it })
            button("Details").performClick()
            assertEquals(listOf<ConversationAction>(ConversationAction.OpenUpdate), sent)
        }
        // Where the messages can be read, the field alone says it.
        page(with(row("a")).copy(field = FieldState.Closed(FieldClosed.WaitsForUpdate))) { assertTrue("${speech()}", says("waiting for an update…") && says("text of a")) }
    }

    /** What could not be checked is not said to have been deleted, wherever it stands. */
    @Test fun anUncheckedRemovalSaysSoEverywhere() {
        val removed = message("x", mira, "20:11", MessageBody.Deleted(isChecked = false))
        val start = threadStart(removed, "Mon 20:11")
        assertEquals(ThreadStart.Removed(isChecked = false), start)
        page(with(ConversationRow.Message(removed))) { assertTrue("${speech()}", says(unverified) && !says("message deleted") && !says("Mira")) }
        page(with(row("a")).copy(sheet = ConversationSheet.Pins(Loadable.Ready(listOf(PinRemoved("x", isChecked = false), Pin("a", mira, "Mon 18:02", excerptOf("the map"))))))) { assertTrue("${speech()}", says(unverified)) }
        show({ ThreadsScreen(ThreadsState(idOf("room-1"), "general", "Midgard Crew", Loadable.Ready(listOf(ThreadRow("x", start, null, 2, "Tue", unread = 0))))) {} }) { assertTrue("${speech()}", says(unverified)) }
    }

    /** Neither is a message: nothing is named, and nothing can be done with it. */
    @Test fun whatIsMissingIsNoMessage() = page(with(ConversationRow.Gap("a", WhyGap.NotShared), ConversationRow.Gap("b", WhyGap.Unchecked), row("c"))) {
        assertEquals(listOf("Some earlier messages weren’t shared", "Some messages could not be checked yet."), stops().sortedBy { it.boundsInRoot.top }.map { it.speech().joinToString(" · ") }.filter { it.startsWith("Some") })
        val rows = compose.onNode(hasScrollToIndexAction()).fetchSemanticsNode().asAndroidAsks(compose)?.collectionInfo?.rowCount
        assertEquals("they are not counted", 1, rows)
    }

    /** What nobody shows is in no text that a log could get. */
    @Test fun namesAreNotPrinted() {
        val rows = listOf(ConversationRow.SharedBy("a", "Mira"), ConversationRow.NotOnThisPhone("25 November"), Content.WaitsForUpdate("chat.midgard.example", Outdated.App))
        for (row in rows) assertTrue("$row", listOf("Mira", "November", "midgard").none { it in "$row" })
    }

    /** Home says it, as the channel cannot. */
    @Test fun aLostChannelIsToldInHome() {
        val done = mutableListOf<HomeAction>()
        show({ HomeScreen(main.copy(lostChannel = "loot")) { done += it } }) {
            assertTrue("${speech()}", says("You can no longer see #loot."))
            button("Dismiss").performClick()
            assertEquals(listOf<HomeAction>(HomeAction.CloseRemoved), done)
        }
        show({ HomeScreen(main.copy(lostChannel = "loot", removedFrom = "Midgard Crew")) { done += it } }) { assertTrue("${speech()}", says("You are no longer in Midgard Crew.") && !says("#loot")) }
    }

    /** On the page itself: neither who it is nor a word of it, drawn or spoken, and the same for a hidden text. */
    @Test fun aBlockedMessageShowsNothingUntilAsked() {
        val secret = message("hidden", mira, "20:12", MessageBody.Text(listOf(Span.Plain("it drops "), Span.Spoiler("a hat"))))
        page(with(ConversationRow.Message(message("blocked", Cast.vex.person(), "20:11", MessageBody.Blocked(null))), ConversationRow.Message(secret))) {
            val all = parts().flatMap { it.speech() + it.config.getOrNull(SemanticsProperties.Text).orEmpty().map { text -> text.text } }
            assertTrue("$all", all.none { "vex" in it || "a hat" in it } && all.any { "it drops" in it })
            button("Blocked message — show").performClick()
            assertEquals(listOf<ConversationAction>(ConversationAction.Act("blocked", MessageAction.ShowBlocked)), sent)
        }
    }
    /** From the edge it is the way back, which is the phone's own. */
    @Test fun aSwipeFromTheEdgeNeverReplies() = page(with(row("a"), row("b"))) {
        fun swipe(from: Float): List<ConversationAction> {
            sent.clear()
            compose.onNodeWithText("text of a", useUnmergedTree = true).performTouchInput {
                val left = part("text of a").inDp().left
                down(Offset((from - left).dp.toPx(), height / 2f))
                repeat(12) { moveBy(Offset((200f / 12).dp.toPx(), 0f)) }
                up()
            }
            compose.waitForIdle()
            return sent.toList()
        }
        assertEquals(listOf(emptyList(), emptyList(), listOf<ConversationAction>(ConversationAction.Act("a", MessageAction.Do(MessageActionKind.Reply)))), listOf(12f, 23f, 24f).map(::swipe))
    }
}
