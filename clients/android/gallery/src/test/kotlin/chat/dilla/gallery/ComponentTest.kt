package chat.dilla.gallery

import android.content.Context
import android.graphics.drawable.AdaptiveIconDrawable
import android.view.inputmethod.InputMethodManager
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import chat.dilla.components.BottomSheet
import chat.dilla.components.ButtonKind
import chat.dilla.components.CallBarView
import chat.dilla.components.ChannelRow
import chat.dilla.components.DillaButton
import chat.dilla.components.DmRowView
import chat.dilla.components.Dock
import chat.dilla.components.EmojiPicker
import chat.dilla.components.FloatingPicture
import chat.dilla.components.MemberRow
import chat.dilla.components.MessageField
import chat.dilla.components.MessageSheet
import chat.dilla.components.MessageView
import chat.dilla.components.PhoneHeader
import chat.dilla.components.Question
import chat.dilla.components.RoomPerson
import chat.dilla.components.ServerList
import chat.dilla.components.SheetAction
import chat.dilla.components.SheetOver
import chat.dilla.components.SheetSize
import chat.dilla.components.SwitchRow
import chat.dilla.components.Toast
import chat.dilla.components.ToastHost
import chat.dilla.design.Colors
import chat.dilla.design.DillaText
import chat.dilla.design.LookSettings
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.home.DmPreview
import chat.dilla.home.DmRow
import chat.dilla.home.HomeRow
import chat.dilla.home.HomeRows
import chat.dilla.home.HomeScreen
import chat.dilla.home.HomeState
import chat.dilla.home.ServerHead
import chat.dilla.home.ServerRow
import chat.dilla.home.TabMarks
import chat.dilla.home.VoicePerson
import chat.dilla.model.CallBar
import chat.dilla.model.CallBarState
import chat.dilla.model.CallPlace
import chat.dilla.model.DockState
import chat.dilla.model.Emoji
import chat.dilla.model.EmojiGroup
import chat.dilla.model.EmojiPickerState
import chat.dilla.model.EmojiTab
import chat.dilla.model.FieldAction
import chat.dilla.model.FieldPlace
import chat.dilla.model.FieldState
import chat.dilla.model.Mark
import chat.dilla.model.MessageAction
import chat.dilla.model.MessageActionKind
import chat.dilla.model.Mic
import chat.dilla.model.OutputKind
import chat.dilla.model.PictureRef
import chat.dilla.model.Presence
import chat.dilla.model.Reaction
import chat.dilla.model.ReplyLine
import chat.dilla.model.StageTileState
import chat.dilla.model.ThreadChip
import chat.dilla.model.TilePhase
import java.io.File
import kotlin.math.roundToInt
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** What the components do, beyond what the sweep sees of each page. */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w412dp-h915dp-xhdpi")
class ComponentTest : OnStage() {
    /** A reader stands on the button that was pressed, and stays there while it is on its way and after. */
    @Test fun aButtonThatTurnsBusyStaysTheSame() {
        var busy by mutableStateOf(false)
        var other by mutableStateOf(false)
        show {
            SheetOver({ Question("Forget it?", "It is gone then.", SheetAction("Keep", enabled = !other) {}, SheetAction("Forget", danger = true) {}, {}, busy = busy, otherIsBusy = other) }) {}
        }
        fun at(text: String) = compose.onNodeWithText(text).fetchSemanticsNode().id
        val (main, second) = at("Keep") to at("Forget")
        busy = true; compose.waitForIdle()
        assertEquals("the main one, busy", main to second, at("Keep") to at("Forget"))
        busy = false; other = true; compose.waitForIdle()
        assertEquals("the other one, busy", main to second, at("Keep") to at("Forget"))
        other = false; compose.waitForIdle()
        assertEquals("both, after it", main to second, at("Keep") to at("Forget"))
    }

    /** The wide button of a form, also with its arrow. */
    @Test fun aFormsButtonThatTurnsBusyStaysTheSame() {
        var busy by mutableStateOf(false)
        show { Column { for (kind in ButtonKind.entries) DillaButton(kind.name, {}, kind = kind, busy = busy, arrow = !busy) } }
        fun all() = ButtonKind.entries.map { compose.onNodeWithText(it.name).fetchSemanticsNode().id }
        val before = all()
        busy = true; compose.waitForIdle()
        assertEquals(before, all())
    }

    /** A name under a title may end in "…", after two lines. A sentence there never does. */
    @Test fun aLongNameUnderATitleTakesTwoLinesAtMost() {
        val long = "The very long name of a server whose people like long names ".repeat(3).trim()
        show(LookSettings(1f, contrast = false, reducedMotion = false)) { Column { PhoneHeader("general", {}, about = long); PhoneHeader("general", {}, sub = "$long.") } }
        fun lines(text: String) = mutableListOf<TextLayoutResult>().also { compose.onNodeWithText(text, useUnmergedTree = true).fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action?.invoke(it) }.single()
        lines(long).let { assertEquals("a name", 2 to true, it.lineCount to it.isLineEllipsized(1)) }
        lines("$long.").let { assertTrue("a sentence", it.lineCount > 2 && !it.hasVisualOverflow) }
    }

