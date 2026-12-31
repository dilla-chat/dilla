package chat.dilla.gallery

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationRow
import chat.dilla.conversation.ConversationScreen
import chat.dilla.conversation.ConversationSheet
import chat.dilla.conversation.ConversationState
import chat.dilla.conversation.Newest
import chat.dilla.conversation.Pin
import chat.dilla.conversation.PinRemoved
import chat.dilla.conversation.Pinned
import chat.dilla.conversation.Place
import chat.dilla.conversation.StartAt
import chat.dilla.conversation.ThreadRow
import chat.dilla.conversation.ThreadStart
import chat.dilla.conversation.ThreadsAction
import chat.dilla.conversation.ThreadsScreen
import chat.dilla.conversation.ThreadsState
import chat.dilla.conversation.threadStart
import chat.dilla.gallery.Written.message
import chat.dilla.gallery.Written.text
import chat.dilla.model.Enclosed
import chat.dilla.model.Excerpt
import chat.dilla.model.FieldAction
import chat.dilla.model.FieldPlace
import chat.dilla.model.FieldState
import chat.dilla.model.FileCard
import chat.dilla.model.FileState
import chat.dilla.model.Loadable
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageRow
import chat.dilla.model.Person
import chat.dilla.model.PictureRef
import chat.dilla.model.PictureState
import chat.dilla.model.ThreadChip
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** What is pinned, a thread, and the threads of a channel. */
class ThreadsTest : OnPhone(conversation) {
    private val mira = Cast.mira.person()
    private val sent = mutableListOf<ConversationAction>()
    private val asked = mutableListOf<ThreadsAction>()
    private fun row(id: String) = ConversationRow.Message(message(id, mira, "20:11", text("text of $id")))
    private fun thread(vararg rows: ConversationRow) = channel.copy(place = Place.Thread("general", "Midgard Crew"), field = FieldState.Open("", FieldPlace.Thread), typing = null, content = Content.Rows(rows.toList()))
    private var shown by mutableStateOf(channel)
    private var listed by mutableStateOf<Loadable<List<ThreadRow>>>(Loadable.Loading)
    private fun change(to: ConversationState) { compose.runOnIdle { shown = to }; compose.waitForIdle() }
    private fun page(state: ConversationState, width: Int = 412, height: Int = 915, text: Float = 1f, test: () -> Unit) {
        sent.clear()
        shown = state
        show({ ConversationScreen(shown) { _, action -> if (action !is ConversationAction.AtNewest) sent += action } }, width, height, text, test = test)
    }
    private fun pinned(pins: Loadable<List<Pinned>>, place: Place = channel.place) = channel.copy(typing = null, place = place, sheet = ConversationSheet.Pins(pins))
    private fun list(threads: Loadable<List<ThreadRow>>, text: Float = 1f, test: () -> Unit) {
        asked.clear()
        listed = threads
        show({ ThreadsScreen(ThreadsState(idOf("room-1"), "general", "Midgard Crew", listed)) { asked += it } }, text = text, test = test)
    }
    private fun said(words: String, by: Person = mira) = ThreadStart.Said(by, "20:11", excerptOf(words))
    private fun answered(id: String, words: String, replies: Int = 1, last: String = "Tue") = ThreadRow(id, said(words), null, replies, last, unread = null)
    private fun stop(start: String): SemanticsNode = stops().first { it.speech().joinToString(" · ").startsWith(start) }
    private fun speech() = stops().map { it.speech().joinToString(" · ") }.filter { it.isNotEmpty() }
    private fun top(words: String) = stop(words).boundsInRoot.top

    /** A short one begins under the header, not over the field. */
    @Test fun aThreadIsReadFromItsFirstMessage() = page(thread(row("a"), ConversationRow.Replies(2), row("b"), row("c"))) {
        val places = listOf("Thread · general", "Mira, 20:11 · text of a", "2 replies", "Mira, 20:11 · text of b", "Mira, 20:11 · text of c", "Reply in thread").map(::top)
        assertEquals(places.sorted(), places)
        assertTrue("under the header: $places", places[1] - places[0] < content.height / 8f)
        assertTrue("$places", places[5] - places[4] > content.height / 3f)
    }

