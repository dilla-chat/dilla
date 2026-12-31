package chat.dilla.gallery

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.absoluteOffset
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredHeight
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.semantics.hideFromAccessibility
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.DillaTheme
import chat.dilla.design.LookSettings
import chat.dilla.design.MayShorten
import chat.dilla.design.Shortening
import chat.dilla.design.Type
import chat.dilla.design.fixedSize
import chat.dilla.design.floats
import chat.dilla.design.style
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.GraphicsMode

/** The checks of the sweep against small screens that are wrong in one way, each beside one that is right. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class SweepCheckTest {
    @Test fun anEmptyScreenIsFound() {
        finds("nothing is on the screen", nothingToFind) { Box(Modifier.size(100.dp)) }
        passes(nothingToFind) { Say("general") }
    }

    @Test fun aCutTextIsFound() {
        finds("\"$LONG\" is cut", noTextIsCut) { DillaText(LONG, Type.row, maxLines = 1) }
        finds("cut off by what is around it", noTextIsCut) { Box(Modifier.height(20.dp).clipToBounds()) { Say(LONG, Modifier.requiredHeight(120.dp)) } }
        finds("\"row 59\" has no room", noTextIsCut) { Column { repeat(60) { Say("row $it") } } }
        // Only the text that carries the tag is excused, not the one beside it or what is cut in another way.
        finds("\"$LONG\" is cut", noTextIsCut) { Column { DillaText(LONG, Type.row, shorten = Shortening.Header); DillaText(LONG, Type.row, maxLines = 1) } }
        finds("$LONG\" is cut", noTextIsCut) { BasicText("$LONG $LONG $LONG", Modifier.semantics { set(MayShorten, true) }, maxLines = 1) }
        // Both marks on one text, and neither covers the other.
        passes(noTextIsCut) { DillaText("$LONG $LONG $LONG", Type.row, Modifier.fixedSize(), shorten = Shortening.Name) }
        passes(noTextIsCut) { DillaText(LONG, Type.row, shorten = Shortening.Name) }
        passes(noTextIsCut) { DillaText(LONG, Type.row, shorten = Shortening.Header) }
        passes(noTextIsCut) { Column(Modifier.verticalScroll(rememberScrollState())) { repeat(60) { Say("row $it") } } }
    }

    @Test fun aSmallTargetIsFound() {
        finds("\"second\" can be tapped on 44 x 48 only, beside \"first\"", everyTargetIsLarge) { Row(Modifier.padding(8.dp)) { Button("first", 40.dp); Button("second", 40.dp) } }
        finds("\"leave\" can be tapped on 39 x 39 only", everyTargetIsLarge) { Button("leave", 30.dp) }
        // It is 48 wide; the box around it lets 20 through.
        finds("\"mute\" can be tapped on 20 x 48 only", everyTargetIsLarge) { Box(Modifier.padding(60.dp).size(60.dp).clipToBounds()) { Box(Modifier.absoluteOffset(x = 40.dp)) { Button("mute", 48.dp) } } }
        // 44 drawn, 48 to touch: the room around it is its own.
        passes(everyTargetIsLarge) { Row(Modifier.padding(8.dp)) { Button("mute", 44.dp); Box(Modifier.width(4.dp)); Button("leave", 44.dp) } }
        passes(everyTargetIsLarge) { Row { Button("mute", 48.dp); Button("leave", 48.dp) } }
        passes(everyTargetIsLarge) { Box(Modifier.size(200.dp).clickable {}.semantics { contentDescription = "row" }.padding(20.dp)) { Button("inside", 44.dp) } }
        passes(everyTargetIsLarge) { BasicTextField("0123", {}, Modifier.size(100.dp).semantics { contentDescription = "Recovery key" }) }
        passes(everyTargetIsLarge) {
            BasicText(buildAnnotatedString { append("see "); withLink(LinkAnnotation.Clickable("wiki") {}) { append("the wiki") }; append(" and "); withLink(LinkAnnotation.Clickable("map") {}) { append("map") } })
        }
    }

    /** Something that floats is no excuse: a pull has to bring out what it covers. */
    @Test fun whatIsOnlyEverUnderSomethingIsFound() {
        @Composable fun Page(row: @Composable (Int) -> Unit, room: Int = 100, above: @Composable () -> Unit = {}) = Box(Modifier.fillMaxSize()) {
            Column { above(); Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = room.dp)) { repeat(60) { row(it) } } }
            Box(Modifier.align(Alignment.BottomStart).fillMaxWidth().floats().background(Color.White)) { DillaText("newest", Type.row, Modifier.size(60.dp), Color.Red) }
        }
        passes(everyTextIsSeen) { Page({ Say("row $it", Modifier.height(50.dp)) }) }
        finds("\"row 59\" is only ever seen under what floats over it", everyTextIsSeen) { Page({ Say("row $it", Modifier.height(50.dp)) }, room = 0) }
        // One that nobody can see anywhere, under the line at one of the steps.
        finds("\"row 9\" is not to be seen", everyTextIsSeen) { Page({ if (it == 9) Box { Say("row 9", Modifier.height(50.dp)); Box(Modifier.matchParentSize().background(Color.White)) } else Say("row $it", Modifier.height(50.dp)) }) }
        // It comes with the first step, over what that step has brought.
        passes(everyTextIsSeen) {
            BoxWithConstraints(Modifier.fillMaxSize()) {
                val scroll = rememberScrollState()
                val whole = maxHeight
                Column(Modifier.verticalScroll(scroll)) { Say("first", Modifier.height(whole * 1.2f)); Say("second", Modifier.height(whole / 2)) }
                if (scroll.value > 0) Box(Modifier.padding(top = whole * 0.45f).fillMaxWidth().height(whole / 5).floats().background(Color.White)) { DillaText("newest", Type.row, color = Color.Red) }
            }
        }
        // Over a ground of its own colour. (N6 of 9a's review)
        finds("\"same\" is not to be seen", everyTextIsSeen) { Box(Modifier.fillMaxSize().background(Color.Red)) { DillaText("same", Type.row, color = Color.Red) } }
        // What stands still cannot be pulled out.
        finds("\"field\" is not to be seen", everyTextIsSeen) { Box(Modifier.fillMaxSize()) { Say("general"); Say("field", Modifier.align(Alignment.BottomStart)); Box(Modifier.align(Alignment.BottomStart).size(200.dp).floats().background(Color.White)) { Say("newest", Modifier.padding(top = 20.dp)) } } }
    }

    /** Something that floats may be missing in the order at a larger text only, and what it covers may be missing only if no step had it free. */
    @Test fun whatFloatsIsNoExcuseForTheOrder() {
        @Composable fun Page(high: Int, row: @Composable (Int) -> Unit = { Say("row $it", Modifier.height(50.dp)) }) = Box(Modifier.fillMaxSize()) {
            Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = high.dp)) { repeat(60) { row(it) } }
            Box(Modifier.align(Alignment.BottomStart).fillMaxWidth().floats().background(Color.White)) { Say("newest", Modifier.size(high.dp)) }
        }
        screenReaderOn(RuntimeEnvironment.getApplication())
        val rows = (0..59).map { "row $it" }
        val pill = Sweep().run(listOf(Fixture("pill") { Page(60) }), check = readInOrder { rows })
        assertTrue("$pill", pill.any { "text 1.0" in it && "\"newest\" is read, and the list does not have it" in it } && pill.none { "text 2.0" in it })
        // A row that something else lies over. At some step the line that floats stands over one of these rows too, and that must not excuse it: at another it is free.
        val lids = (10..30).associateBy { "lost $it" }
        val lost = Sweep().run(lids.map { (id, at) -> Fixture(id) { Page(60) { if (it == at) Box { Say("row $at", Modifier.height(50.dp)); Say("lid", Modifier.matchParentSize()) } else Say("row $it", Modifier.height(50.dp)) } } }, check = readInOrder { page -> rows.flatMap { if (it == "row ${lids[page.id]}") listOf(it, "lid") else listOf(it) } + "newest" })
        assertEquals(emptyList<String>(), lids.filter { (id, at) -> lost.none { it.startsWith("$id, 360 x 640, text 1.0") && "\"row $at\" is not read" in it } }.keys.toList())
        // However high it is, the walk takes steps so short that all comes out from under it.
        passes(everyTextIsSeen) { Page(200) }
    }

    @Test fun aPageThatFloatsNeedsItsPlaceOnTheList() {
        fun problems(allowed: Set<String>, screen: @Composable () -> Unit) = Floating().also { Sweep().run(listOf(Fixture("page", screen = screen)), check = it.look) }.problems(allowed)
        assertEquals(listOf("page has something that floats, and the list does not say so"), problems(emptySet()) { Say("bar", Modifier.floats()) })
        assertEquals(emptyList<String>(), problems(setOf("page")) { Say("bar", Modifier.floats()) })
        assertEquals(listOf("page has nothing that floats: take it off the list"), problems(setOf("page")) { Say("bar") })
    }

    @Test fun aCoveredControlIsFound() {
        // A finger goes through a text, a screen reader does not.
        finds("\"join\" is covered by \"reconnecting\"", everyTargetIsLarge) { Box { Button("join", 100.dp); Say("reconnecting", Modifier.size(100.dp)) } }
        finds("\"join\" cannot be tapped", everyTargetIsLarge) { Box { Button("join", 100.dp); Box(Modifier.size(100.dp).pointerInput(Unit) {}) } }
        finds("\"row 59\" is covered by \"bar\"", everyTargetIsLarge) {
            Box { Column(Modifier.verticalScroll(rememberScrollState())) { repeat(60) { Button("row $it", 60.dp) } }; Say("bar", Modifier.align(Alignment.BottomStart).size(100.dp)) }
        }
        // What the list can bring out from under the bar is not covered.
        passes(everyTargetIsLarge) {
            Box(Modifier.fillMaxSize()) {
                Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 100.dp)) { repeat(60) { Button("row $it", 60.dp) } }
                Say("bar", Modifier.align(Alignment.BottomStart).size(100.dp))
            }
        }
    }

    @Test fun aSmallTargetFurtherDownIsFound() =
        finds("\"second\" can be tapped on 44 x 48 only", everyTargetIsLarge) { LazyColumn { items(40) { Say("row $it") }; item { Row(Modifier.padding(8.dp)) { Button("first", 40.dp); Button("second", 40.dp) } } } }

    @Test fun aControlWithoutANameIsFound() {
        finds("a control has no name", everyControlIsNamed) { Box(Modifier.size(48.dp).clickable {}) }
        finds("a control has no name", everyControlIsNamed) { Box(Modifier.size(48.dp).clickable {}) { Say("‹") } }
        finds("a control has no name", everyControlIsNamed) { BasicTextField("0123", {}, Modifier.size(100.dp)) }
        passes(everyControlIsNamed) { Box(Modifier.size(100.dp).clickable {}) { Say("Join") } }
        passes(everyControlIsNamed) { BasicTextField("0123", {}, Modifier.size(100.dp).semantics { contentDescription = "Recovery key" }) }
    }

    @Test fun aStopWithTooManyActionsIsFound() {
        fun page(count: Int): @Composable () -> Unit = { Say("a message", Modifier.semantics(mergeDescendants = true) { customActions = List(count) { CustomAccessibilityAction("link $it") { true } } }) }
        finds("has 33 actions", noStopHasTooManyActions, page(33))
        passes(noStopHasTooManyActions, page(32))
    }

    @Test fun aNodeBeyondTheEdgeIsFound() {
        finds("\"general\" goes from 350 to", nothingLeavesTheSides) { Box(Modifier.absoluteOffset(x = 350.dp)) { Say("general") } }
        finds("\"general\" goes from -10 to", nothingLeavesTheSides) { Box(Modifier.absoluteOffset(x = (-10).dp)) { Say("general") } }
        passes(nothingLeavesTheSides) { Row(Modifier.horizontalScroll(rememberScrollState())) { repeat(40) { Say("general ") } } }
        // A field of one line moves its text under the cursor and cuts it at its own edge. The field itself has to stay.
        val typed = @Composable { modifier: Modifier -> BasicTextField(TextFieldValue("0123 ".repeat(40), TextRange(200)), {}, modifier.width(200.dp), singleLine = true) { inner -> Box { inner() } } }
        passes(nothingLeavesTheSides) { typed(Modifier) }
        finds("\"0123 ", nothingLeavesTheSides) { typed(Modifier.absoluteOffset(x = 350.dp)) }
    }

    @Test fun placesThatShareNothingStayInTheirOrder() {
        // Capitals are in a list of their own, below the other.
        assertEquals("abcRST", Reading().apply { for (place in listOf("abRS", "bcST")) add(place.map { it.code to "$it" }, upwards = false, lists = place.associate { it.code to if (it.isUpperCase()) 2 else 1 }) }.said.joinToString(""))
        assertEquals("abcRST", Reading().apply { for (place in listOf("abRS", "abST", "bcST")) add(place.map { it.code to "$it" }, upwards = false, lists = place.associate { it.code to if (it.isUpperCase()) 2 else 1 }) }.said.joinToString(""))
        fun read(vararg places: String, upwards: Boolean = false) = Reading().apply { for (place in places) add(place.map { it.code to "$it" }, upwards) }.said.joinToString("")
        assertEquals("abcd", read("ab", "bcd"))
        // A tall part can take the whole step, and then nothing is seen twice.
        assertEquals("abcd", read("ab", "cd"))
        assertEquals("cdab", read("ab", "cd", upwards = true))
        // What comes in front of something known stands there, not in front of everything.
        assertEquals("axbc", read("ab", "xbc"))
        // Between bars that stay.
        assertEquals("(abcd)", read("(ab)", "(cd)"))
        assertEquals("(cdab)", read("(ab)", "(cd)", upwards = true))
    }

    /** A page that ends above the bar: Compose still names a button that lies under the bar, and first of all, as its place is empty. Nobody gets there. */
    @Test fun whatWaitsBelowTheEdgeIsNotReadYet() {
        screenReaderOn(RuntimeEnvironment.getApplication())
        for (lies in 0..48 step 4) {
            val below = Fixture("below by $lies") { BoxWithConstraints(Modifier.padding(bottom = 48.dp)) { val room = maxHeight; Column(Modifier.verticalScroll(rememberScrollState())) { Say("first", Modifier.height(40.dp)); Spacer(Modifier.height(room - 40.dp + lies.dp)); Button("second", 48.dp) } } }
            assertEquals(emptyList<String>(), readingProblems(below, listOf("first", "second")))
        }
    }

    @Test fun aWrongOrderIsFound() {
        screenReaderOn(RuntimeEnvironment.getApplication())
        val rows: @Composable () -> Unit = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                Box(Modifier.size(48.dp).clickable {}.semantics { contentDescription = "Back" }) { Say("‹") }
                Row(Modifier.height(400.dp).clickable {}) { Say("loot, channel"); Say("1 mention") }
                Row(Modifier.height(900.dp).clickable {}) { Say("general, channel"); Say("3 new") }
                Say("Harbour")
            }
        }
        fun problems(vararg wanted: String) = readingProblems(Fixture("bad", screen = rows), wanted.toList())
        assertEquals(emptyList<String>(), problems("Back", "loot, channel · 1 mention", "general, channel · 3 new", "Harbour"))
        assertTrue(problems("loot, channel · 1 mention", "Back").first().endsWith("\"Back\" is read too early"))
        assertTrue(problems("Back", "loot, channel · 2 mentions").first().endsWith("\"loot, channel, 2 mentions\" is not read"))
        // The list writes " · " between the parts of a stop, and some texts have one of their own.
        assertEquals(emptyList<String>(), readingProblems(Fixture("dot") { Say("New account · step 3 of 6") }, listOf("New account · step 3 of 6")))
        // One stop alone on the screen has no neighbour, and is still read.
        val alone = Fixture("alone") { Column(Modifier.verticalScroll(rememberScrollState())) { for (name in listOf("one", "two", "three")) Say(name, Modifier.height(2000.dp)) } }
        assertEquals(emptyList<String>(), readingProblems(alone, listOf("one", "two", "three")))
        // The order is the one Compose gives Android, not the one in the source.
        val moved = Fixture("bad") { Column(Modifier.semantics { isTraversalGroup = true }) { Say("second"); Say("first", Modifier.semantics { traversalIndex = -1f }) } }
        assertEquals(emptyList<String>(), readingProblems(moved, listOf("first", "second")))
        // With large text a page may stack what stood side by side, and in another order.
        val stacked = Fixture("bad") { Column { for (name in if (Dilla.look.textFactor > 1f) listOf("second", "first") else listOf("first", "second")) Say(name) } }
        assertEquals(listOf("bad, 360 x 640, text 2.0", "bad, 412 x 915, text 2.0"), readingProblems(stacked, listOf("first", "second")).map { it.substringBefore(":") }.distinct())
    }

    @Test fun aPageIsLookedAtBeforeItMoves() {
        val sheet: @Composable (@Composable () -> Unit) -> Unit = { head ->
            Column { Say("behind") }
            Sheet { Column { head(); LazyColumn { items(90) { Say("row $it") } } } }
        }
        finds("a control has no name", everyControlIsNamed) { sheet { Box(Modifier.size(48.dp).clickable {}) } }
        finds("\"Members\" is gone once its list was scrolled to the start", nothingToFind) { sheet { Say("Members") } }
        passes(everyControlIsNamed) { Column { Button("Close", 48.dp); LazyColumn { items(90) { Say("row $it") } } } }
        // Its title scrolls with the rest.
        finds("\"Members\" is gone once its list was scrolled to the start", nothingToFind) { Column { Say("behind") }; Sheet { LazyColumn { item { Say("Members") }; items(90) { Say("row $it") } } } }
        // A way to the newest message goes when the list is there, and nothing in front has closed.
        passes(nothingToFind) {
            val list = rememberLazyListState(initialFirstVisibleItemIndex = 40)
            Box { LazyColumn(state = list) { items(90) { Say("message $it") } }; if (list.canScrollBackward) Say("To the start") }
        }
    }

    @Test fun whatASmallThingCoversIsNotCovered() {
        passes(everyTargetIsLarge) { Box { Button("picture", 200.dp); Box(Modifier.align(Alignment.Center)) { Button("play", 48.dp) } } }
        passes(everyTargetIsLarge) { Box { Button("picture", 300.dp); Say("starting", Modifier.align(Alignment.Center)) } }
        // Two thirds of it, the middle too.
        finds("\"picture\" is covered by \"reconnecting\"", everyTargetIsLarge) { Box { Button("picture", 200.dp); Say("reconnecting", Modifier.size(200.dp, 130.dp)) } }
    }

    @Test fun whatLiesBehindASheetIsOutOfThePage() {
        val behind: @Composable () -> Unit = { Button("behind", 100.dp) }
        val sheet: @Composable () -> Unit = { Box(Modifier.fillMaxSize().background(Colors.surface).pointerInput(Unit) {}) { Button("Close", 48.dp) } }
        passes(everyTargetIsLarge) { Box { Box(Modifier.clearAndSetSemantics {}) { behind() }; sheet() } }
        finds("\"behind\" cannot be tapped", everyTargetIsLarge) { Box { Box(Modifier.padding(80.dp)) { behind() }; sheet() } }
        // A list that nobody can scroll stays where it stood, at its start or at its end.
        for (first in listOf(0, 60)) passes(nothingStandsInTheBars) {
            Box(Modifier.clearAndSetSemantics {}) { LazyColumn(state = rememberLazyListState(first), contentPadding = WindowInsets.safeDrawing.asPaddingValues()) { items(90) { Say("row $it") } } }
            Box(Modifier.fillMaxSize().pointerInput(Unit) {}.safeDrawingPadding()) { Say("Members") }
        }
        finds("\"tab\" stands under the line for gestures", nothingStandsInTheBars) { Say("page", Modifier.safeDrawingPadding()); Box(Modifier.fillMaxSize().clearAndSetSemantics {}) { Say("tab", Modifier.align(Alignment.BottomStart)) } }
    }

    @Test fun aTextThatIsFixedOnPurposeIsListed() {
        val initials: @Composable (Modifier) -> Unit = { BasicText("MI", it, style = TextStyle(color = Colors.avatarInitials, fontSize = 9.sp)) }
        val emoji: @Composable (Modifier) -> Unit = { BasicText("\uD83C\uDF89", it, style = TextStyle(fontSize = 24.sp)) }
        finds("\"MI\" is", everyTextHasAStyle) { initials(Modifier) }
        passes(everyTextHasAStyle) { Column { initials(Modifier.fixedSize()); emoji(Modifier.fixedSize()) } }
        // An emoji has its own colours. Under a ground it is not to be seen all the same, and neither are initials.
        passes(everyTextIsSeen) { Column { emoji(Modifier); DillaText("\uD83D\uDC4D", Type.body); DillaText("\uD83C\uDDF8\uD83C\uDDEA", Type.body); DillaText("1\uFE0F\u20E3", Type.body) } }
        finds("\uD83C\uDF89\" is not to be seen", everyTextIsSeen) { Box { emoji(Modifier); Box(Modifier.size(300.dp).background(Colors.surface)) } }
        finds("\"MI\" is not to be seen", everyTextIsSeen) { Box { initials(Modifier.fixedSize()); Box(Modifier.size(300.dp).background(Colors.surface)) } }
        // The mark hides nothing: every page says which texts carry it.
        val fixed = FixedSizes()
        val screens = listOf(Fixture("a") { LazyColumn { items(60) { Say("row $it") }; item { initials(Modifier.fixedSize()) } } }, Fixture("b") { Say("general", Modifier.fixedSize()) }, Fixture("c") { Say("loot") })
        Sweep().run(screens, check = fixed.look)
        assertEquals(listOf("b: \"general\" does not grow with the text, and the list of what may does not say so"), fixed.problems(listOf("a", "b", "c"), mapOf("a" to setOf("MI"))))
        assertEquals(listOf("c: \"LO\" is on the list of what does not grow, and is not there"), fixed.problems(listOf("a", "b", "c"), mapOf("a" to setOf("MI"), "b" to setOf("general"), "c" to setOf("LO"), "z" to setOf("other family"))))
    }

    @Test fun aControlThatAReaderDoesNotFindIsFound() {
        finds("a finger finds \"mute\", a screen reader does not", everyTargetIsLarge) { Column { Say("Lounge"); Box(Modifier.clearAndSetSemantics {}) { Button("mute", 48.dp) } } }
        finds("a finger finds \"a control without a name\", a screen reader does not", everyTargetIsLarge) {
            Column { Say("Lounge"); Box(Modifier.size(10.dp).clickable {}.semantics { hideFromAccessibility() }) }
        }
        // Hidden on purpose: the stop it stands under has the same among its actions. That of another row does not count.
        @Composable fun row(text: String, chip: String, action: String) = Column {
            Say(text, Modifier.semantics { customActions = listOf(CustomAccessibilityAction(action) { true }) })
            Box(Modifier.size(48.dp).clickable {}.semantics { contentDescription = chip; hideFromAccessibility() })
        }
        passes(everyTargetIsLarge) { row("agreed", chip = "Heart, 1 reaction", action = "Heart, 1 reaction") }
        finds("a finger finds", everyTargetIsLarge) { Column { row("agreed", chip = "Heart, 1 reaction", action = "Reply"); row("in", chip = "Party, 1 reaction", action = "Heart, 1 reaction") } }
        // "Off" says how it stands, not what it is.
        finds("a control has no name", everyControlIsNamed) { Row { Say("Also block Tor"); Box(Modifier.size(48.dp).toggleable(value = false, role = Role.Switch) {}) } }
        passes(everyControlIsNamed) { Row(Modifier.toggleable(value = false, role = Role.Switch) {}) { Say("Also block Tor"); Box(Modifier.size(48.dp)) } }
    }

    @Test fun whatIsSqueezedToNothingIsFound() {
        val sign: @Composable () -> Unit = { Box(Modifier.size(20.dp).semantics { contentDescription = "Microphone off" }) }
        finds("\"Microphone off\" has no room: it is 0 x", noTextIsCut) { Row { Say(LONG); sign() } }
        passes(noTextIsCut) { Row { Say(LONG, Modifier.weight(1f)); sign() } }
        finds("\"mute\" has no room: it is drawn 0 x", everyTargetIsLarge) { Row(Modifier.padding(24.dp)) { Say(LONG); Button("mute", 44.dp) } }
        passes(everyTargetIsLarge) { Row(Modifier.padding(24.dp)) { Say(LONG, Modifier.weight(1f)); Button("mute", 44.dp) } }
        val name: @Composable (Dp) -> Unit = { width -> DillaText("general-and-more", Type.row, Modifier.width(width), shorten = Shortening.Header) }
        finds("\"general-and-more\" is shortened to", noTextIsCut) { name(10.dp) }
        finds("\"general-and-more\" has no room", noTextIsCut) { LazyColumn { item { name(0.dp) }; item { Say("loot") } } }
        passes(noTextIsCut) { name(160.dp) }
    }

    @Test fun aTextThatGoesRoundTheThemeIsFound() {
        finds("\"body\" is 29.0 high, and no style is at text 2.0", everyTextHasAStyle) { BasicText("body", style = TextStyle(fontSize = 17.sp)) }
        finds("and no style is at text 2.0", everyTextHasAStyle) { BasicText("server", style = TextStyle(fontSize = Type.serverName.size.sp)) }
        finds("and no style is at text 2.0", everyTextHasAStyle) { DillaText("server", Type.serverName); BasicText(buildAnnotatedString { append("a "); withStyle(SpanStyle(fontSize = 9.sp)) { append("b") } }, style = Type.body.style()) }
        // At this text the design has a size of 15 and one of 16, with other lines.
        finds("\"body\" is 15.0 high in lines of 22.0, and no style is at text 2.0", everyTextHasAStyle) { DillaTheme(LookSettings(1f, contrast = true, reducedMotion = true), PlaceholderPictures) { DillaText("body", Type.body) } }
        finds("\"row\" is 16.0 high in lines of 22.0, and no style", everyTextHasAStyle) { DillaTheme(LookSettings(1f, contrast = true, reducedMotion = true), PlaceholderPictures) { DillaText("row", Type.row) } }
        finds("\"plain\" has no size of its own", everyTextHasAStyle) { BasicText("plain") }
        finds("\"a b\" has no size of its own", everyTextHasAStyle) { BasicText(buildAnnotatedString { append("a "); withStyle(SpanStyle(fontSize = 0.5.em)) { append("b") } }, style = Type.body.style()) }
        passes(everyTextHasAStyle) { Column { DillaText("server", Type.serverName); DillaText("body", Type.body); DillaText("small", Type.micro) } }
        // And what else a person asks of the look comes with the largest text.
        val looks = mutableSetOf<LookSettings>()
        passes(nothingToFind) { Say("look"); looks += Dilla.look }
        assertEquals(setOf(LookSettings(1f, contrast = false, reducedMotion = false), LookSettings(2f, contrast = true, reducedMotion = true)), looks)
    }

    @Test fun whatStandsInTheBarsIsFound() {
        val rows: @Composable (Modifier) -> Unit = { LazyColumn(it) { items(90) { Say("row $it") } } }
        finds("\"Lounge\" stands under the clock", nothingStandsInTheBars) { Say("Lounge") }
        passes(nothingStandsInTheBars) { Say("Lounge", Modifier.safeDrawingPadding()) }
        finds("\"Join\" stands under the line for gestures", nothingStandsInTheBars) { Box(Modifier.fillMaxSize()) { Box(Modifier.align(Alignment.BottomStart)) { Button("Join", 48.dp) } } }
        passes(nothingStandsInTheBars) { Box(Modifier.fillMaxSize().safeDrawingPadding()) { Box(Modifier.align(Alignment.BottomStart)) { Button("Join", 48.dp) } } }
        finds("\"row 0\" stands under the clock", nothingStandsInTheBars) { rows(Modifier) }
        finds("\"row 89\" stands under the line for gestures", nothingStandsInTheBars) { rows(Modifier.statusBarsPadding()) }
        // A list may run under both bars, if its ends do not stop there.
        passes(nothingStandsInTheBars) { LazyColumn(contentPadding = WindowInsets.safeDrawing.asPaddingValues()) { items(90) { Say("row $it") } } }
        // A picture that is a button fills the screen.
        passes(nothingStandsInTheBars) { Box(Modifier.fillMaxSize().clickable {}.semantics { contentDescription = "Show the controls" }) }
    }

    @Test fun aTextThatIsPaintedOverIsFound() {
        val ground: @Composable (Modifier) -> Unit = { Box(it.background(Colors.surface)) }
        finds("\"Lounge\" is not to be seen", everyTextIsSeen) { Box { Say("Lounge"); ground(Modifier.size(300.dp)) } }
        passes(everyTextIsSeen) { Box { ground(Modifier.size(300.dp)); Say("Lounge") } }
        // The last rows end under a bar that is a plain ground with a small text on it.
        val list: @Composable (Dp) -> Unit = { end ->
            Box(Modifier.fillMaxSize()) {
                LazyColumn(contentPadding = PaddingValues(bottom = end)) { items(60) { Say("row $it") } }
                Box(Modifier.align(Alignment.BottomStart).fillMaxWidth().height(100.dp).background(Colors.surface)) { Say("in a call") }
            }
        }
        finds("\"row 59\" is not to be seen", everyTextIsSeen) { list(0.dp) }
        passes(everyTextIsSeen) { list(100.dp) }
        // The smallest and the quietest letters too, on every ground, and a text behind a sheet in a part without semantics.
        passes(everyTextIsSeen) { Column { for (type in listOf(Type.micro, Type.extraSmall, Type.tabLabel, Type.body)) for (color in listOf(Dilla.colors.textQuiet, Dilla.colors.textBody, Colors.text3, Dilla.colors.accentSign)) Box(Modifier.background(Colors.surfaceHigh)) { DillaText("illi", type, color = color) } } }
        passes(everyTextIsSeen) { Box { Box(Modifier.clearAndSetSemantics {}) { Say("Lounge") }; ground(Modifier.size(300.dp)); Say("Close", Modifier.padding(100.dp)) } }
    }

    @Test fun aSecondWindowIsFound() =
        finds("it has 2 windows", nothingToFind) { Say("page"); Dialog({}) { Say("sheet") } }

    @Test fun twoIdsThatShowTheSameAreFound() {
        val likeness = Likeness()
        val screens = listOf(
            Fixture("a") { Say("Lounge") }, Fixture("b") { Say("Lounge") }, Fixture("c") { Say("Lounge") }, Fixture("d") { Say("Raid") },
            Fixture("on") { Box(Modifier.size(48.dp).semantics { contentDescription = "tab"; selected = true }) }, Fixture("off") { Box(Modifier.size(48.dp).semantics { contentDescription = "tab"; selected = false }) },
        )
        Sweep().run(screens, check = likeness.look)
        val ids = screens.map { it.id }
        assertEquals(listOf("a and b", "a and c"), likeness.problems(ids, emptyMap()).map { it.substringBefore(" show") })
        assertEquals(emptyList<String>(), likeness.problems(ids, mapOf(("a" to "b") to "a reason", ("a" to "c") to "a reason")))
        assertEquals("a and d no longer show the same", likeness.problems(ids, mapOf(("a" to "b") to "", ("a" to "c") to "", ("a" to "d") to "")).single().substringBefore(":"))
    }

    @Test fun aPageWithoutAnOrderIsNamedAndTheRestIsSwept() {
        screenReaderOn(RuntimeEnvironment.getApplication())
        val covered = { id: String -> Fixture(id) { Box { Say("one"); Say("two", Modifier.padding(top = 100.dp)); Say("over all", Modifier.fillMaxSize()) } } }
        val fine = Fixture("fine") { Column { Say("one"); Say("two") } }
        val order = { readInOrder { listOf("one", "two") } }
        val found = Sweep().run(listOf(covered("bad"), fine), check = order())
        assertTrue("$found", found.isNotEmpty() && found.all { it.startsWith("bad, ") } && found.any { "one part covers the others" in it })
        // Two pages without one, and none with: then it is Compose.
        assertThrows(ComposeChanged::class.java) { Sweep().run(listOf(covered("bad"), covered("worse")), check = order()) }
        assertTrue(Sweep().run(listOf(fine, covered("bad"), covered("worse")), check = order()).any { it.startsWith("worse, ") })
    }

    @Test fun aSwitchIsReadWithItsState() {
        screenReaderOn(RuntimeEnvironment.getApplication())
        val screen = Fixture("switch") { Column { Say("Report"); Row(Modifier.toggleable(value = false, role = Role.Switch) {}) { Say("Also block Tor"); Say("Tor is not told.") } } }
        assertEquals(emptyList<String>(), readingProblems(screen, listOf("Report", "Also block Tor · Tor is not told. · Off")))
        assertTrue(readingProblems(screen, listOf("Also block Tor · Tor is not told. · On")).first().endsWith("is not read"))
    }

    @Test fun whatTheListDoesNotKnowIsFound() {
        screenReaderOn(RuntimeEnvironment.getApplication())
        val screen = Fixture("bad") { Column { Say("general"); Say("Mira · agreed", Modifier.semantics(mergeDescendants = true) { customActions = listOf("Reply", "Copy text").map { CustomAccessibilityAction(it) { true } } }) } }
        assertTrue(readingProblems(screen, listOf("Mira · agreed")).first().endsWith("\"general\" is read, and the list does not have it"))
        fun offered(vararg names: String) = Sweep().run(listOf(screen), check = readInOrder({ mapOf("Mira · agreed" to names.toList()) }) { listOf("general", "Mira · agreed") })
        assertEquals(emptyList<String>(), offered("Reply", "Copy text"))
        for (wrong in listOf(offered(), offered("Reply"), offered("Copy text", "Reply"), offered("Reply", "Copy text", "Edit"))) assertTrue("$wrong", wrong.first().contains("offers [Reply, Copy text]"))
    }

    /** Nobody would hear of what such a page says. */
    @Test fun aPageWithoutAnOrderIsAtFault() {
        screenReaderOn(RuntimeEnvironment.getApplication())
        val found = Sweep().run(listOf(Fixture("new") { Say("one") }), check = readInOrder { null })
        assertTrue("$found", found.isNotEmpty() && found.all { it.endsWith("the list has no order for it") })
    }

    /** A list that stops too early is wrong as well: what a page says beyond it is found, also where only scrolling gets there. */
    @Test fun aPageSaysNoMoreThanItsList() {
        screenReaderOn(RuntimeEnvironment.getApplication())
        fun problems(vararg wanted: String) = readingProblems(Fixture("bad") { Column(Modifier.verticalScroll(rememberScrollState())) { Say("one"); Say("two", Modifier.height(2000.dp)); Say("three"); Say("four") } }, wanted.toList())
        assertEquals(emptyList<String>(), problems("one", "two", "three", "four"))
        assertTrue(problems("one", "two").first().endsWith("\"three\" is read, and the list does not have it"))
        assertTrue(problems("one", "two", "three").first().endsWith("\"four\" is read, and the list does not have it"))
        assertTrue(problems("two", "three", "four").first().endsWith("\"one\" is read, and the list does not have it"))
    }

    @Test fun aTextThatIsReadTwiceIsWantedTwice() {
        screenReaderOn(RuntimeEnvironment.getApplication())
        fun problems(vararg rows: String) = readingProblems(Fixture("bad") { Column { rows.forEach { Say(it) } } }, listOf("general", "loot", "general"))
        assertEquals(emptyList<String>(), problems("general", "loot", "general"))
        assertTrue(problems("general", "loot").first().endsWith("\"general\" is read too early"))
        assertTrue(problems("general", "general", "loot").first().endsWith("\"general\" is read too early"))
    }

    @Test fun aConversationThatOpensAtItsEndIsReadFromItsStart() {
        screenReaderOn(RuntimeEnvironment.getApplication())
        val said = (0 until 60).map { "message $it" }
        val opened = listOf<@Composable () -> Unit>(
            { LazyColumn(state = rememberLazyListState(initialFirstVisibleItemIndex = 59)) { items(60) { Say("message $it") } } },
            { LazyColumn(reverseLayout = true) { items(60) { Say("message ${59 - it}") } } },
            { Column(Modifier.verticalScroll(rememberScrollState(100_000))) { repeat(60) { Say("message $it") } } },
        )
        for (screen in opened) {
            assertEquals(emptyList<String>(), readingProblems(Fixture("talk", screen = screen), said))
            assertTrue(readingProblems(Fixture("talk", screen = screen), said + "message 0").first().endsWith("\"message 0\" is read too early"))
        }
        finds("\"$LONG\" is cut", noTextIsCut) { LazyColumn(reverseLayout = true) { items(60) { Say("message $it") }; item { DillaText(LONG, Type.row, maxLines = 1) } } }
    }

    @Test fun everyScrollingAreaInFrontIsWalked() {
        val cut: @Composable () -> Unit = { DillaText(LONG, Type.row, maxLines = 1) }
        @Composable fun Area(modifier: Modifier, last: @Composable () -> Unit) = LazyColumn(modifier.height(200.dp)) { items(40) { Say("row $it") }; item { last() } }
        finds("\"$LONG\" is cut", noTextIsCut) { Column { Area(Modifier) { Say("end") }; Area(Modifier, cut) } }
        finds("\"$LONG\" is cut", noTextIsCut) { LazyColumn { items(40) { Say("row $it") }; item { Area(Modifier, cut) } } }
        finds("a control has no name", everyControlIsNamed) { LazyRow { items(20) { Say("tab $it ") }; item { Box(Modifier.size(48.dp).clickable {}) } } }
        // What lies behind a sheet cannot be scrolled.
        val seen = mutableSetOf<String>()
        val sheet = Fixture("sheet") {
            LazyColumn { items(90) { Say("behind $it") } }
            Box(Modifier.fillMaxSize().pointerInput(Unit) {}) { LazyColumn { items(90) { Say("sheet $it") } } }
        }
        Sweep().run(listOf(sheet), check = Check { shown -> seen += shown.parts.mapNotNull { node -> node.config.getOrNull(SemanticsProperties.Text)?.joinToString() }; emptyList() })
        assertTrue("sheet 89" in seen)
        assertTrue("behind 89" !in seen)
    }

    @Test fun anIdThatCrashesOrDoesNotDrawIsNamedAndTheRestIsSwept() {
        val drawn = mutableSetOf<String>()
        val fixtures = listOf(
            Fixture("first") { Say("first") },
            Fixture("broken") { check(false) { "no such person" } },
            Fixture("blank") { Box(Modifier.size(100.dp)) },
            // Drawn, but a screen reader finds nothing to stop at.
            Fixture("mute") { Say("mute", Modifier.clearAndSetSemantics {}) },
            Fixture("last") { Say("last") },
        )
        val found = Sweep().run(fixtures, listOf(1f), listOf(Sweep.Phone.Small), Check { shown -> drawn += shown.stops.flatMap { it.config.getOrNull(SemanticsProperties.Text).orEmpty() }.map { it.text }; emptyList() })
        assertEquals(
            listOf("broken, 360 x 640, text 1.0: it crashes: no such person", "blank, 360 x 640, text 1.0: nothing is on the screen", "mute, 360 x 640, text 1.0: nothing is on the screen"),
            found,
        )
        assertEquals(setOf("first", "last"), drawn)
    }

    @Test fun anUpdateOfComposeThatBreaksTheSweepSaysSo() {
        for (gone in listOf<() -> Any?>({ Class.forName("androidx.compose.ui.node.NoSuchThing") }, { Modifier.Node::class.java.methods.single { it.name == "noSuchThing" } }, { Modifier.Node::class.java.getMethod("noSuchThing") })) {
            val said = assertThrows(ComposeChanged::class.java) { insideCompose("where a tap lands", "HitTestResult", gone) }.message.orEmpty()
            for (part in listOf("where a tap lands", "HitTestResult", "No screen is wrong", "change them in Sweep.kt")) assertTrue(said, part in said)
        }
        // It is no crash of one id: the sweep stops with that sentence.
        val screens = listOf(Fixture("one") { Say("one") }, Fixture("two") { Say("two") })
        assertThrows(ComposeChanged::class.java) { Sweep().run(screens, check = Check { throw ComposeChanged("where a tap lands", "HitTestResult") }) }
    }

    @Test fun aFamilyThatDoesNotExistFails() {
        assertEquals(listOf(Family.Join), familiesToSweep("join"))
        assertEquals("a family without fixtures is no finding until it is asked for", Family.entries.filter { it.built.fixtures.isNotEmpty() }, familiesToSweep(""))
        assertThrows(IllegalArgumentException::class.java) { familiesToSweep("jion") }
    }

    @Test fun bothPhonesAreSweptWithTheUsualAndTheLargestText() {
        val seen = mutableSetOf<Pair<Float, Float>>()
        Sweep().run(listOf(Fixture("one") { Say("one"); val factor = Dilla.look.textFactor; val width = LocalConfiguration.current.screenWidthDp; SideEffect { seen += width.toFloat() to factor } }), check = nothingToFind)
        assertEquals(setOf(360f to 1f, 360f to 2f, 412f to 1f, 412f to 2f), seen)
    }

    @Test fun aFixtureOnItsSideGetsAWidePhone() {
        val wide = mutableListOf<Float>()
        Sweep().run(listOf(Fixture("wide", sideways = true) { Say("wide") }), listOf(1f), check = Check { shown -> wide += shown.parts.first().let { it.size.width / it.layoutInfo.density.density }; emptyList() })
        assertEquals(listOf(640f, 915f), wide)
    }

    private fun finds(what: String, check: Check, screen: @Composable () -> Unit) {
        val found = Sweep().run(listOf(Fixture("bad", screen = screen)), listOf(Sweep.LARGEST), check = check)
        assertTrue("wanted \"$what\" on the small phone, found $found", found.any { it.startsWith("bad, 360 x 640") && what in it })
    }
    private fun passes(check: Check, screen: @Composable () -> Unit) =
        assertEquals(emptyList<String>(), Sweep().run(listOf(Fixture("good", screen = screen)), check = check))

    private val nothingToFind = Check { emptyList() }
    private fun readingProblems(fixture: Fixture, wanted: List<String>) = Sweep().run(listOf(fixture), check = readInOrder { wanted })

    /** A sheet over a page. It closes when a finger pulls it down once its list is at the start. */
    @Composable private fun Sheet(content: @Composable () -> Unit) {
        var isOpen by remember { mutableStateOf(true) }
        val pull = remember {
            object : NestedScrollConnection {
                override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource): Offset {
                    if (available.y > 1f) isOpen = false
                    return available
                }
            }
        }
        if (isOpen) Box(Modifier.fillMaxSize().background(Colors.surface).pointerInput(Unit) {}.nestedScroll(pull)) { content() }
    }
    @Composable private fun Say(text: String, modifier: Modifier = Modifier) = DillaText(text, Type.row, modifier)
    @Composable private fun Button(name: String, size: Dp) = Box(Modifier.size(size).clickable {}.semantics { contentDescription = name }.background(Colors.accent))

    private companion object { const val LONG = "screenshots-and-clips-from-saturday-and-from-every-other-day-of-the-week" }
}