    private fun back() {
        activity.onActivity { it.onBackPressedDispatcher.onBackPressed() }
        compose.waitForIdle()
    }

    private fun topOf(tag: String): Int = with(compose.onNodeWithTag(tag, useUnmergedTree = true).fetchSemanticsNode()) { (positionInRoot.y / inDp).roundToInt() }

    @Test fun behindASheetNothingIsReachable() {
        // With a keyboard: under a finger Android gives the focus to nothing but fields.
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        var isOpen by mutableStateOf(false)
        show {
            SheetOver(if (isOpen) ({ BottomSheet(SheetSize.Small, "Sheet", { isOpen = false }) { DillaButton("Inside", {}) } }) else null) {
                Column {
                    DillaButton("Before", {})
                    DillaButton("Opens it", { isOpen = true })
                }
            }
        }
        fun press(key: Key) { compose.onAllNodes(isRoot())[0].performKeyInput { pressKey(key) }; compose.waitForIdle() }
        fun openIt() {
            compose.onNodeWithText("Opens it").requestFocus()
            compose.onNodeWithText("Opens it").assertIsFocused()
            press(Key.Enter)
            assertEquals(true, isOpen)
        }
        openIt()
        assertEquals("its title first, and nothing of the page", listOf("Sheet", "Inside"), said())
        // A keyboard goes round in the sheet: whatever it goes to is no part of the page.
        repeat(3) {
            press(Key.Tab)
            val focused = compose.onAllNodes(SemanticsMatcher.expectValue(SemanticsProperties.Focused, true)).fetchSemanticsNodes().map { node -> node.speech().joinToString() }
            assertEquals("after ${it + 1} tabs", listOf("Inside"), focused)
        }
        back()
        assertEquals(listOf("Before", "Opens it"), said())
        compose.onNodeWithText("Opens it").assertIsFocused()
        openIt()
        compose.onAllNodes(isRoot())[0].performTouchInput { click(Offset(centerX, 30.dp.toPx())) }
        compose.waitForIdle()
        assertEquals("a tap beside it closes it, and does nothing to the page", false, isOpen)
        assertEquals(listOf("Before", "Opens it"), said())
    }

    /** Opened again before it was gone, it hears again. What a finger began on the leaving sheet comes to nothing. */
    @Test fun aSheetOpenedAgainWhileItLeavesHears() {
        var size by mutableStateOf(SheetSize.Small)
        var isOpen by mutableStateOf(false)
        val done = mutableListOf<String>()
        show { SheetOver(if (isOpen) ({ BottomSheet(size, "Sheet", { done += "closed" }) { DillaButton("Inside", { done += "inside" }) } }) else null) { Box(Modifier.fillMaxSize().clickable { done += "page" }) } }
        for (each in SheetSize.entries) for (held in listOf(false, true)) {
            size = each
            isOpen = true
            done.clear()
            compose.waitForIdle()
            val root = compose.onAllNodes(isRoot())[0]
            val at = compose.onNodeWithText("Inside").fetchSemanticsNode().boundsInRoot.center
            fun turn(open: Boolean, frames: Int) { compose.runOnUiThread { isOpen = open }; repeat(frames) { compose.waitForIdle(); compose.mainClock.advanceTimeByFrame() } }
            compose.mainClock.autoAdvance = false
            // Two frames: the button has moved, and is still under the finger.
            turn(open = false, frames = 2)
            if (held) root.performTouchInput { down(at) }
            turn(open = true, frames = 2)
            if (held) root.performTouchInput { up() }
            compose.mainClock.autoAdvance = true
            compose.waitForIdle()
            assertEquals("$size, held $held: from before", emptyList<String>(), done)
            root.performTouchInput { click(at) }
            compose.waitForIdle()
            assertEquals("$size, held $held: a new tap", listOf("inside"), done)
            isOpen = false
            compose.waitForIdle()
        }
    }

    /** What it asked was answered, or is no question any more. Neither a new tap nor a finger that lay on a button when it began to leave does anything. */
    @Test fun aSheetThatLeavesTakesNoTap() {
        var size by mutableStateOf(SheetSize.Small)
        var isOpen by mutableStateOf(false)
        val done = mutableListOf<String>()
        show {
            SheetOver(if (isOpen) ({ BottomSheet(size, "Sheet", { done += "closed" }) { DillaButton("Inside", { done += "inside" }) } }) else null) {
                Box(Modifier.fillMaxSize().clickable { done += "page" })
            }
        }
        for (each in SheetSize.entries) for (held in listOf(false, true)) for (beside in listOf(false, true)) {
            size = each
            isOpen = true
            done.clear()
            compose.waitForIdle()
            val root = compose.onAllNodes(isRoot())[0]
            val at = if (beside) Offset(40f, 40f) else compose.onNodeWithText("Inside").fetchSemanticsNode().boundsInRoot.center
            fun frames() = repeat(3) { compose.waitForIdle(); compose.mainClock.advanceTimeByFrame() }
            compose.mainClock.autoAdvance = false
            if (held) root.performTouchInput { down(at) }
            compose.runOnUiThread { isOpen = false }
            frames()
            if (held) root.performTouchInput { up() } else root.performTouchInput { click(at) }
            frames()
            compose.mainClock.autoAdvance = true
            compose.waitForIdle()
            assertEquals("$size, held $held, beside $beside", emptyList<String>(), done)
            // The page is there again.
            root.performTouchInput { click(at) }
            compose.waitForIdle()
            assertEquals("$size, held $held, beside $beside", listOf("page"), done)
        }
    }