    /** A long one opens at the last answer, as a conversation does. */
    @Test fun aLongThreadOpensAtTheLastAnswer() = page(thread(row("first"), ConversationRow.Replies(60), *(1..60).map { row("$it") }.toTypedArray())) {
        assertTrue("${speech()}", speech().any { it.endsWith("text of 60") } && speech().none { it.endsWith("text of first") })
    }

    /** It takes no files. */
    @Test fun anAnswerInAThreadIsWritten() = page(thread(row("a"), ConversationRow.Replies(0))) {
        assertTrue("${speech()}", "No replies yet." in speech() && speech().none { it.startsWith("Attach") })
        field().performTextInput("on my way")
        compose.onNodeWithContentDescription("Send").performClick()
        assertTrue("$sent", sent.any { (it as? ConversationAction.Field)?.action is FieldAction.Send })
    }

    /** What says where one is leads there, on every form of the header. */
    @Test fun theHeaderOfAThreadLeadsBack() {
        for ((width, height, text) in listOf(Triple(412, 915, 1f), Triple(360, 640, 2f), Triple(640, 360, 1f))) page(thread(row("a"), ConversationRow.Replies(1), row("b")), width, height, text) {
            stop("Thread · general · Midgard Crew").press()
            compose.onNodeWithContentDescription("Back to #general").performClick()
            assertEquals(listOf<ConversationAction>(ConversationAction.Back, ConversationAction.Back), sent)
        }
        // A channel's own says only where one is.
        page(channel) { assertTrue(SemanticsActions.OnClick !in stop("general · Midgard Crew").config) }
    }

    @Test fun theThreadsOfAChannelOpen() = list(Loadable.Ready(listOf(
        ThreadRow("a", said("the map"), Newest(Newest.By.Named("Sam"), excerptOf("found it")), 2, "20:14", unread = 1), ThreadRow("b", ThreadStart.Missing, Newest(Newest.By.You, excerptOf("so be it")), 1, "Tue", unread = 0),
        ThreadRow("c", ThreadStart.Said(Cast.tor.person(), "20:02", Excerpt.Blocked), Newest(Newest.By.Named("Tor"), Excerpt.Blocked), 3, "Mon", unread = null), ThreadRow("d", ThreadStart.Removed(), null, 0, "Mon", unread = null),
    ))) {
        assertEquals(listOf(
            "Back to #general", "Threads · general · Midgard Crew", "Mira, 20:11 · the map · Newest reply, Sam: found it · 2 replies · last 20:14 · 1 new",
            "The message that started this thread cannot be shown here. · Newest reply, You: so be it · 1 reply · last Tue",
        ), speech().take(4))
        val blocked = speech()[4]
        assertTrue(blocked, "Tor" !in blocked && blocked.startsWith("20:02 · ") && blocked.endsWith("3 replies · last Mon"))
        assertEquals("message deleted · No replies yet.", speech()[5])
        for (row in listOf("Mira", "The message")) stop(row).press()
        compose.onNodeWithContentDescription("Back to #general").performClick()
        assertEquals(listOf(ThreadsAction.Open("a"), ThreadsAction.Open("b"), ThreadsAction.Back), asked)
    }

    /** That they did not come is not that there are none. */
    @Test fun threadsThatDoNotComeAreNotNone() {
        list(Loadable.Ready(emptyList())) { assertTrue("${speech()}", "No threads yet" in speech()) }
        list(Loadable.Loading) { assertTrue("${speech()}", speech().any { it.startsWith("loading") } && "No threads yet" !in speech()) }
        list(Loadable.Failed) {
            assertTrue("${speech()}", "No threads yet" !in speech())
            button("Try again").performClick()
            assertEquals(listOf<ThreadsAction>(ThreadsAction.TryAgain), asked)
        }
    }

    @Test fun whatIsPinnedLeadsToItsMessage() = page(pinned(Loadable.Ready(listOf(Pin("a", mira, "Mon 18:02", excerptOf("the rules")), Pin("b", Cast.tor.person(), "Tue 9:00", Excerpt.Blocked), Pin("c", mira, "Wed 9:00", null))))) {
        assertEquals(listOf("Pinned in #general", "Mira, Mon 18:02 · the rules", "Go to message"), speech().drop(1).take(3))
        assertTrue("${speech()}", speech().none { "Tor" in it } && speech().none { "Tue 9:00" in it } && speech().any { it.startsWith("Mira, Wed 9:00 · ") })
        for (go in stops().filter { it.speech() == listOf("Go to message") }) { later(); go.press() }
        assertEquals(listOf<ConversationAction>(ConversationAction.ToMessage("a"), ConversationAction.ToMessage("b"), ConversationAction.ToMessage("c")), sent)
    }

