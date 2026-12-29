package chat.dilla.gallery

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTouchInput
import chat.dilla.home.HomeAction
import chat.dilla.home.HomeRow
import chat.dilla.home.HomeRows
import chat.dilla.home.HomeScreen
import chat.dilla.home.HomeSheet
import chat.dilla.home.HomeState
import chat.dilla.home.HomeTab
import chat.dilla.home.LeaveState
import chat.dilla.home.ServersState
import chat.dilla.model.Mark
import chat.dilla.model.NotifyChoice
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HomeTest : OnPhone(home) {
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
        val rows = List(100) { HomeRow.Channel("$it", "channel $it", last = null, mark = Mark.None) }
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
        assertEquals(listOf(HomeAction.OpenServer("vanaheim"), HomeAction.ServerActions("vanaheim"), HomeAction.JoinServer, HomeAction.AddInstance), sent)
    }

    @Test fun theSwitchToAnotherAccountIsSaid() = open("Servers") {
        compose.onNodeWithContentDescription("Bridge Watch", substring = true).performClick()
        stop("Bridge Watch. Switch server")
        assertTrue("${said()}", "as @ada_bw" in said())
    }

    /** Many servers and the largest text on a low phone: the last row can be reached, and pressed. */
    @Test fun aLongListOfServersScrolls() {
        val many = servers.groups.first().let { it.copy(servers = List(60) { n -> it.servers.last().copy(id = "$n", name = "Server $n") }) }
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
        val sheet = HomeSheet.Channel("loot", "loot", "Midgard Crew", isUnread = false, muted = true, notify = NotifyChoice.Nothing)
        home(main.copy(sheet = sheet)) {
            assertEquals(listOf("Channel actions", "loot · Midgard Crew", "Unmute", "Notify · nothing", "Pinned messages", "Copy link"), said().map { it.replace(", ", " · ") })
            for (row in listOf("Unmute", "Notify", "Pinned messages", "Copy link")) compose.onNode(hasText(row) and hasClickAction()).performClick()
            assertEquals(listOf(HomeAction.Mute("loot", false), HomeAction.AskNotify("loot"), HomeAction.OpenPins("loot"), HomeAction.CopyLink("loot")), sent)
        }
        sent.clear()
        home(main.copy(servers = servers, sheet = HomeSheet.Server("vanaheim", "Vanaheim", isUnread = true, muted = false))) {
            assertEquals(listOf("Server actions", "Vanaheim", "Mark as read", "Mute server", "Notify", "Leave Vanaheim · You can rejoin with a new invite."), said().map { it.replace(", ", " · ") })
            for (row in listOf("Mark as read", "Mute server", "Notify", "Leave Vanaheim")) compose.onNode(hasText(row) and hasClickAction()).performClick()
            assertEquals(listOf(HomeAction.MarkRead("vanaheim"), HomeAction.Mute("vanaheim", true), HomeAction.AskNotify("vanaheim"), HomeAction.AskLeave("vanaheim")), sent)
        }
    }

    @Test fun oneOfTheChoicesIsChosen() = open("C-3.2") {
        fun chosen() = stops().filter { it.config.getOrNull(SemanticsProperties.Selected) == true }.map { it.speech().first() }
        assertEquals(listOf("Notify: all messages"), chosen())
        compose.onNodeWithText("Midgard Crew is set to mentions only", substring = true).performClick()
        assertEquals(listOf("Notify: default"), chosen())
    }

    @Test fun nobodyLeavesTwice() {
        fun leave(state: LeaveState, test: () -> Unit) = home(main.copy(sheet = HomeSheet.Leave("vanaheim", state)), test = test)
        leave(LeaveState.Asked("Vanaheim")) { button("Leave").performClick() }
        assertEquals(listOf<HomeAction>(HomeAction.Leave("vanaheim")), sent)
        sent.clear()
        leave(LeaveState.Leaving("Vanaheim")) {
            assertTrue(isOff("Leaving…"))
            assertTrue(isOff("Cancel"))
            back()
            compose.onNode(isRoot()).performTouchInput { click(Offset(centerX, height * 0.2f)) }
            assertEquals("the instance has not answered", emptyList<HomeAction>(), sent)
        }
        leave(LeaveState.Failed("Vanaheim", "E-500")) {
            stop("Could not leave (E-500). Try again.")
            button("Leave").performClick()
            button("Cancel").performClick()
            assertEquals(listOf(HomeAction.Leave("vanaheim"), HomeAction.CloseSheet), sent)
        }
        open("C-4.2") {
            assertTrue(parts().none { part -> part.speech().any { it == "Leave" || it == "Cancel" } })
            button("OK").performClick()
            compose.onNodeWithText("You own Midgard Crew", substring = true).assertDoesNotExist()
        }
    }

    @Test fun theButtonsOfEachQuestionAreReachable() {
        assertReachable("C-4.1", "Cancel")
        assertReachable("C-4.2", "OK")
        assertReachable("C-5.2", "Cancel")
        assertReachable("C-3.1", "Copy link")
    }

    @Test fun everyControlDoesSomething() = pressEveryControl()
    @Test fun nothingIsReadTwice() = assertNothingIsReadTwice()
}