    @Test fun aToastIsSpokenOnce() {
        var toast by mutableStateOf<Toast?>(null)
        var gone = 0
        show { ToastHost(toast, { gone++; toast = null }) }
        val spoken = mutableListOf<Int>()
        fun listen() = compose.onAllNodes(SemanticsMatcher.expectValue(SemanticsProperties.LiveRegion, LiveRegionMode.Polite), useUnmergedTree = true).fetchSemanticsNodes().forEach { spoken += it.id }
        compose.mainClock.autoAdvance = false
        fun give(next: Toast) { compose.runOnUiThread { toast = next }; compose.waitForIdle() }
        give(Toast("saved", "Saved"))
        compose.mainClock.advanceTimeBy(500)
        listen()
        // The state comes again, as it does with everything else that changes.
        repeat(3) {
            give(Toast("saved", "Saved"))
            compose.mainClock.advanceTimeBy(1_000)
            listen()
        }
        assertEquals("one node says it, and it is not made again", 1, spoken.distinct().size)
        compose.mainClock.advanceTimeBy(2_000)
        assertEquals("not before its six seconds", 0, gone)
        compose.mainClock.advanceTimeBy(1_000)
        assertEquals(1, gone)
        compose.mainClock.advanceTimeBy(2_000)
        assertEquals("told once", 1, gone)
        assertEquals("and it is off the page", emptyList<String>(), said())
        // Another one is spoken anew.
        spoken.clear()
        give(Toast("sent", "Sent"))
        compose.mainClock.advanceTimeBy(500)
        listen()
        assertEquals(listOf("Sent"), said())
        assertEquals(1, spoken.size)
        compose.onNodeWithText("Sent").performTouchInput { down(center); moveBy(Offset(300.dp.toPx(), 0f)); up() }
        compose.mainClock.advanceTimeBy(1_000)
        assertEquals("a swipe takes it away", 2, gone)
        compose.mainClock.autoAdvance = true
    }

    @Test fun aToastThatComesAgainWhileItLeavesGoesAgain() {
        var toast by mutableStateOf<Toast?>(null)
        var gone = 0
        show { ToastHost(toast, { gone++; toast = null }) }
        compose.mainClock.autoAdvance = false
        fun give() { compose.runOnUiThread { toast = Toast("saved", "Saved") }; compose.waitForIdle() }
        give()
        while (gone == 0) compose.mainClock.advanceTimeByFrame()
        // On its way out, and not yet away.
        repeat(3) { compose.mainClock.advanceTimeByFrame() }
        assertEquals(listOf("Saved"), said())
        give()
        compose.mainClock.advanceTimeBy(5_000)
        assertEquals("it has its whole time again", listOf("Saved") to 1, said() to gone)
        compose.mainClock.advanceTimeBy(2_000)
        assertEquals("and then it goes", emptyList<String>() to 2, said() to gone)
        give()
        compose.mainClock.advanceTimeBy(6_000 - 20)
        while (gone == 2) compose.mainClock.advanceTimeByFrame()
        give()
        compose.mainClock.advanceTimeBy(500)
        compose.onNodeWithText("Saved").performTouchInput { down(center); moveBy(Offset(300.dp.toPx(), 0f)); up() }
        compose.mainClock.advanceTimeBy(1_000)
        assertEquals("a swipe takes it as well", emptyList<String>() to 4, said() to gone)
        compose.mainClock.autoAdvance = true
    }

    @Test fun aSwipeFromTheEdgeNeverReplies() {
        val sent = mutableListOf<MessageAction>()
        show { MessageView(packing, { sent += it }, Modifier.testTag("message")) }
        fun left() = compose.onNodeWithText(Cast.Messages.shortList, useUnmergedTree = true).fetchSemanticsNode().positionInRoot.x
        val place = left()
        fun swipe(from: Float, by: Float) {
            sent.clear()
            compose.onNodeWithTag("message").performTouchInput {
                down(Offset(from.dp.toPx(), height / 2f))
                repeat(12) { moveBy(Offset((by / 12).dp.toPx(), 0f)) }
                up()
            }
            compose.waitForIdle()
        }
        val reply = listOf<MessageAction>(MessageAction.Do(MessageActionKind.Reply))
        for (from in listOf(0f, 12f, 23f, 412f - 23f)) {
            swipe(from, 200f)
            assertEquals("from $from", emptyList<MessageAction>(), sent)
        }
        swipe(24f, 200f)
        assertEquals("from 24", reply, sent)
        swipe(200f, 200f)
        assertEquals("from the middle", reply, sent)
        swipe(200f, 60f)
        assertEquals("not far enough", emptyList<MessageAction>(), sent)
        swipe(300f, -200f)
        assertEquals("to the left", emptyList<MessageAction>(), sent)
        assertEquals("it snapped back", place, left())
    }

