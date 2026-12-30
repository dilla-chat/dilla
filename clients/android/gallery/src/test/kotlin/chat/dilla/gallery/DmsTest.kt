package chat.dilla.gallery

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.MayShorten
import chat.dilla.design.Sizes
import chat.dilla.home.DmPreview
import chat.dilla.home.DmRow
import chat.dilla.home.DmSheet
import chat.dilla.home.DmsAction
import chat.dilla.home.DmsScreen
import chat.dilla.home.DmsState
import chat.dilla.home.HomeTab
import chat.dilla.home.NewDmAction
import chat.dilla.home.NewDmFailure
import chat.dilla.home.NewDmScreen
import chat.dilla.home.NewDmState
import chat.dilla.home.NotifyChoiceState
import chat.dilla.home.Pickable
import chat.dilla.model.CallBar
import chat.dilla.model.CallBarAction
import chat.dilla.model.CallBarState
import chat.dilla.model.CallPlace
import chat.dilla.model.ConnectionLine
import chat.dilla.model.Loadable
import chat.dilla.model.Mark
import chat.dilla.model.NotifyChoice
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class DmsTest : OnPhone(home) {
    private val sent = mutableListOf<DmsAction>()
    private val asked = mutableListOf<NewDmAction>()
    private val rows = (dms.rows as Loadable.Ready).value
    private val mira = rows.first()
    private fun dms(state: DmsState, test: () -> Unit) = show({ DmsScreen(state) { sent += it } }, test = test)
    private fun choose(state: NewDmState, width: Int = 412, height: Int = 915, text: Float = 1f, test: () -> Unit) = show({ NewDmScreen(state) { asked += it } }, width, height, text, test = test)
    private fun stop(start: String): SemanticsNode = stops().first { it.speech().joinToString(" · ").startsWith(start) }
    private fun row(name: String) = DmRow(idOf(name), listOf(Cast.mira.person()), name, DmPreview.NoMessages, "", Mark.None, muted = false, callTime = null)
    private fun namesFromTop() = stops().filter { it.config.getOrNull(SemanticsProperties.CollectionItemInfo) != null }.sortedBy { it.boundsInRoot.top }.map { it.speech().first().substringBefore(" · ") }

    // The conversations

    @Test fun aLoadingListOfConversationsIsNotAnEmptyOne() = dms(dms.copy(rows = Loadable.Loading)) {
        assertTrue("${said()}", "Loading conversations…" in said())
        assertTrue("${said()}", said().none { "0 " in it || "No direct messages" in it })
        for (name in listOf("Search", "Message someone")) compose.onNodeWithContentDescription(name).performClick()
        compose.onNode(hasText("Home")).performClick()
        assertEquals(listOf(DmsAction.Search, DmsAction.New, DmsAction.Tab(HomeTab.Home)), sent)
    }

    @Test fun whoHasNoConversationsIsToldHowToBegin() = open("G-1.1") {
        assertTrue("${said()}", "0 conversations" in said())
        stop("Direct messages stay between you")
        button("Message someone").performClick()
    }

    @Test fun aListThatDidNotComeCanBeAskedForAgain() = dms(dms.copy(rows = Loadable.Failed)) {
        assertTrue("nobody has counted", said().none { "conversations" in it })
        button("Try again").performClick()
        assertEquals(listOf(DmsAction.TryAgain), sent)
    }

    @Test fun theConversationsStayWithoutAConnection() = dms(dms.copy(connection = ConnectionLine.Offline, online = 0)) {
        stop("Offline")
        stop("Mira · ")
        assertTrue("${said()}", "4 conversations" in said())
    }

    @Test fun aConversationOpensAndItsSheetToo() = dms(dms) {
        compose.onNodeWithContentDescription("Mira · ", substring = true).run { performClick(); performTouchInput { longClick() } }
        stop("Mira · ").config[SemanticsActions.CustomActions].single { it.label == "Mark as read" }.action()
        assertEquals(listOf(DmsAction.Open(mira.id), DmsAction.Actions(mira.id), DmsAction.MarkRead(mira.id)), sent)
    }

    @Test fun theSheetOfAConversationOffersWhatFits() {
        val sheet = DmSheet.Actions(mira.id, "Mira", isUnread = true, muted = false, notify = null)
        dms(dms.copy(sheet = sheet)) {
            for (text in listOf("Mark as read", "Mute")) button(text).performClick()
            compose.onNodeWithText("Notify").performClick()
            assertEquals(listOf(DmsAction.MarkRead(mira.id), DmsAction.Mute(mira.id, true), DmsAction.AskNotify(mira.id)), sent)
        }
        sent.clear()
        dms(dms.copy(sheet = sheet.copy(isUnread = false, muted = true))) {
            compose.onNodeWithText("Mark as read").assertDoesNotExist()
            button("Unmute").performClick()
            assertEquals(listOf(DmsAction.Mute(mira.id, false)), sent)
        }
    }

    /** What "default" means for a conversation is the phone's own setting, not that of a server. */
    @Test fun aConversationNotifiesAsThePhoneDoesUntilItIsSet() = dms(dms.copy(sheet = DmSheet.Notify(mira.id, NotifyChoiceState.Conversation("Mira", null, phoneChoice = NotifyChoice.All), failed = "E_STORE"))) {
        assertTrue("${stops().map { it.speech() }}", stops().any { it.speech() == listOf("Notify: default", "all messages") })
        assertTrue("${said()}", said().any { "E_STORE" in it })
        compose.onNode(hasText("Notify: nothing")).performClick()
        assertEquals(listOf(DmsAction.Notify(mira.id, NotifyChoice.Nothing)), sent)
    }

    @Test fun aCallStaysInReach() = dms(dms.copy(callBar = CallBar(CallPlace.Dm(idOf(Cast.mira.id), "Mira"), "02:14", CallBarState.Connected))) {
        assertTrue("${stops().map { it.speech() }}", controls().any { it.speech().any { text -> "call with Mira" in text } })
        controls().first { it.speech().any { text -> "call with Mira" in text } }.press()
        assertTrue("$sent", sent.single() is DmsAction.OnCall)
    }

    /** A message comes while the finger is down, and its conversation goes to the top. */
    @Test fun theListDoesNotJumpWhenARowMovesUp() {
        var shown by mutableStateOf(listOf("One", "Two", "Three").map(::row))
        show({ DmsScreen(dms.copy(rows = Loadable.Ready(shown))) { sent += it } }) {
            val two = compose.onNodeWithContentDescription("Two", substring = true)
            two.performTouchInput { down(center) }
            compose.runOnIdle { shown = listOf("Three", "One", "Two").map(::row) }
            assertEquals("nothing moves under a finger", listOf("One", "Two", "Three"), namesFromTop())
            compose.onNode(hasScrollToIndexAction()).performTouchInput { up() }
            compose.waitForIdle()
            assertEquals(listOf(DmsAction.Open(idOf("Two"))), sent)
            assertEquals(listOf("Three", "One", "Two"), namesFromTop())
        }
    }

    /** At the top the newest comes into sight; further down nothing moves. */
    @Test fun whatIsNewComesIntoSightAtTheTopOnly() {
        var shown by mutableStateOf(List(100) { row("Nr $it") })
        show({ DmsScreen(dms.copy(rows = Loadable.Ready(shown))) { sent += it } }) {
            val list = compose.onNode(hasScrollToIndexAction())
            assertEquals(100, list.fetchSemanticsNode().asAndroidAsks(compose)?.collectionInfo?.rowCount)
            assertTrue("${stops().size} stops", stops().size < 40)
            compose.runOnIdle { shown = listOf(row("New")) + shown }
            compose.waitForIdle()
            assertEquals("New", namesFromTop().first())
            stop("New").let { assertTrue("all of it, and not its edge", it.boundsInRoot.height >= it.size.height) }
            list.performScrollToNode(hasContentDescription("Nr 60", substring = true))
            val before = namesFromTop()
            compose.runOnIdle { shown = listOf(row("Newer")) + shown }
            compose.waitForIdle()
            assertEquals(before, namesFromTop())
        }
    }

    /** The conversation that is the highest in sight gets a message, and goes to the top without the reader. */
    @Test fun nobodyFollowsTheRowThatMovesUp() {
        var shown by mutableStateOf(List(100) { row("Nr $it") })
        show({ DmsScreen(dms.copy(rows = Loadable.Ready(shown))) { sent += it } }) {
            val list = compose.onNode(hasScrollToIndexAction())
            fun places() = stops().filter { it.config.getOrNull(SemanticsProperties.CollectionItemInfo) != null }.associate { it.speech().first().substringBefore(" · ") to it.positionInRoot.y }
            for ((at, down) in listOf(60 to 0f, 60 to 30f, 1 to 0f)) {
                compose.runOnIdle { shown = List(100) { row("Nr $it") } }
                list.performScrollToIndex(at)
                if (down > 0) list.performTouchInput { down(center); moveBy(Offset(0f, -viewConfiguration.touchSlop - down)); up() }
                compose.waitForIdle()
                val before = places()
                // Of the row above it a little is seen in the space at the top.
                val highest = "Nr $at"
                val below = before.filterValues { it > before.getValue(highest) }
                compose.runOnIdle { shown = shown.first { it.title == highest }.let { listOf(it) + (shown - it) } }
                compose.waitForIdle()
                val after = places()
                assertFalse("$highest has gone up", after.any { (name, y) -> name == highest && y >= before.getValue(highest) - 1 })
                for ((name, y) in below) assertEquals("$name, from $at", y, after.getValue(name), 1f)
                // The two that are the highest now, at once.
                val next = after.filterValues { it >= before.getValue(highest) - 1 }.entries.sortedBy { it.value }.take(2).map { it.key }
                compose.runOnIdle { shown = shown.filter { it.title in next } + shown.filter { it.title !in next } }
                compose.waitForIdle()
                val last = places()
                for ((name, y) in below - next.toSet()) assertEquals("$name after two, from $at", y, last.getValue(name), 1f)
            }
        }
    }

    /** One for the conversation that is first already, and one for the highest row in sight. */
    @Test fun twoMessagesAtOncePullNobodyAlong() {
        var shown by mutableStateOf(List(100) { row("Nr $it") })
        show({ DmsScreen(dms.copy(rows = Loadable.Ready(shown))) { sent += it } }) {
            compose.onNode(hasScrollToIndexAction()).performScrollToIndex(60)
            val before = stop("Nr 61").positionInRoot.y
            compose.runOnIdle { shown = listOf(shown[0], shown[60]) + shown.filterIndexed { at, _ -> at != 0 && at != 60 } }
            compose.waitForIdle()
            assertEquals(before, stop("Nr 61").positionInRoot.y, 1f)
        }
    }

    // Whom to write to

    private val people = (whom.people as Loadable.Ready).value

    @Test fun onePersonIsWrittenToAndMoreAreAGroup() {
        for ((chosen, text) in listOf(0 to "Message", 1 to "Message", 2 to "Start group")) choose(whom.copy(chosen = chosen)) {
            assertEquals(text, chosen == 0, isOff(text))
            if (chosen > 0) button(text).performClick()
        }
        assertEquals(listOf(NewDmAction.Start, NewDmAction.Start), asked)
    }

    @Test fun aReaderHearsWhoIsTicked() = choose(whom) {
        assertEquals(listOf(true, true, false, false, false), people.map { stop(it.person.name).config[SemanticsProperties.ToggleableState] == ToggleableState.On })
        stop("Mira · @mira · online")
        compose.onNodeWithContentDescription("Sam", substring = true).performClick()
        compose.onNodeWithContentDescription("Mira", substring = true).performClick()
        assertEquals(listOf(NewDmAction.Pick(Cast.sam.person().id, true), NewDmAction.Pick(Cast.mira.person().id, false)), asked)
    }

    @Test fun nobodyJoinsAGroupThatIsFull() = choose(whom.copy(chosen = 9)) {
        assertEquals(listOf(false, false, true, true, true), people.map { SemanticsProperties.Disabled in stop(it.person.name).config })
        assertFalse(isOff("Start group"))
    }

    @Test fun aSearchShowsOnlyWhomItFinds() {
        choose(whom) {
            field().performTextInput("sa")
            assertEquals(listOf(NewDmAction.Search("sa")), asked)
        }
        choose(whom.copy(query = "zed", people = Loadable.Ready(emptyList()))) {
            stop("No members match “zed”.")
            assertFalse("who is ticked stays, also out of sight", isOff("Start group"))
            compose.onNodeWithText("No one else is in this server yet", substring = true).assertDoesNotExist()
        }
    }

    @Test fun nobodyToWriteToIsSaid() {
        choose(whom.copy(people = Loadable.Ready(emptyList()), chosen = 0)) {
            stop("No one else is in this server yet. Invite people first, then message them here.")
            compose.onNode(hasSetTextAction()).assertDoesNotExist()
            compose.onNodeWithText("Message").assertDoesNotExist()
            compose.onNodeWithContentDescription("Back").performClick()
            assertEquals(listOf(NewDmAction.Back), asked)
        }
        choose(whom.copy(people = Loadable.Ready(emptyList()), chosen = 0, hasServer = false)) {
            assertTrue("${said()}", said().none { "in this server" in it || "of this server" in it })
        }
    }

    @Test fun aConversationIsOpenedOnce() = choose(whom.copy(opening = true)) {
        assertTrue(people.all { SemanticsProperties.Disabled in stop(it.person.name).config })
        assertTrue("${said()}", controls().none { it.speech().any { text -> text == "Start group" } })
    }

    /** The same people would be refused again, so nothing offers that. */
    @Test fun aRefusalThatStaysIsNotToBeTriedAgain() {
        val one = whom.copy(chosen = 1)
        for ((state, sentence) in listOf(
            one.copy(failure = NewDmFailure.CannotReceive) to "The person you picked cannot receive messages. Pick somebody else.",
            whom.copy(failure = NewDmFailure.CannotReceive) to "One of the people you picked cannot receive messages. Pick somebody else.",
            whom.copy(failure = NewDmFailure.TooMany) to "The group is too large. Pick fewer people.",
        )) choose(state) {
            assertTrue("${said()}", said().any { sentence in it })
            assertTrue("${said()}", said().none { "again" in it })
            assertTrue(sentence, isOff(if (state.chosen == 1) "Message" else "Start group"))
        }
    }

    /** The group may be there, and another try makes a second. With one person it is the same conversation again. */
    @Test fun anAnswerThatWasLostIsNoRefusal() {
        choose(whom.copy(failure = NewDmFailure.NoAnswer)) {
            assertTrue("${said()}", said().any { "Dilla does not know whether the group was made. Look in your conversations before you start it again." in it })
            assertTrue("${said()}", said().none { "did not work" in it || "Try again" in it })
            assertFalse(isOff("Start group"))
        }
        choose(whom.copy(chosen = 1, failure = NewDmFailure.NoAnswer)) { assertTrue("${said()}", said().any { "Couldn’t reach the server. Try again." in it } && said().none { "group was made" in it }) }
    }

    @Test fun aFailureIsNeverSaidInTheServersWords() {
        choose(whom.copy(failure = NewDmFailure.Failed("E_INTERNAL"))) { assertTrue("${said()}", said().any { "E_INTERNAL" in it }) }
        choose(whom.copy(failure = NewDmFailure.Failed("Call this number"))) {
            assertTrue("${said()}", said().none { "number" in it })
            assertTrue("${said()}", said().any { "That didn’t work. Try again." in it })
        }
    }

    /** Nobody starts a group without knowing with whom. */
    @Test fun whoIsPickedOutOfSightIsCounted() {
        choose(whom) { assertTrue("${said()}", said().none { "picked" in it }) }
        choose(whom.copy(query = "zed", people = Loadable.Ready(emptyList()))) { stop("2 picked") }
        choose(whom.copy(query = "mi", people = Loadable.Ready(people.take(1)))) { stop("2 picked") }
    }

    @Test fun thePeopleAreCounted() {
        fun count() = compose.onNode(hasScrollToIndexAction()).fetchSemanticsNode().asAndroidAsks(compose)?.collectionInfo?.rowCount
        choose(whom) { assertEquals(5, count()) }
        choose(whom.copy(query = "sa", people = Loadable.Ready(people.subList(2, 3)))) { assertEquals(1, count()) }
    }

    /** What is under a title is a sentence here, and wraps. */
    @Test fun aSentenceUnderATitleIsNeverCut() = choose(whom, 360, 640, text = 2f) {
        val line = compose.onNodeWithText("Pick a member of this server.", useUnmergedTree = true).fetchSemanticsNode()
        assertFalse(MayShorten in line.config)
        assertTrue("in two lines", line.layout().lineCount > 1 && !line.layout().hasVisualOverflow)
    }

    @Test fun whatIsOnItsWayIsDrawn() = dms(dms.copy(rows = Loadable.Loading)) {
        // The middle of the first disc.
        val header = stop("Loading conversations…")
        val at = header.boundsInRoot.bottom + ((Sizes.headerHomePaddingBottom + Sizes.listPadding + Sizes.skeletonRow / 2).value * header.density)
        assertNotEquals(Colors.ground.toArgb(), painted(header).getPixel(((Sizes.marginRow + Sizes.avatarMessage / 2).value * header.density).toInt(), at.toInt()))
    }

    /** Also with the keyboard open and the largest text the button is never lost: it stands under the list, or as its last row. */
    @Test fun theWayOnIsInReachOnASmallPhone() {
        for ((width, height) in listOf(360 to 640, 640 to 360, 412 to 915)) for (text in listOf(1f, 2f)) choose(whom, width, height, text) {
            if (height > width) {
                field().performClick()
                showKeyboard()
                assertEquals("the field keeps the keyboard", true, field().fetchSemanticsNode().config[SemanticsProperties.Focused])
            }
            val last = hasContentDescription("Kari", substring = true)
            compose.onNode(hasScrollToIndexAction()).performScrollToNode(last)
            assertWhole("the last person, $width x $height at $text", compose.onNode(last).fetchSemanticsNode(), keyboard = height > width, height)
            val start = hasText("Start group")
            if (compose.onAllNodes(start).fetchSemanticsNodes().none { it.boundsInRoot.height >= it.size.height }) compose.onNode(hasScrollToIndexAction()).performScrollToNode(start)
            assertWhole("$width x $height at $text", compose.onNode(start).fetchSemanticsNode(), keyboard = height > width, height)
        }
    }

    /** The sentence makes the foot higher than the list has room for, and it becomes the last row: whoever has pressed the button sees both. */
    @Test fun aGroupThatFailsSaysSoInSight() {
        val many = whom.copy(people = Loadable.Ready(List(30) { Pickable(Cast.sam.person().copy(id = idOf("p$it"), name = "Nr $it"), picked = it < 2) }))
        for (text in listOf(1f, 2f)) for (failure in listOf(NewDmFailure.NoAnswer, NewDmFailure.Failed("E_INTERNAL"))) {
            var shown by mutableStateOf(many)
            show({ NewDmScreen(shown) { asked += it } }, 360, 640, text) {
                field().performClick()
                showKeyboard()
                val start = hasText("Start group")
                if (compose.onAllNodes(start).fetchSemanticsNodes().isEmpty()) compose.onNode(hasScrollToIndexAction()).performScrollToNode(start)
                compose.runOnIdle { shown = many.copy(opening = true) }
                compose.waitForIdle()
                compose.runOnIdle { shown = many.copy(failure = failure) }
                compose.waitForIdle()
                val sentence = stops().first { it.speech().any { words -> if (failure == NewDmFailure.NoAnswer) "group was made" in words else "E_INTERNAL" in words } }
                val under = field().fetchSemanticsNode().boundsInRoot.bottom
                assertTrue("the sentence at $text begins at ${sentence.positionInRoot.y}, the field ends at $under", sentence.positionInRoot.y >= under && sentence.boundsInRoot.height >= 20 * text * sentence.density)
                if (text == 1f) { assertWhole("the button", compose.onNode(start).fetchSemanticsNode()); assertWhole("the sentence", sentence) }
                // It is no hold: who scrolls away stays away.
                compose.onNode(hasScrollToIndexAction()).performScrollToIndex(0)
                compose.runOnIdle { shown = shown.copy(query = "n") }
                compose.waitForIdle()
                stop("Nr 0")
                // The same once more: the app takes the first sentence away as it starts again, and the second comes into sight as the first did.
                compose.runOnIdle { shown = shown.copy(opening = true, failure = null) }
                compose.waitForIdle()
                compose.runOnIdle { shown = shown.copy(opening = false, failure = failure) }
                compose.waitForIdle()
                stops().first { it.speech().any { words -> if (failure == NewDmFailure.NoAnswer) "group was made" in words else "E_INTERNAL" in words } }.let { again ->
                    assertTrue("again at $text: ${again.boundsInRoot}", again.boundsInRoot.height >= 20 * text * again.density && again.positionInRoot.y >= field().fetchSemanticsNode().boundsInRoot.bottom)
                }
            }
        }
    }

    /** On its side with a keyboard there is room for a row, and the button is not what takes it. */
    @Test fun somebodyCanBeTickedBesideAKeyboard() {
        for (text in listOf(1f, 2f)) show({ NewDmScreen(whom) { asked += it } }, 640, 360, text, keyboard = 180) {
            val list = compose.onNode(hasScrollToIndexAction())
            // Without any room it would be scrolled for ever.
            list.fetchSemanticsNode().let { assertTrue("at $text the list has room", it.size.height >= 48 * it.density) }
            list.performScrollToNode(hasContentDescription("Björn", substring = true))
            asked.clear()
            // The field takes the most of it, and stays.
            list.performTouchInput { click(bottomCenter.copy(y = bottom - 8.dp.toPx())) }
            assertTrue("at $text: $asked", asked.single() is NewDmAction.Pick)
        }
    }
}