    @Test fun pinsThatDoNotComeAreNotNone() {
        page(pinned(Loadable.Ready(emptyList()))) { assertTrue("${speech()}", "Nothing is pinned here yet." in speech()) }
        page(pinned(Loadable.Loading)) { assertTrue("${speech()}", "Nothing is pinned here yet." !in speech() && "Loading pinned messages…" in speech()) }
        page(pinned(Loadable.Failed, Place.Dm(mira, "@mira"))) {
            assertTrue("${speech()}", "Nothing is pinned here yet." !in speech() && "Pinned messages could not be loaded." in speech() && speech().any { "Mira" in it })
            button("Try again").performClick()
            assertEquals(listOf<ConversationAction>(ConversationAction.LoadPins), sent)
        }
    }

    /** Said once, and not at all where they are there at once. All the while the sheet is as high. */
    @Test fun aReaderIsToldOfPinsOnlyIfTheyTakeAWhile() {
        val words = "Loading pinned messages…"
        fun isTold() = words in told()
        fun opened(test: () -> Unit) = page(channel.copy(typing = null)) {
            compose.mainClock.autoAdvance = false
            compose.runOnIdle { shown = pinned(Loadable.Loading) }
            compose.mainClock.advanceTimeByFrame()
            test()
            compose.mainClock.autoAdvance = true
        }
        opened {
            pass(400)
            val high = top("Pinned in")
            assertTrue("a quick sheet does not speak twice", !isTold())
            pass(200)
            assertTrue("${told()}", isTold())
            pass(6_000)
            assertTrue("once", !isTold())
            for (pins in listOf(Loadable.Ready(emptyList()), Loadable.Failed, Loadable.Ready(listOf(Pin("a", mira, "Mon 18:02", excerptOf("the rules")))))) {
                change(pinned(pins))
                pass(100)
                assertEquals("$pins", high, top("Pinned in"), 0f)
                assertTrue("nothing more is said", told().none { "oad" in it })
            }
        }
        opened {
            pass(300)
            change(pinned(Loadable.Ready(emptyList())))
            pass(1_000)
            assertTrue("${told()}", !isTold())
        }
    }
    private fun pass(ms: Long) { compose.mainClock.advanceTimeBy(ms); compose.waitForIdle() }

    /** Where rows change places by themselves a finger opens the wrong one. The next time the page is opened they are in order. */
    @Test fun noThreadChangesItsPlaceWhileOneLooks() {
        val before = listOf(answered("a", "the map"), answered("b", "the rope"), answered("c", "the key"))
        val after = listOf(answered("d", "the troll"), answered("c", "the key", 2, "20:14").copy(unread = 1), before[0], before[1])
        fun rows() = speech().filter { "Mira, 20:11" in it }.map { it.substringAfter("Mira, 20:11 · ").substringBefore(" · ") }
        list(Loadable.Ready(before)) {
            compose.runOnIdle { listed = Loadable.Ready(after) }
            compose.waitForIdle()
            assertEquals("a new one stands below", listOf("the map", "the rope", "the key", "the troll"), rows())
            assertTrue("each as it is now: ${speech()}", speech().any { it.endsWith("the key · 2 replies · last 20:14 · 1 new") })
        }
        list(Loadable.Ready(after)) { assertEquals(listOf("the troll", "the key", "the map", "the rope"), rows()) }
    }

    /** The finger keeps their order and nothing else. */
    @Test fun whatIsRemovedUnderAFingerIsGoneAtOnce() = list(Loadable.Ready(listOf(answered("a", "the map"), answered("b", "the rope"), answered("c", "the key")))) {
        val finger = compose.onNode(hasContentDescription("the rope", substring = true))
        finger.performTouchInput { down(center) }
        val before = top("Mira, 20:11 · the key")
        compose.runOnIdle { listed = Loadable.Ready(listOf(answered("a", "the map"), answered("c", "the key").copy(first = ThreadStart.Removed()))) }
        compose.waitForIdle()
        nowhere("the key")
        nowhere("the rope")
        assertEquals("nothing moves", before, top("message deleted"), 0f)
        compose.onRoot().performTouchInput { up() }
        compose.waitForIdle()
        assertTrue("and now it does", top("message deleted") < before)
        assertEquals("nothing was opened", emptyList<ThreadsAction>(), asked)
    }

