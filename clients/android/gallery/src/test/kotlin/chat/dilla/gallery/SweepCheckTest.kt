package chat.dilla.gallery

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.absoluteOffset
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredHeight
import androidx.compose.foundation.layout.size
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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.withLink
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Shortening
import chat.dilla.design.Type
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
        finds("nothing is on the screen", somethingIsDrawn) { Box(Modifier.size(100.dp)) }
        passes(somethingIsDrawn) { Say("general") }
    }

    @Test fun aCutTextIsFound() {
        finds("\"$LONG\" is cut", noTextIsCut) { DillaText(LONG, Type.row, maxLines = 1) }
        finds("cut off by what is around it", noTextIsCut) { Box(Modifier.height(20.dp).clipToBounds()) { Say(LONG, Modifier.requiredHeight(120.dp)) } }
        finds("cut off by what is around it", noTextIsCut) { Column { repeat(60) { Say("row $it") } } }
        // Only the text that carries the tag is excused, not the one beside it or what is cut in another way.
        finds("\"$LONG\" is cut", noTextIsCut) { Column { DillaText(LONG, Type.row, shorten = Shortening.Header); DillaText(LONG, Type.row, maxLines = 1) } }
        finds("$LONG\" is cut", noTextIsCut) { BasicText("$LONG $LONG $LONG", Modifier.testTag(MAY_SHORTEN), maxLines = 1) }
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

    @Test fun aNodeBeyondTheEdgeIsFound() {
        finds("\"general\" goes from 350 to", nothingLeavesTheSides) { Box(Modifier.absoluteOffset(x = 350.dp)) { Say("general") } }
        finds("\"general\" goes from -10 to", nothingLeavesTheSides) { Box(Modifier.absoluteOffset(x = (-10).dp)) { Say("general") } }
        passes(nothingLeavesTheSides) { Row(Modifier.horizontalScroll(rememberScrollState())) { repeat(40) { Say("general ") } } }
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
        fun problems(vararg wanted: String) = Sweep().readingProblems(Fixture("bad", screen = rows), wanted.toList())
        assertEquals(emptyList<String>(), problems("Back", "loot, channel · 1 mention", "Harbour"))
        assertTrue(problems("loot, channel · 1 mention", "Back").first().endsWith("\"Back\" is read too early"))
        assertTrue(problems("Back", "loot, channel · 2 mentions").first().endsWith("\"loot, channel, 2 mentions\" is not read"))
        // One stop alone on the screen has no neighbour, and is still read.
        val alone = Fixture("alone") { Column(Modifier.verticalScroll(rememberScrollState())) { for (name in listOf("one", "two", "three")) Say(name, Modifier.height(2000.dp)) } }
        assertEquals(emptyList<String>(), Sweep().readingProblems(alone, listOf("one", "two", "three")))
        // The order is the one Compose gives Android, not the one in the source.
        val moved = Fixture("bad") { Column(Modifier.semantics { isTraversalGroup = true }) { Say("second"); Say("first", Modifier.semantics { traversalIndex = -1f }) } }
        assertEquals(emptyList<String>(), Sweep().readingProblems(moved, listOf("first", "second")))
    }

    @Test fun aSwitchIsReadWithItsState() {
        screenReaderOn(RuntimeEnvironment.getApplication())
        val screen = Fixture("switch") { Column { Say("Report"); Row(Modifier.toggleable(value = false, role = Role.Switch) {}) { Say("Also block Tor"); Say("Tor is not told.") } } }
        assertEquals(emptyList<String>(), Sweep().readingProblems(screen, listOf("Report", "Also block Tor · Tor is not told. · Off")))
        assertTrue(Sweep().readingProblems(screen, listOf("Also block Tor · Tor is not told. · On")).first().endsWith("is not read"))
    }

    @Test fun aTextThatIsReadTwiceIsWantedTwice() {
        screenReaderOn(RuntimeEnvironment.getApplication())
        fun problems(vararg rows: String) = Sweep().readingProblems(Fixture("bad") { Column { rows.forEach { Say(it) } } }, listOf("general", "loot", "general"))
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
            assertEquals(emptyList<String>(), Sweep().readingProblems(Fixture("talk", screen = screen), said))
            assertTrue(Sweep().readingProblems(Fixture("talk", screen = screen), said + "message 0").first().endsWith("\"message 0\" is read too early"))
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
        Sweep().run(listOf(sheet)) { shown -> seen += shown.parts.mapNotNull { node -> node.config.getOrNull(SemanticsProperties.Text)?.joinToString() }; emptyList() }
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
        val found = Sweep().run(fixtures, listOf(1f), listOf(Sweep.Phone.Small)) { shown -> drawn += shown.stops.flatMap { it.config.getOrNull(SemanticsProperties.Text).orEmpty() }.map { it.text }; emptyList() }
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
        assertThrows(ComposeChanged::class.java) { Sweep().run(screens) { throw ComposeChanged("where a tap lands", "HitTestResult") } }
    }

    @Test fun aFamilyThatDoesNotExistFails() {
        assertEquals(listOf(Family.Join), familiesToSweep("join"))
        assertEquals("a family without fixtures is no finding until it is asked for", Family.entries.filter { it.built.fixtures.isNotEmpty() }, familiesToSweep(""))
        assertThrows(IllegalArgumentException::class.java) { familiesToSweep("jion") }
    }

    @Test fun bothPhonesAreSweptWithTheUsualAndTheLargestText() {
        val seen = mutableSetOf<Pair<Float, Float>>()
        Sweep().run(listOf(Fixture("one") { Say("one"); val factor = Dilla.look.textFactor; val width = LocalConfiguration.current.screenWidthDp; SideEffect { seen += width.toFloat() to factor } }), check = somethingIsDrawn)
        assertEquals(setOf(360f to 1f, 360f to 2f, 412f to 1f, 412f to 2f), seen)
    }

    @Test fun aFixtureOnItsSideGetsAWidePhone() {
        val wide = mutableListOf<Float>()
        Sweep().run(listOf(Fixture("wide", sideways = true) { Say("wide") }), listOf(1f)) { shown -> wide += shown.parts.first().let { it.size.width / it.layoutInfo.density.density }; emptyList() }
        assertEquals(listOf(640f, 915f), wide)
    }

    private fun finds(what: String, check: Check, screen: @Composable () -> Unit) {
        val found = Sweep().run(listOf(Fixture("bad", screen = screen)), listOf(Sweep.LARGEST), check = check)
        assertTrue("wanted \"$what\" on the small phone, found $found", found.any { it.startsWith("bad, 360 x 640") && what in it })
    }
    private fun passes(check: Check, screen: @Composable () -> Unit) =
        assertEquals(emptyList<String>(), Sweep().run(listOf(Fixture("good", screen = screen)), check = check))

    @Composable private fun Say(text: String, modifier: Modifier = Modifier) = DillaText(text, Type.row, modifier)
    @Composable private fun Button(name: String, size: Dp) = Box(Modifier.size(size).clickable {}.semantics { contentDescription = name }.background(Colors.accent))

    private companion object { const val LONG = "screenshots-and-clips-from-saturday-and-from-every-other-day-of-the-week" }
}