    @Test fun everySwipeAndLongPressHasASpokenTwin() {
        val sent = mutableListOf<MessageAction>()
        var isOpen by mutableStateOf(false)
        val message = packing.copy(actions = MessageActionKind.entries)
        show { SheetOver(if (isOpen) ({ MessageSheet(message, recent, {}, {}) }) else null) { MessageView(message, { sent += it }, Modifier.testTag("message")) } }
        val twins = actionsOf(hasText("Mira, 20:11"))
        for (twin in compose.onNode(hasText("Mira, 20:11")).fetchSemanticsNode().config[SemanticsActions.CustomActions]) compose.runOnUiThread { twin.action() }
        assertEquals("each does what the sheet does", listOf(MessageAction.OpenActions) + MessageActionKind.entries.map { MessageAction.Do(it) }, sent)
        sent.clear()
        compose.onNodeWithTag("message").performTouchInput { longClick(center) }
        assertEquals("a long press opens the sheet", listOf<MessageAction>(MessageAction.OpenActions), sent)
        isOpen = true
        compose.waitForIdle()
        // The row of emoji is the sheet's way to react.
        val inTheSheet = said().filterNot { it.startsWith("React with") || it == "More emoji" }
        assertEquals("the sheet's list, in its order", inTheSheet.map { it.removeSuffix(" · 12 actions") }, twins.filterNot { it == "React" })

        val asked = mutableListOf<String>()
        val dm = DmRow(idOf("mira"), listOf(Cast.mira.person()), "Mira", DmPreview.NoMessages, "", Mark.New(2), muted = false, callTime = null)
        show {
            Column {
                ChannelRow(HomeRow.Channel(idOf("general"), "general", null, Mark.New(3)), {}, { asked += "channel" }, { asked += "read channel" })
                DmRowView(dm, {}, { asked += "dm" }, { asked += "read dm" })
                MemberRow(Cast.sam.person(), {}, { asked += "person" })
                ServerList(listOf(ServerRow(idOf("crew"), "Midgard Crew", "MC", null, Mark.None, isOpen = false)), {}, { asked += "server ${it.id}" })
            }
        }
        for (row in listOf("general, channel", "Mira · 2 new")) {
            val node = compose.onNode(hasContentDescription(row, substring = true))
            node.performTouchInput { longClick() }
            node.performTouchInput { down(center); moveBy(Offset(-width * 0.45f, 0f)); up() }
            compose.waitForIdle()
            node.fetchSemanticsNode().config[SemanticsActions.CustomActions].forEach { compose.runOnUiThread { it.action() } }
        }
        assertEquals(listOf("channel", "read channel", "channel", "read channel", "dm", "read dm", "dm", "read dm"), asked)
        asked.clear()
        for (row in listOf("Sam · online", "Midgard Crew")) {
            val node = compose.onNode(hasContentDescription(row, substring = true))
            node.performTouchInput { longClick() }
            node.fetchSemanticsNode().does().single().press()
            assertEquals("the press is called what the action is", actionsOf(node.fetchSemanticsNode()), listOf(node.fetchSemanticsNode().config[SemanticsActions.OnLongClick].label))
        }
        assertEquals(listOf("person", "person", "server crew", "server crew"), asked)
    }