    /** As in a channel: where what is new begins, and there it opens. */
    @Test fun aThreadOpensWhereWhatIsNewBegins() = page(thread(row("a"), ConversationRow.Replies(60), *(1..30).map { row("$it") }.toTypedArray(), ConversationRow.New, *(31..60).map { row("$it") }.toTypedArray()).let { it.copy(content = (it.content as Content.Rows).copy(startAt = StartAt.New)) }) {
        assertTrue("${speech()}", "New messages" in speech() && speech().any { it.endsWith("text of 31") } && speech().none { it.endsWith("text of 60") })
    }

    /** By a word and not by the colour alone. */
    @Test fun whatIsNewInAThreadIsSaid() {
        fun answered(unread: Int) = state(row("a").let { it.copy(message = it.message.copy(thread = ThreadChip(4, "20:32", unread))) }, if (unread > 0) 2 else 0)
        page(answered(unread = 2)) {
            assertTrue("${speech()}", "Threads, 2 with new replies" in speech() && speech().any { it.endsWith("4 replies · last 20:32 · 2 new") })
            stop("Threads, 2").press()
            assertEquals(listOf<ConversationAction>(ConversationAction.OpenThreads), sent)
            change(answered(unread = 0))
            assertTrue("${speech()}", "Threads" in speech() && speech().any { it.endsWith("4 replies · last 20:32") })
        }
    }
    private fun state(row: ConversationRow, threads: Int) = channel.copy(typing = null, place = Place.Channel("general", "Midgard Crew", 5, threads), content = Content.Rows(listOf(row)))

    /** It takes the place of the sentence, and nobody is told: they know the thread already. */
    @Test fun aFirstMessageThatComesLaterTakesItsPlace() = page(thread(ConversationRow.FirstMissing, ConversationRow.Replies(1), row("b"))) {
        val (sentence, before) = "The message that started this thread cannot be shown here." to told()
        assertTrue("${speech()}", sentence in speech())
        val at = top(sentence)
        change(thread(row("a"), ConversationRow.Replies(1), row("b")))
        nowhere(sentence)
        assertEquals(at, top("Mira, 20:11 · text of a"), 12 * stop("Mira, 20:11 · text of a").density)
        assertEquals(before, told())
    }

    /** The engine's list says nothing of a message without words, so the row is made from the message itself. It never has an empty line. */
    @Test fun aThreadCanBeginWithAPicture() {
        val picture = message("a", mira, "20:11", text("")).copy(files = listOf(FileCard.Picture("p", PictureRef("p"), PictureState.Ready)))
        fun first(message: MessageRow?) = threadStart(message, "Mon 20:11")
        assertEquals(ThreadStart.Said(mira, "Mon 20:11", excerptOf("the map")), first(message("a", mira, "20:11", text("the map"))))
        assertEquals(listOf(ThreadStart.Missing, ThreadStart.Missing, ThreadStart.Removed()), listOf(null, picture.copy(body = MessageBody.Unreadable), picture.copy(body = MessageBody.Deleted())).map { first(it) })
        assertEquals("of whoever is blocked nothing is said", ThreadStart.Said(mira, "Mon 20:11", Excerpt.Blocked), first(picture.copy(body = MessageBody.Blocked(null))))
        for ((message, words) in listOf(picture to "a picture", picture.copy(files = listOf(FileCard.File("f", "map.pdf", "1 MB", FileState.Ready))) to "a file")) list(Loadable.Ready(listOf(answered("a", "it").copy(first = first(message))))) {
            assertTrue("${speech()}", "Mira, Mon 20:11 · $words · 1 reply · last Tue" in speech())
        }
    }

    /** What is new in it is a number only where the app knows it, and nobody is told of "0 new". */
    @Test fun whatIsNotKnownToBeNewIsNoNumber() {
        for (unread in listOf(null, 0)) list(Loadable.Ready(listOf(answered("a", "the map").copy(unread = unread)))) { nowhere(" new") }
    }

