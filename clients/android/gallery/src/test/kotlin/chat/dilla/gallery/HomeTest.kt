package chat.dilla.gallery

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import chat.dilla.design.Colors
import chat.dilla.design.Sizes
import chat.dilla.design.plain
import chat.dilla.home.HomeAction
import chat.dilla.home.HomeRow
import chat.dilla.home.HomeRows
import chat.dilla.home.HomeScreen
import chat.dilla.home.HomeSheet
import chat.dilla.home.HomeState
import chat.dilla.home.HomeTab
import chat.dilla.home.LeaveState
import chat.dilla.home.NotifyChoiceState
import chat.dilla.home.RemoveState
import chat.dilla.home.ServersState
import chat.dilla.model.Mark
import chat.dilla.model.NotifyChoice
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class HomeTest : OnPhone(home) {
    /** R5-4: Home's history card while it restores, once it is restored, and where some could not be: that one stays until closed. */
    @Test fun theHistoryCardSaysHowFarTheRestoreIs() {
        open("R5-4-restoring") {
            compose.onNode(hasText("Restoring your history")).assertExists()
            compose.onNode(hasText("3 of 10")).assertExists()
        }
        open("R5-4-restored") {
            val done = stops().single { "Your history is restored." in it.speech().joinToString() }
            assertEquals("it is told without a touch", androidx.compose.ui.semantics.LiveRegionMode.Polite, done.config.getOrNull(SemanticsProperties.LiveRegion))
            compose.onNode(hasText("10 of 10")).assertExists()
        }
        open("R5-4-some-could-not-be-restored") {
            compose.onNode(hasText("Some of your history couldn’t be restored.")).assertExists()
            compose.onNode(hasClickAction() and hasContentDescription("Close")).performClick()
            compose.waitForIdle()
            compose.onNode(hasText("Some of your history couldn’t be restored.")).assertDoesNotExist()
        }
    }

    private val channels = (main.rows as HomeRows.Ready).rows.filterIsInstance<HomeRow.Channel>()
    private val general = channels.first()
    private val loot = channels[1]
    private val sent = mutableListOf<HomeAction>()
    private fun home(state: HomeState, text: Float = 1f, width: Int = 412, height: Int = 915, test: () -> Unit) = show({ HomeScreen(state) { sent += it } }, width, height, text, test = test)
    private fun with(vararg rows: HomeRow) = main.copy(rows = HomeRows.Ready(rows.toList()))
    private fun stop(start: String): SemanticsNode = stops().first { it.speech().joinToString(" · ").startsWith(start) }
    private fun SemanticsNode.actions() = config.getOrNull(SemanticsActions.CustomActions).orEmpty().map { it.label }
    private fun back() {
        compose.runOnUiThread { (content.context as androidx.activity.ComponentActivity).onBackPressedDispatcher.onBackPressed() }
        compose.waitForIdle()
    }

    // The list of channels

    @Test fun aLoadingListKeepsItsHeaderAndTabs() = home(main.copy(rows = HomeRows.Loading)) {
        compose.onNodeWithContentDescription("Search").performClick()
        compose.onNode(hasText("You") and hasClickAction()).performClick()
        compose.onNodeWithContentDescription("Midgard Crew. Switch server. 2 mentions in other servers").performClick()
        assertEquals(listOf(HomeAction.Search, HomeAction.Tab(HomeTab.You), HomeAction.OpenServers), sent)
    }

    @Test fun aRowThatIsStillCheckedShowsNoFalseCount() = home(with(loot.copy(checking = true, mark = Mark.New(9)))) {
        assertTrue(said().any { "checking with the server…" in it })
        assertTrue("${said()}", parts().none { part -> part.speech().any { "9" in it } })
        assertEquals("nothing is known to be unread", listOf("Channel actions"), stop("loot, channel").actions())
    }

    @Test fun aMutedChannelSaysSoAndShowsNoCount() = home(with(general.copy(muted = true))) {
        assertTrue("${said()}", said().any { it.startsWith("general, channel · muted") })
        part("muted")
        assertTrue(parts().none { part -> part.speech().any { it == "3 new" } })
    }

    @Test fun aFoldedCategoryKeepsItsUnreadChannels() = open("C-2.2") {
        for (shown in listOf("Raids · 2 of 6 shown", "loot, channel · 1 mention", "planning, channel · 4 new")) stop(shown)
        assertTrue(said().none { it.startsWith("patch-notes") })
        compose.onNode(hasText("Raids · 2 of 6 shown")).performClick()
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasContentDescription("patch-notes, channel"))
    }

    /** What is not in sight is not drawn, so only the list itself can tell a reader how long it is. */
    @Test fun aHundredChannelsScrollUnderTheHeader() {
        val rows = List(100) { HomeRow.Channel(idOf("$it"), "channel $it", last = null, mark = Mark.None) }
        home(with(*rows.toTypedArray())) {
            assertTrue("${stops().size} stops", stops().size < 80)
            val list = compose.onNode(hasScrollToIndexAction())
            assertEquals(100, list.fetchSemanticsNode().asAndroidAsks(compose)?.collectionInfo?.rowCount)
            list.performScrollToNode(hasContentDescription("channel 99, channel"))
            assertEquals(99, stop("channel 99").asAndroidAsks(compose)?.collectionItemInfo?.rowIndex)
            stop("Midgard Crew. Switch server")
            for (tab in listOf("Home", "Messages", "Activity", "You")) stop(tab)
        }
    }

    /** Whoever had scrolled down would land in the middle of the next server, and not see its first channels. */
    @Test fun anotherServerBeginsAtItsTop() {
        fun rows(of: String) = HomeRows.Ready(List(60) { HomeRow.Channel(idOf("$of$it"), "$of $it", last = null, mark = Mark.None) })
        val first = main.copy(rows = rows("hall"))
        var state by mutableStateOf(first)
        show({ HomeScreen(state) { sent += it } }) {
            fun change(to: HomeState) { state = to; compose.waitForIdle() }
            compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasContentDescription("hall 50, channel"))
            change(first.copy(server = checkNotNull(first.server).copy(online = 9), rows = HomeRows.Ready(rows("hall").rows.drop(1))))
            stop("hall 50")
            // Of the same name, and without a page between them that loads.
            change(first.copy(server = checkNotNull(first.server).copy(id = idOf("another")), rows = rows("room")))
            stop("room 0")
            assertTrue("${said()}", said().none { "room 50" in it })
        }
    }

    /** The last count was true once, and nobody has counted since. */
    @Test fun aFailedListCountsNobody() {
        // Also while the line says as whom one is here.
        for (handle in listOf(null, "ada")) home(main.copy(rows = HomeRows.Failed, server = checkNotNull(main.server).copy(writesAs = handle))) {
            assertTrue("${said()}", said().none { "online" in it || "in voice" in it })
            // The dot is drawn, and nothing says it: where it would be is only the ground.
            val live = Colors.live.toArgb()
            val header = parts().first { it.speech().any { "Switch server" in it } }.boundsInRoot
            val bitmap = painted(parts().first())
            for (x in header.left.toInt() until header.right.toInt()) for (y in header.top.toInt() until header.bottom.toInt()) assertNotEquals("at $x, $y", live, bitmap.getPixel(x, y))
        }
        home(main) { assertTrue("${said()}", said().any { "online" in it }) }
    }

    /** An instance that is lost is the one that people want to remove. */
    @Test fun theHeadingOfALostInstanceCanBeHeld() {
        for (text in listOf(1f, 2f)) home(main.copy(servers = servers.copy(groups = servers.groups.map { it.copy(reachable = false, lastSeen = null) })), text) {
            val (name, says) = stops().first { stop -> stop.speech().any { Cast.midgard.host in it } } to stops().first { stop -> stop.speech().any { "Can’t be reached" in it } }
            val (top, bottom) = name.boundsInRoot.top to says.boundsInRoot.bottom
            assertTrue("${(bottom - top) / name.density} high at $text", (bottom - top) / name.density >= 48f)
            for (y in listOf(top + 2f, says.boundsInRoot.center.y, bottom - 2f)) {
                sent.clear()
                compose.onNode(isRoot()).performTouchInput { longClick(Offset(says.boundsInRoot.center.x, y)) }
                assertEquals("held at $y", listOf<HomeAction>(HomeAction.AskRemoveInstance(servers.groups.first().instance)), sent)
            }
        }
    }

    @Test fun aServerWithNobodyInVoiceDoesNotCountThem() = open("C-2.1") {
        assertTrue("${said()}", "2 online" in said())
        button("Dismiss").performClick()
        compose.onNodeWithText("You are no longer in", substring = true).assertDoesNotExist()
    }

    // The list of servers

    @Test fun oneInstanceIsNotNamed() {
        home(main.copy(servers = ServersState(servers.groups.take(1)))) {
            assertTrue("${said()}", said().none { Cast.midgard.host in it || "@ada" in it })
            stop("Vanaheim")
        }
        open("Servers") { stop("chat.midgard.example") }
    }

    @Test fun anUnreachableInstanceDoesNotGreyTheOthers() = open("C-5.1") {
        stop("Can’t be reached right now. Last connected 19:40.")
        stop("Bridge Watch · direct messages stay readable")
        stop("Midgard Crew · 4 online · 3 in voice · Open now")
        stop("Vanaheim · 2 online")
        assertEquals(1, said().count { "direct messages stay readable" in it })
    }

    /** Not a time that nobody knows, and not as if all were well. */
    @Test fun anInstanceThatNeverAnsweredIsSaidToo() = open("States-C-5:state=never") {
        assertTrue("${said()}", "Can’t be reached right now." in said())
        stop("Bridge Watch · direct messages stay readable")
    }

    /** Each instance picks its own ids, and one can pick those of another on purpose. */
    @Test fun twoInstancesMayUseTheSameId() {
        val (mine, theirs) = listOf(idOf("1"), idOf("1", Cast.Hosts.bridgeWatch))
        val twins = ServersState(servers.groups.mapIndexed { at, group -> group.copy(servers = listOf(group.servers.last().copy(id = listOf(mine, theirs)[at], mark = Mark.None, name = listOf("Mine", "Theirs")[at]))) })
        home(main.copy(servers = twins)) {
            for (name in listOf("Theirs", "Mine")) compose.onNodeWithContentDescription(name, substring = true).run { performClick(); performTouchInput { longClick() } }
            assertEquals(listOf(HomeAction.OpenServer(theirs), HomeAction.ServerActions(theirs), HomeAction.OpenServer(mine), HomeAction.ServerActions(mine)), sent)
        }
        sent.clear()
        home(main.copy(servers = twins, sheet = HomeSheet.Server(theirs, "Theirs", isUnread = true, muted = false))) {
            for (row in listOf("Mark as read", "Mute server", "Notify", "Leave Theirs")) compose.onNode(hasText(row) and hasClickAction()).performClick()
        }
        home(main.copy(servers = twins, sheet = HomeSheet.Leave(theirs, LeaveState.Asked("Theirs")))) { button("Leave").performClick() }
        assertEquals(listOf(HomeAction.MarkRead(theirs), HomeAction.Mute(theirs, true), HomeAction.AskNotify(theirs), HomeAction.AskLeave(theirs), HomeAction.Leave(theirs)), sent)
    }

    /** The place goes on over the second instance, and only what is lost is faded. */
    @Test fun theListCountsOverAllInstances() = open("C-5.1") {
        assertEquals(listOf(0, 1, 2), listOf("Midgard Crew · 4", "Vanaheim", "Bridge Watch").map { stop(it).asAndroidAsks(compose)?.collectionItemInfo?.rowIndex })
        // At the left edge of the tile, beside its letters.
        fun isFull(name: String) = stop(name).let { row -> painted(row).getPixel((row.boundsInRoot.left + (Sizes.dropdownRowPadding + Sizes.serverTile / 8).value * row.density).toInt(), row.boundsInRoot.center.y.toInt()) == Colors.hover.toArgb() }
        assertEquals(listOf(true, false), listOf("Vanaheim", "Bridge Watch").map(::isFull))
    }

    /** Without the arrow nothing shows that the name opens a list. */
    @Test fun theArrowBesideTheNameStaysAtEverySize() {
        for (text in listOf(1f, 1.5f, 2f)) home(main.copy(servers = servers), text, width = 360, height = 640) {
            val name = stop("Midgard Crew. Close the server list")
            assertTrue("$text", painted(name).has(listOf(Colors.accent.toArgb()), name.boundsInRoot))
        }
    }

    @Test fun theListOfServersHidesWhatIsUnderIt() {
        home(main.copy(servers = servers)) {
            for (under in listOf("general, channel", "Search", "Activity")) assertTrue(under, said().none { it.startsWith(under) })
            back()
            // Beside the list, low on the page.
            compose.onNode(isRoot()).performTouchInput { click(Offset(centerX, height * 0.97f)) }
            compose.onNodeWithContentDescription("Midgard Crew. Close the server list").performClick()
            assertEquals(List(3) { HomeAction.CloseServers }, sent)
        }
    }

    @Test fun aServerOpensAndItsSheetToo() = home(main.copy(servers = servers)) {
        compose.onNodeWithContentDescription("Vanaheim", substring = true).performClick()
        compose.onNodeWithContentDescription("Vanaheim", substring = true).performTouchInput { longClick() }
        assertEquals(listOf("Server actions"), stop("Vanaheim").actions())
        compose.onNodeWithText("Join a server").performClick()
        compose.onNodeWithText("Add an instance").performClick()
        assertEquals(listOf(HomeAction.OpenServer(idOf("vanaheim")), HomeAction.ServerActions(idOf("vanaheim")), HomeAction.JoinServer, HomeAction.AddInstance), sent)
    }

    @Test fun theSwitchToAnotherAccountIsSaid() = open("Servers") {
        compose.onNodeWithContentDescription("Bridge Watch", substring = true).performClick()
        stop("Bridge Watch. Switch server")
        assertTrue("${said()}", "as @ada_bw" in said())
    }

    /** Many servers and the largest text on a low phone: the last row can be reached, and pressed. */
    @Test fun aLongListOfServersScrolls() {
        val many = servers.groups.first().let { it.copy(servers = List(60) { n -> it.servers.last().copy(id = idOf("$n"), name = "Server $n") }) }
        for ((width, height) in listOf(360 to 640, 640 to 360)) home(main.copy(servers = ServersState(listOf(many) + servers.groups.drop(1))), 2f, width, height) {
            assertTrue("${stops().size} stops", stops().size < 40)
            val list = compose.onNode(hasScrollToIndexAction())
            assertEquals(61, list.fetchSemanticsNode().asAndroidAsks(compose)?.collectionInfo?.rowCount)
            list.performScrollToNode(hasText("Add an instance"))
            sent.clear()
            compose.onNodeWithText("Add an instance").performClick()
            assertEquals(listOf<HomeAction>(HomeAction.AddInstance), sent)
        }
    }

    // The sheets

    @Test fun aSheetOffersWhatFits() {
        val sheet = HomeSheet.Channel(idOf("loot"), "loot", "Midgard Crew", isUnread = false, muted = true, notify = NotifyChoice.Nothing)
        home(main.copy(sheet = sheet)) {
            assertEquals(listOf("Channel actions · 4 actions", "loot · Midgard Crew", "Unmute", "Notify · nothing", "Pinned messages", "Copy link"), said().map { it.replace(", ", " · ") })
            for (row in listOf("Unmute", "Notify", "Pinned messages", "Copy link")) compose.onNode(hasText(row) and hasClickAction()).performClick()
            assertEquals(listOf(HomeAction.Mute(idOf("loot"), false), HomeAction.AskNotify(idOf("loot")), HomeAction.OpenPins(idOf("loot")), HomeAction.CopyLink(idOf("loot"))), sent)
        }
        sent.clear()
        home(main.copy(servers = servers, sheet = HomeSheet.Server(idOf("vanaheim"), "Vanaheim", isUnread = true, muted = false))) {
            assertEquals(listOf("Server actions · 4 actions", "Vanaheim", "Mark as read", "Mute server", "Notify", "Leave Vanaheim · You can rejoin with a new invite."), said().map { it.replace(", ", " · ") })
            for (row in listOf("Mark as read", "Mute server", "Notify", "Leave Vanaheim")) compose.onNode(hasText(row) and hasClickAction()).performClick()
            assertEquals(listOf(HomeAction.MarkRead(idOf("vanaheim")), HomeAction.Mute(idOf("vanaheim"), true), HomeAction.AskNotify(idOf("vanaheim")), HomeAction.AskLeave(idOf("vanaheim"))), sent)
        }
    }

    @Test fun oneOfTheChoicesIsChosen() = open("C-3.2") {
        fun chosen() = stops().filter { it.config.getOrNull(SemanticsProperties.Selected) == true }.map { it.speech().first() }
        assertEquals(listOf("Notify: all messages"), chosen())
        compose.onNodeWithText("Midgard Crew is set to mentions only", substring = true).performClick()
        assertEquals(listOf("Notify: default"), chosen())
    }

    @Test fun nobodyLeavesTwice() {
        fun leave(state: LeaveState, test: () -> Unit) = home(main.copy(sheet = HomeSheet.Leave(idOf("vanaheim"), state)), test = test)
        leave(LeaveState.Asked("Vanaheim")) { button("Leave").performClick() }
        assertEquals(listOf<HomeAction>(HomeAction.Leave(idOf("vanaheim"))), sent)
        sent.clear()
        leave(LeaveState.Leaving("Vanaheim")) {
            assertTrue(isOff("Leaving…"))
            assertTrue(isOff("Cancel"))
            back()
            compose.onNode(isRoot()).performTouchInput { click(Offset(centerX, height * 0.2f)) }
            assertEquals("the instance has not answered", emptyList<HomeAction>(), sent)
        }
        leave(LeaveState.Failed("Vanaheim", "E_INTERNAL")) {
            stop("Could not leave (E_INTERNAL). Try again.")
            button("Leave").performClick()
            button("Cancel").performClick()
            assertEquals(listOf(HomeAction.Leave(idOf("vanaheim")), HomeAction.CloseSheet), sent)
        }
        open("C-4.2") {
            assertTrue(parts().none { part -> part.speech().any { it == "Leave" || it == "Cancel" } })
            button("OK").performClick()
            compose.onNodeWithText("You own Midgard Crew", substring = true).assertDoesNotExist()
        }
    }

    /** The instance may have let the person go. Neither a failure nor a success is said. */
    @Test fun noAnswerToLeavingIsNoNo() = home(main.copy(sheet = HomeSheet.Leave(Cast.vanaheim.at, LeaveState.NoAnswer("Vanaheim")))) {
        assertEquals(listOf("Leave Vanaheim?", "No answer yet. Dilla does not know whether you left.", "Try again", "Close"), said())
        button("Try again").performClick()
        button("Close").performClick()
        assertEquals(listOf(HomeAction.Leave(Cast.vanaheim.at), HomeAction.CloseSheet), sent)
    }

    /** The sheet stays the same one, so that whoever hears it keeps their place, and what became of the leaving is said by itself. */
    @Test fun whatBecameOfLeavingIsSaid() {
        var leaving by mutableStateOf<LeaveState>(LeaveState.Asked("Vanaheim"))
        show({ HomeScreen(main.copy(sheet = HomeSheet.Leave(Cast.vanaheim.at, leaving))) { sent += it } }) {
            fun live() = parts().filter { SemanticsProperties.LiveRegion in it.config }.flatMap { it.speech() }
            fun body(words: String) = parts().first { part -> part.speech().any { words in it } }.id
            assertEquals("a sheet that opens is read anyway", emptyList<String>(), live())
            leaving = LeaveState.Leaving("Vanaheim")
            compose.waitForIdle()
            val at = body("To come back you need an invite")
            leaving = LeaveState.NoAnswer("Vanaheim")
            compose.waitForIdle()
            assertEquals(listOf("No answer yet. Dilla does not know whether you left."), live())
            assertEquals("it is the place where the question stood", at, body("No answer yet"))
        }
    }

    @Test fun anOwnerIsNotOfferedToLeave() = open("States-C-4:state=owner") {
        assertTrue("${said()}", said().none { it.startsWith("Leave") || "rejoin" in it })
        stop("You own Midgard Crew, so you cannot leave it.")
    }

    /** It would only fail. */
    @Test fun nobodyLeavesAServerThatCannotBeReached() = home(main.copy(servers = servers, sheet = HomeSheet.Server(Cast.bridgeWatch.at, "Bridge Watch", isUnread = false, muted = false, reachable = false))) {
        assertTrue(isOff("Leave Bridge Watch"))
        stop("Leave Bridge Watch · Can’t be reached right now.")
    }

    @Test fun aChoiceThatWasNotKeptIsSaid() = home(main.copy(sheet = HomeSheet.Notify(loot.id, NotifyChoiceState.Channel("loot", "Midgard Crew", null, NotifyChoice.All), failed = "E_STORE"))) {
        stop("That did not work (E_STORE). Try again.")
    }

    // Removing an instance

    @Test fun anInstanceIsRemovedAfterAQuestion() {
        val bridge = Cast.bridgeWatch.at.instance
        home(main.copy(servers = servers)) {
            assertEquals(listOf("Remove"), stop(Cast.bridgeWatch.host).actions())
            compose.onNodeWithContentDescription(Cast.bridgeWatch.host, substring = true).performTouchInput { longClick() }
            stop(Cast.bridgeWatch.host).config[SemanticsActions.CustomActions].single().action()
            assertEquals(List(2) { HomeAction.AskRemoveInstance(bridge) }, sent)
        }
        sent.clear()
        fun remove(state: RemoveState, test: () -> Unit) = home(main.copy(sheet = HomeSheet.RemoveInstance(bridge, state)), test = test)
        remove(RemoveState.Asked) {
            assertTrue("it does not sign out", said().none { "sign" in it })
            button("Remove").performClick()
            assertEquals(listOf<HomeAction>(HomeAction.RemoveInstance(bridge)), sent)
        }
        sent.clear()
        remove(RemoveState.Removing) {
            assertTrue(isOff("Removing…") && isOff("Cancel"))
            back()
            compose.onNode(isRoot()).performTouchInput { click(Offset(centerX, height * 0.1f)) }
            assertEquals(emptyList<HomeAction>(), sent)
        }
        for ((state, says) in listOf(RemoveState.KeyKept to "This phone could not delete the key of ${Cast.bridgeWatch.host}, so nothing was removed. Try again.", RemoveState.Unfinished to "The removal is not finished. Remove it again in a moment.")) {
            sent.clear()
            remove(state) {
                assertTrue("${said()}", said().any { plain(it) == says })
                button("Remove").performClick()
                button("Cancel").performClick()
                assertEquals(listOf(HomeAction.RemoveInstance(bridge), HomeAction.CloseSheet), sent)
            }
        }
    }

    /** A list that did not come is the graver of the two, and the other is not forgotten. */
    @Test fun aRemovalWaitsBehindAFailedList() {
        var state by mutableStateOf(main.copy(rows = HomeRows.Failed, removedFrom = "Midgard Crew"))
        show({ HomeScreen(state) { sent += it } }) {
            stop("Couldn’t reach the server. Try again.")
            assertTrue(said().none { "no longer in" in it })
            state = state.copy(rows = main.rows)
            compose.waitForIdle()
            assertTrue("${said()}", said().any { "no longer in" in it })
        }
    }

    @Test fun theButtonsOfEachQuestionAreReachable() {
        assertReachable("States-C-5:state=failed", "Cancel")
        assertReachable("States-C-4:state=noanswer", "Close")
        assertReachable("C-4.1", "Cancel")
        assertReachable("C-4.2", "OK")
        assertReachable("C-5.2", "Cancel")
        assertReachable("C-3.1", "Copy link")
    }

    @Test fun everyControlDoesSomething() = pressEveryControl()
    @Test fun nothingIsReadTwice() = assertNothingIsReadTwice()

    /** The tabs, the server switch, search and whom to write to lead to each other, and back. */
    @Test fun theFourTabsAreConnected() = Models().let { models -> show({ CompositionLocalProvider(LocalModels provides models) { ConnectedHome() } }) {
        fun back() { compose.runOnUiThread { (content.context as ComponentActivity).onBackPressedDispatcher.onBackPressed() }; compose.waitForIdle() }
        fun tab(name: String) = compose.onNode(hasContentDescription(name, substring = true) and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab)).performClick()
        fun assertTitle(text: String) = assertTrue("$text: ${said()}", said().any { text in it })
        tab("Messages")
        assertTitle("Direct messages")
        compose.onNodeWithContentDescription("Message someone").performClick()
        assertTitle("Pick a member of this server.")
        back()
        compose.onNodeWithContentDescription("Search").performClick()
        compose.onNode(hasSetTextAction()).performTextInput("map")
        assertTitle("People")
        compose.onNodeWithText("Cancel").performClick()
        assertTitle("Direct messages")
        tab("Activity")
        assertTitle("Mentions, unread direct messages and missed calls.")
        back()
        assertTrue("${said()}", said().any { "Midgard Crew" in it })
        tab("Activity")
        tab("Home")
        assertTrue("${said()}", said().any { "Midgard Crew" in it })
    } }

    /** Another tab, the search and whom to write to lie over a page: it is where it was when they are gone. */
    @Test fun aTabStaysWhereItWasLeft() = Models().let { models -> show({ CompositionLocalProvider(LocalModels provides models) { ConnectedHome() } }, width = 360, height = 480) {
        fun tab(name: String) { compose.onNode(hasContentDescription(name, substring = true) and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab)).performClick(); compose.waitForIdle() }
        fun place(): Float { compose.waitForIdle(); return compose.onNode(hasScrollToIndexAction()).fetchSemanticsNode().config[SemanticsProperties.VerticalScrollAxisRange].value() }
        val left = listOf("Home", "Messages", "Activity").associateWith { name ->
            tab(name)
            compose.onNode(hasScrollToIndexAction()).performTouchInput { swipeUp() }
            place().also { assertTrue("$name does not scroll", it > 0) }
        }
        for ((name, at) in left) { tab(name); assertEquals(name, at, place()) }
        for (name in listOf("Home", "Messages")) {
            tab(name)
            compose.onNodeWithContentDescription("Search").performClick()
            compose.onNode(hasSetTextAction()).performTextInput("map")
            compose.onNodeWithText("Cancel").performClick()
            assertEquals("$name after a search", left[name], place())
        }
        compose.onNodeWithContentDescription("Message someone").performClick()
        back()
        assertEquals(left["Messages"], place())
    } }

    @Test fun aSearchThatWasLeftBeginsAnew() = Models().let { models -> show({ CompositionLocalProvider(LocalModels provides models) { ConnectedHome() } }) {
        for (leave in listOf({ compose.onNodeWithText("Cancel").performClick(); Unit }, ::back)) {
            compose.onNodeWithContentDescription("Search").performClick()
            compose.onNode(hasSetTextAction()).run { performTextInput("map"); assertTextContains("map") }
            leave()
            compose.onNodeWithContentDescription("Search").performClick()
            assertTyped("the search", "", androidx.compose.ui.text.TextRange.Zero)
            compose.onNodeWithText("Cancel").performClick()
        }
    } }
}