    /** A message is one stop: what can be tapped in it is named among its actions, after the sheet and what is in that. */
    @Test fun whatCanBePressedInAMessageIsNamedAtItsStop() {
        val page = components.fixtures.first { it.id == "K-3-messages" }
        show { CompositionLocalProvider(LocalModels provides remember { Models().of(page.id) }) { page.screen() } }
        val theirs = listOf("Message actions", "React", "Reply", "Reply in thread", "Copy text", "Mark unread", "Report this message")
        val yours = listOf("Message actions", "React", "Reply", "Reply in thread", "Copy text", "Mark unread", "Edit", "Delete")
        val unsent = listOf("Message actions", "Copy text", "Retry", "Discard")
        fun of(name: String, vararg parts: String) = theirs + "Block $name" + parts
        val reactions = arrayOf("Thumbs up, 3 reactions, including yours", "Party, 1 reaction", "2 replies · last 20:14")
        val wanted = listOf(
            "Björn, 19:52 · raid tonight at 20:00?" to of("Björn"), "Björn, 19:52 · last time the troll took everything" to of("Björn"),
            "Björn, 19:52 · raid tonight at 20:00? last time the bridge troll took everything we had · ${reactions.joinToString(" · ")}" to of("Björn", reactions[0], reactions[1], "More emoji", "Who reacted", reactions[2]),
            "Björn, 19:53 · hello??" to of("Björn"), "Mira, 19:53 · @Ada the map from saturday is in #loot · pinned" to of("Mira", "#loot"), "Ada, 19:54 · you · in. I bring the good shields · edited" to yours,
            "Sam, 19:58 · then thursday it is · reply to Mira: thursday works" to of("Sam", "Go to the original message"), "Rota Bot, bot, 20:00 · rota for the week is up · the original message was deleted" to of("Rota Bot"),
            "Lin, 20:02 · Hidden text. Tap to show loot gg" to of("Lin", "Hidden text. Tap to show"), "Kari, Mon 18:02 · found it, sending the map in a minute · Shared by Mira" to of("Kari"),
            "Ada, 20:14 · you · agreed · sending…" to unsent, "Ada, 20:15 · you · see you at the bridge · Waiting to send · no connection" to unsent, "Ada, 20:16 · you · and bring the rope · not sent" to unsent,
            "message deleted" to emptyList(), "This message could not be read on this device." to emptyList(),             "vex_44, 20:20 · Blocked message · selling raid carries and gold, cheap. message me, or see carry-shop.example" to of("vex_44"),
        )
        fun messages() = compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsActions.CustomActions), useUnmergedTree = true).fetchSemanticsNodes().filterNot { it.isHidden }
        assertEquals(wanted.joinToString("\n"), messages().joinToString("\n") { node -> "${node.speech().joinToString(" · ") to actionsOf(node)}" })
        compose.runOnUiThread { messages()[8].config[SemanticsActions.CustomActions].last().action() }
        compose.waitForIdle()
        assertEquals("what was hidden is shown", of("Lin"), actionsOf(messages()[8]))
        assertTrue(messages()[8].speech().joinToString(), Cast.Messages.bossDrops in messages()[8].speech().joinToString())

        val sent = mutableListOf<MessageAction>()
        val whole = packing.copy(actions = listOf(MessageActionKind.React), reactions = listOf(Reaction(recent.first(), 1, yours = false)), thread = ThreadChip(2, "20:14"), replyTo = ReplyLine.To("Sam", excerptOf("agreed")))
        show { MessageView(whole, { sent += it }, Modifier.testTag("whole")) }
        val parts = listOf("Go to the original message", "Thumbs up, 1 reaction", "More emoji", "Who reacted", "2 replies · last 20:14")
        val actions = compose.onNode(hasText("Mira, 20:11", substring = true)).fetchSemanticsNode().config[SemanticsActions.CustomActions].drop(2)
        assertEquals(parts, actions.map { it.label })
        for (action in actions) compose.runOnUiThread { action.action() }
        val drawn = listOf(MessageAction.OpenOriginal, MessageAction.React(recent.first()), MessageAction.MoreEmoji, MessageAction.WhoReacted(null), MessageAction.OpenThread)
        assertEquals(drawn, sent)
        sent.clear()
        for (name in parts - "Who reacted") compose.onNode(hasContentDescription(name) and hasAnyAncestor(hasTestTag("whole")), useUnmergedTree = true).performTouchInput { click() }
        assertEquals("and a finger does the same", drawn - MessageAction.WhoReacted(null), sent)
    }

    @Test fun backClosesOneThingAtATime() {
        var sheet by mutableStateOf(true)
        var viewer by mutableStateOf(true)
        var screen by mutableStateOf(true)
        fun open() = listOf("sheet" to sheet, "viewer" to viewer, "screen" to screen).filter { it.second }.map { it.first }
        show {
            BackHandler(screen) { screen = false }
            BackHandler(viewer) { viewer = false }
            SheetOver(if (sheet) ({ BottomSheet(SheetSize.Full, "Sheet", { sheet = false }) { MessageField(FieldState.Open("", FieldPlace.Thread), {}) } }) else null) { DillaText("Page", Type.body) }
        }
        compose.onNode(hasSetTextAction()).requestFocus()
        compose.waitForIdle()
        // The keyboard takes the first one before the app hears of it: that is the phone's own doing, and so it is here.
        val keyboard = RuntimeEnvironment.getApplication().getSystemService(InputMethodManager::class.java)
        fun phoneGoesBack() = if (shadowOf(keyboard).isSoftInputVisible) activity.onActivity { keyboard.hideSoftInputFromWindow(it.window.decorView.windowToken, 0) } else back()
        assertTrue("the field has brought up the keyboard", shadowOf(keyboard).isSoftInputVisible)
        phoneGoesBack()
        assertEquals(false to listOf("sheet", "viewer", "screen"), shadowOf(keyboard).isSoftInputVisible to open())
        phoneGoesBack()
        assertEquals(listOf("viewer", "screen"), open())
        phoneGoesBack()
        assertEquals(listOf("screen"), open())
        phoneGoesBack()
        assertEquals(emptyList<String>(), open())
    }

    /** The time in the call bar and the wait of slow mode change every second. */
    @Test fun whatTicksDrawsNoRowAgain() {
        class Asked<T>(private val all: List<T>) : List<T> by all {
            var times = 0
            override fun iterator(): Iterator<T> = all.iterator().also { times++ }
        }
        val people = Asked(listOf(VoicePerson(Cast.mira.person())))
        val room = HomeRow.Voice(idOf("lounge"), "Lounge", people)
        var home by mutableStateOf(HomeState(ServerHead(Cast.midgard.at, "Midgard Crew", 4, 1, 0), null, HomeRows.Ready(listOf(room)), CallBar(CallPlace.Dm(idOf(Cast.mira.id), "Mira"), "02:14", CallBarState.Connected), TabMarks(Mark.None, Mark.None), null))
        val actions = Asked(listOf(MessageActionKind.CopyText))
        var field by mutableStateOf(FieldState.Open("", FieldPlace.Thread).copy(slowFor = "0:42"))
        val message = packing.copy(actions = actions)
        show {
            Column {
                Box(Modifier.height(500.dp)) { HomeScreen(home) {} }
                MessageView(message, {})
                MessageField(field, {})
            }
        }
        val before = people.times to actions.times
        assertTrue("$before", before.first > 0 && before.second > 0)
        for (second in 15..18) {
            home = home.copy(callBar = home.callBar?.copy(time = "02:$second"))
            field = field.copy(slowFor = "0:${50 - second}")
            compose.waitForIdle()
        }
        assertTrue("the time is drawn", nodes().any { "02:18" in it.speech().joinToString() || it.config.getOrNull(SemanticsProperties.Text).orEmpty().any { text -> "02:18" in text.text } })
        assertEquals("and no row again", before, people.times to actions.times)
        home = home.copy(rows = HomeRows.Ready(listOf(room.copy(name = "Harbour"))))
        compose.waitForIdle()
        assertTrue("one that changes is", people.times > before.first)
    }

    @Test fun somebodyInACallIsSaidWithAllThatLasts() {
        val sam = Cast.sam.person()
        val cases = listOf(
            VoicePerson(sam, microphoneOff = true, live = true) to "Sam, muted · sharing a screen", VoicePerson(sam, soundOff = true, microphoneOff = true, live = true) to "Sam, deafened · sharing a screen",
            VoicePerson(sam, isYou = true, live = true) to "Sam, you · sharing a screen", VoicePerson(sam, speaking = true, live = true) to "Sam, sharing a screen", VoicePerson(sam, speaking = true) to "Sam, speaking",
            VoicePerson(sam, microphoneOff = true, mutedByModerator = true) to "Sam, muted by a moderator",
        )
        show { Column { for ((person) in cases) RoomPerson(person, 48.dp, {}) } }
        assertEquals(cases.map { it.second }, said())
    }

    @Test fun aCameraIsNoScreenAndNothingIsLiveBeforeItIs() {
        val tile = StageTileState("t", "Sam", chat.dilla.model.ShareFrame("t"), isCamera = false, "1080p60", lowered = false, watchers = 0, TilePhase.Live, hasSound = false)
        show { Column { for (state in listOf(tile, tile.copy(isCamera = true), tile.copy(phase = TilePhase.Starting), tile.copy(isCamera = true, phase = TilePhase.Paused))) FloatingPicture(state, {}, {}) } }
        assertEquals(listOf("Sam’s screen, live. Back to the room", "Sam’s camera, live. Back to the room", "Sam · screen · Starting…", "Sam · camera · Picture paused"), said().filter { it.startsWith("Sam") })
    }

    @Test fun aSearchWithoutAnEmojiSaysSo() {
        fun picker(query: String, vararg emoji: Emoji) = show { Box(Modifier.testTag(query)) { SheetOver({ EmojiPicker(EmojiPickerState(query, EmojiTab.All, "Crew", listOf(EmojiGroup(null, emoji.toList()))), {}, {}) }) {} } }
        picker("hat", recent.first())
        assertEquals(0, said().count { it == "No emoji found" })
        picker("lunchbox")
        assertEquals(1, said().count { it == "No emoji found" })
    }

    @Test @Config(qualifiers = "w360dp-h640dp-xhdpi") fun onALowPhoneTheLastAnswerIsInSight() {
        show { SheetOver({ MessageSheet(packing, recent, {}, {}) }) {} }
        val last = compose.onNodeWithText("Block Mira").fetchSemanticsNode()
        assertTrue("${last.place} of ${last.boundsInRoot}", last.boundsInRoot.height == last.size.height.toFloat() && last.size.height > 0)
    }

    @Test fun aSheetFollowsTheFingerAndReducedMotionFades() {
        fun sheet(reduced: Boolean, keeps: Boolean): () -> Boolean {
            var isOpen by mutableStateOf(true)
            show(LookSettings(1f, contrast = false, reducedMotion = reduced)) {
                SheetOver(if (isOpen) ({ BottomSheet(SheetSize.Small, "Sheet", { if (!keeps) isOpen = false }, Modifier.testTag("$reduced")) { Box(Modifier.testTag("in $reduced")) { DillaButton("Inside", {}) } } }) else null) { Box(Modifier.fillMaxSize()) }
            }
            return { isOpen }
        }
        compose.mainClock.autoAdvance = false
        // With motion it comes from below.
        var isOpen = sheet(reduced = false, keeps = false)
        val places = mutableListOf<Int>()
        repeat(30) { compose.mainClock.advanceTimeByFrame(); places += topOf("in false") }
        assertTrue("it moves: $places", places.distinct().size > 5)
        val rest = topOf("in false")
        compose.onNodeWithText("Sheet").performTouchInput { down(center); moveBy(Offset(0f, 20.dp.toPx())); moveBy(Offset(0f, 20.dp.toPx())) }
        compose.mainClock.advanceTimeByFrame()
        assertTrue("it is under the finger: $rest, then ${topOf("in false")}", topOf("in false") - rest in 20..40)
        compose.onNodeWithText("Sheet").performTouchInput { advanceEventTime(300); moveBy(Offset(0f, -30.dp.toPx())); up() }
        compose.mainClock.advanceTimeBy(1_000)
        assertEquals("let go near its place it goes back", rest, topOf("in false"))
        assertEquals(true, isOpen())
        compose.onNodeWithText("Sheet").performTouchInput { down(center); repeat(8) { moveBy(Offset(0f, 20.dp.toPx())) }; up() }
        compose.mainClock.advanceTimeBy(1_000)
        assertEquals("pulled down it closes", false, isOpen())

        // Without motion it stands where it belongs from the first frame that shows it.
        isOpen = sheet(reduced = true, keeps = false)
        places.clear()
        repeat(30) { compose.mainClock.advanceTimeByFrame(); places += topOf("in true") }
        assertEquals("no position is animated", 1, places.drop(1).distinct().size)
        compose.onNodeWithText("Sheet").performTouchInput { down(center); repeat(8) { moveBy(Offset(0f, 20.dp.toPx())) }; up() }
        compose.mainClock.advanceTimeBy(1_000)
        assertEquals("and a finger still closes it", false, isOpen())

        // Whoever does not want it closed gets it back.
        isOpen = sheet(reduced = false, keeps = true)
        compose.mainClock.advanceTimeBy(1_000)
        compose.onNodeWithText("Sheet").performTouchInput { down(center); repeat(8) { moveBy(Offset(0f, 20.dp.toPx())) }; up() }
        compose.mainClock.advanceTimeBy(1_000)
        assertEquals(rest to true, topOf("in false") to isOpen())
        compose.mainClock.autoAdvance = true
    }

    @Test fun aHalfSheetIsPulledUpWithItsListAndByWords() {
        show {
            SheetOver({ BottomSheet(SheetSize.Half, "Sheet", {}) { Column(Modifier.testTag("list")) { DillaText("Inside", Type.body) } } }) { Box(Modifier.fillMaxSize()) }
        }
        val handle = compose.onNodeWithContentDescription("Sheet size")
        fun state() = handle.fetchSemanticsNode().config[SemanticsProperties.StateDescription]
        val half = topOf("list")
        assertEquals("Half" to listOf("Expand"), state() to actionsOf(handle.fetchSemanticsNode()))
        compose.runOnUiThread { handle.fetchSemanticsNode().config[SemanticsActions.CustomActions].single().action() }
        compose.waitForIdle()
        assertEquals("Full" to listOf("Collapse"), state() to actionsOf(handle.fetchSemanticsNode()))
        assertTrue("$half, then ${topOf("list")}", topOf("list") < half - 300)
        val full = topOf("list")
        val sheet = compose.onNodeWithText("Sheet")
        sheet.performTouchInput { down(center) }
        val places = List(10) { sheet.performTouchInput { moveBy(Offset(0f, 30.dp.toPx())) }; topOf("list") }
        assertEquals("every move counts, also the one after a move of the same size", List(9) { 30 }, places.zipWithNext { a, b -> b - a })
        assertTrue("$full, then $places", places.last() - full in 270..300)
        sheet.performTouchInput { advanceEventTime(300); moveBy(Offset(0f, 1f)); up() }
        compose.waitForIdle()
        assertEquals("a finger brings it back to half", "Half" to half, state() to topOf("list"))
    }

    @Test fun theStateIsInWordsNotOnlyInColour() {
        show {
            Column {
                for (mic in Mic.entries) for (deafened in listOf(false, true)) Dock(DockState(mic, deafened, OutputKind.Wired), {})
                for (on in listOf(true, false)) SwitchRow("Switch", on, {})
                for (presence in Presence.entries) MemberRow(Cast.mira.person(presence), {}, {})
            }
        }
        val said = said()
        // The word says what a tap does, the state how things are.
        assertEquals(listOf("Mute, microphone on", "Unmute, muted", "Mic off", "Muted by a moderator"), said.filter { it.startsWith("Mute") || it.startsWith("Unmute") || it == "Mic off" }.distinct())
        assertEquals(listOf("Deafen, Off", "Undeafen, deafened"), said.filter { "eafen" in it }.distinct())
        assertEquals(listOf("Switch, On", "Switch, Off"), said.filter { it.startsWith("Switch") })
        // What nobody knows has no word, and is not said to be offline.
        assertEquals(listOf("online", "idle", "do not disturb", "offline").map { "Mira · $it · @mira" } + "Mira · @mira", said.filter { it.startsWith("Mira") })
        // And as many of them are drawn, not only said.
        val drawn = compose.onAllNodes(isRoot(), useUnmergedTree = true).fetchSemanticsNodes().flatMap { it.withAllBelow() }.mapNotNull { it.config.getOrNull(SemanticsProperties.Text)?.joinToString() }
        for (word in listOf("Mute", "Unmute", "Mic off", "Muted", "Deafen", "Undeafen", "Headset", "On", "Off", "online · @mira", "idle · @mira", "do not disturb · @mira", "offline · @mira")) assertTrue("$word in $drawn", word in drawn)
        show { Column { for (mark in listOf(Mark.New(3), Mark.Mention(1))) DmRowView(DmRow(idOf("mira"), listOf(Cast.mira.person()), "Mira", DmPreview.NoMessages, "", mark, muted = false, callTime = null), {}, {}, {}) } }
        assertEquals(listOf("Mira · 3 new", "Mira · 1 mention"), said().filter { it.startsWith("Mira") && "new" in it || "mention" in it }.map { it.substringBefore(" · No") })
    }

    @Test fun theFieldGrowsToFiveLinesThenScrolls() {
        for ((factor, first, most) in listOf(Triple(1f, 48, 5), Triple(2f, 64, 3))) {
            var state by mutableStateOf(FieldState.Open("", FieldPlace.Thread))
            show(LookSettings(factor, contrast = false, reducedMotion = false)) {
                Box(Modifier.testTag("$factor")) { MessageField(state, { if (it is FieldAction.Edit) state = state.copy(text = it.written.text) }) }
            }
            val field = compose.onNode(hasSetTextAction() and hasAnyAncestor(hasTestTag("$factor")))
            val heights = (0..7).map { lines ->
                field.performTextReplacement(List(lines) { "line" }.joinToString("\n"))
                compose.waitForIdle()
                with(field.fetchSemanticsNode()) { (size.height / inDp).roundToInt() }
            }
            assertEquals("text $factor, empty and with one line", listOf(first, first), heights.take(2))
            assertEquals("text $factor: $heights", heights[most], heights.last())
            assertEquals("text $factor: every line up to $most makes it higher: $heights", most, heights.drop(1).take(most).distinct().size)
        }
    }

    /** A program is not taken for a person: its messages have the tag that its row has. */
    @Test fun aMessageOfABotSaysSo() {
        var message by mutableStateOf(packing.copy(author = Cast.rota.person()))
        show { MessageView(message, {}) }
        fun drawn() = compose.onAllNodesWithText("bot", useUnmergedTree = true).fetchSemanticsNodes().size
        assertEquals(1, drawn())
        message = packing
        compose.waitForIdle()
        assertEquals(0, drawn())
    }

    /** A name may be cut. What we say ourselves is there whole on the small phone. */
    @Test fun theRejoiningBarSaysAllOfItsSentence() {
        show { Box(Modifier.width(360.dp)) { CallBarView(CallBar(CallPlace.Room(Cast.Rooms.lounge, Cast.midgard.name), null, CallBarState.Rejoining), {}) } }
        val layouts = mutableListOf<TextLayoutResult>()
        compose.onNodeWithText("This can take up to 30 seconds", useUnmergedTree = true).fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action?.invoke(layouts)
        val layout = layouts.single()
        assertEquals("lines, cut", 2 to false, layout.lineCount to (layout.hasVisualOverflow || layout.isLineEllipsized(layout.lineCount - 1)))
    }

    /** What the phone draws before the app does cannot ask the design, so it is compared with it. */
    @Test fun theIconAndTheLaunchAreTheDesigns() {
        fun file(path: String) = File(path).readText()
        fun found(what: String, text: String) = Regex("$what=\"([^\"]+)\"").findAll(text).map { it.groupValues[1] }.toList()
        fun drawn(color: Color) = "#%08X".format(color.toArgb())
        val icons = "../screens/src/main/res/drawable"
        val mark = file("src/main/res/drawable/launcher_mark.xml")
        assertEquals(listOf("brand_letter", "brand_caret").flatMap { found("pathData", file("$icons/ic_$it.xml")) }, found("pathData", mark))
        assertEquals(listOf(Colors.avatarInitials, Colors.accent2).map(::drawn), found("fillColor", mark))
        assertEquals(listOf(drawn(Colors.brandIcon)), found("android:color", file("src/main/res/drawable/launcher_ground.xml")))
        val launch = file("src/main/res/drawable/launch.xml")
        assertEquals(listOf(Colors.ground, Colors.brandIcon).map(::drawn), found("android:color", launch))
        assertEquals(listOf(Colors.glowOnboarding.color, Colors.ground).map(::drawn), found("(?:start|end)Color", launch))
        assertEquals(listOf(Sizes.launchTile, Sizes.launchTile * 1.5f).map { "${it.value.roundToInt()}dp" }, found("width", launch))
        assertEquals(listOf("${Sizes.launchTileRadius.value.roundToInt()}dp"), found("radius", launch))
        assertTrue(">${drawn(Colors.ground)}<" in file("src/main/res/values/theme.xml"))
        val app = ApplicationProvider.getApplicationContext<Context>()
        assertTrue(app.getDrawable(app.applicationInfo.icon) is AdaptiveIconDrawable)
    }
}