    /** Whoever blocks somebody while the list is open: their words are gone at once, and nothing moves. */
    @Test fun whoIsBlockedGoesFromTheOpenPins() {
        val (rota, last) = Pin("b", mira, "Tue 9:00", excerptOf("the rota ".repeat(12))) to Pin("c", Cast.tor.person(), "Wed 9:00", excerptOf("the last"))
        page(pinned(Loadable.Ready(listOf(rota, last)))) {
            val before = top("Tor, Wed 9:00")
            compose.mainClock.autoAdvance = false
            compose.runOnIdle { shown = pinned(Loadable.Ready(listOf(rota.copy(excerpt = Excerpt.Blocked), last))) }
            repeat(3) { compose.mainClock.advanceTimeByFrame(); compose.waitForIdle() }
            nowhere("the rota")
            nowhere("Mira")
            nowhere("Tue 9:00")
            compose.mainClock.autoAdvance = true
            compose.waitForIdle()
            assertEquals(before, top("Tor, Wed 9:00"), 0f)
            assertTrue("once it has faded, nor to see", parts().none { node -> node.config.getOrNull(SemanticsProperties.Text).orEmpty().any { "Tue 9:00" in it.text || "the rota" in it.text } })
            // And back: as it was, with nothing left over it.
            change(pinned(Loadable.Ready(listOf(rota, last))))
            assertEquals("${speech()}", 1, speech().count { "the rota" in it })
        }
    }

    private fun nowhere(words: String) = assertTrue("${speech()}", speech().none { words in it })
    private fun gone(id: String) = row(id).let { it.copy(message = it.message.copy(body = MessageBody.Deleted(), actions = emptyList())) }

    /** While one reads it, by whoever: its words are nowhere, and what others have answered stays. */
    @Test fun whatIsRemovedGoesFromAnOpenThread() = page(thread(row("a"), ConversationRow.Replies(2), row("b"), row("c"))) {
        change(thread(row("a"), ConversationRow.Replies(1), gone("b"), row("c")))
        nowhere("text of b")
        assertTrue("${speech()}", "1 reply" in speech() && speech().any { it.endsWith("text of a") } && speech().any { "message deleted" in it })
        change(thread(gone("a"), ConversationRow.Replies(1), gone("b"), row("c")))
        nowhere("text of a")
        assertTrue("${speech()}", speech().any { it.endsWith("text of c") } && "Reply in thread" in speech())
        // And what is changed reads as it does now.
        change(thread(gone("a"), ConversationRow.Replies(1), gone("b"), row("c").let { it.copy(message = it.message.copy(body = text("another"))) }))
        nowhere("text of c")
        assertTrue("${speech()}", speech().any { it.endsWith("another") })
    }

    /** Its row keeps its place, so nothing moves under a finger, and its words are out of reach at once, also while they fade. Nothing is told: nobody asked about it. */
    @Test fun whatIsRemovedKeepsItsPlaceInTheOpenPins() {
        val (rules, rota, last) = Triple(Pin("a", mira, "Mon 18:02", excerptOf("the rules")), Pin("b", mira, "Tue 9:00", excerptOf("the rota ".repeat(12))), Pin("c", mira, "Wed 9:00", excerptOf("the last")))
        page(pinned(Loadable.Ready(listOf(rules, rota, last)))) {
            val before = listOf("Mira, Tue 9:00", "Mira, Wed 9:00").map(::top)
            val told = told()
            compose.mainClock.autoAdvance = false
            compose.runOnIdle { shown = pinned(Loadable.Ready(listOf(rules, PinRemoved("b"), last))) }
            repeat(3) { compose.mainClock.advanceTimeByFrame(); compose.waitForIdle() }
            nowhere("the rota")
            nowhere("Tue 9:00")
            assertEquals(2, stops().count { it.speech() == listOf("Go to message") })
            compose.mainClock.autoAdvance = true
            compose.waitForIdle()
            assertEquals("${speech()}", listOf("Mira, Mon 18:02 · the rules", "Go to message", "message deleted", "Mira, Wed 9:00 · the last", "Go to message"), speech().drop(2))
            assertEquals(before, listOf("message deleted", "Mira, Wed 9:00").map(::top))
            assertEquals(told, told())
        }
        // The next time it has only what it needs.
        page(pinned(Loadable.Ready(listOf(PinRemoved("b"), last)))) { assertTrue("${top("Mira, Wed 9:00") - top("message deleted")}", top("Mira, Wed 9:00") - top("message deleted") < 100 * stop("message deleted").density) }
    }
    private fun told() = parts().filter { SemanticsProperties.LiveRegion in it.config }.flatMap { it.speech() }.filter { it.isNotEmpty() }

    /** A long answer that goes leaves the next one where it is. */
    @Test fun whatIsRemovedKeepsItsPlaceInTheOpenThread() {
        fun long(gone: Boolean) = thread(row("a"), ConversationRow.Replies(2), if (gone) gone("b") else row("b").let { it.copy(message = it.message.copy(body = text("text of b ".repeat(20)))) }, row("c"))
        page(long(gone = false)) {
            val before = listOf("Mira, 20:11 · text of b", "Mira, 20:11 · text of c").map(::top)
            compose.mainClock.autoAdvance = false
            compose.runOnIdle { shown = long(gone = true) }
            repeat(3) { compose.mainClock.advanceTimeByFrame(); compose.waitForIdle() }
            nowhere("text of b")
            compose.mainClock.autoAdvance = true
            compose.waitForIdle()
            assertEquals(before[1], top("Mira, 20:11 · text of c"), 1f)
            assertTrue("${speech()}", speech().any { "message deleted" in it })
        }
    }

    @Test fun whatIsRemovedGoesFromTheOpenListOfThreads() = list(Loadable.Ready(listOf(answered("a", "the map", 2, "20:14"), answered("b", "the rope")))) {
        compose.runOnIdle { listed = Loadable.Ready(listOf(answered("a", "the map", 2, "20:14").copy(first = ThreadStart.Removed()), answered("b", "the rope"))) }
        compose.waitForIdle()
        nowhere("the map")
        assertTrue("${speech()}", speech().any { it.startsWith("message deleted · 2 replies") })
    }

    /** The app names what it holds, where it knows. Where it does not, the page claims nothing. */
    @Test fun aPinnedPictureIsNotSaidToBeUnreadable() = page(pinned(Loadable.Ready(listOf(Pin("a", mira, "Mon 18:02", Excerpt.Holds(Enclosed.Picture)), Pin("b", mira, "Tue 9:00", null))))) {
        assertTrue("${speech()}", "Mira, Mon 18:02 · a picture" in speech() && "Mira, Tue 9:00 · This message cannot be shown here." in speech())
        nowhere("could not be read")
    }

    /** More than fifty do not come. */
    @Test fun aListOfThreadsSaysWhereItStops() {
        fun threads(count: Int) = Loadable.Ready(List(count) { answered("$it", "thread $it") })
        val words = "The newest 50 threads are shown."
        for ((count, isSaid) in listOf(49 to false, 50 to true)) list(threads(count)) {
            compose.onNode(hasScrollToIndexAction()).performScrollToIndex(count - 1)
            compose.onNode(hasScrollToIndexAction()).performTouchInput { swipeUp() }
            compose.waitForIdle()
            assertEquals("$count: ${speech()}", isSaid, words in speech())
        }
    }

    /** Path 3: from a notification to the message, a reply, and back to Home. */
    @Test fun pathThreeCanBeWalkedByTouch() = gallery("walk" to "3") {
        val map = stops().first { SemanticsActions.CustomActions in it.config && it.speech().joinToString().contains("the map from saturday") }
        compose.runOnUiThread { map.config[SemanticsActions.CustomActions].single { it.label == "Reply" }.action() }
        compose.waitForIdle()
        compose.mainClock.advanceTimeBy(1_000)
        assertTrue("${said()}", said().any { it.startsWith("Replying to Mira") })
        compose.onNode(hasSetTextAction()).assertIsFocused()
        field().performTextInput("found it")
        compose.onNodeWithContentDescription("Send").performClick()
        compose.waitForIdle()
        assertTrue("${said()}", said().any { it.startsWith("Ada, 20:14") && "found it" in it } && said().none { it.startsWith("Replying to") })
        compose.onNodeWithContentDescription("Back to Midgard Crew").performClick()
        compose.waitForIdle()
        for (tab in listOf("Home", "Messages", "Activity", "You")) assertTrue("${said()}", said().any { it.startsWith(tab) })
        assertTrue(parts().none { it.config.getOrNull(SemanticsProperties.EditableText) != null })
    }
}
