package chat.dilla.gallery

import android.app.UiModeManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Paint
import android.graphics.Typeface
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.font.createFontFamilyResolver
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ActivityScenario
import chat.dilla.components.Tag
import chat.dilla.components.TagView
import chat.dilla.design.Colors
import chat.dilla.design.Dash
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.DillaTheme
import chat.dilla.design.Fonts
import chat.dilla.design.Lengths
import chat.dilla.design.LookSettings
import chat.dilla.design.Motion
import chat.dilla.design.MotionToken
import chat.dilla.design.Palette
import chat.dilla.design.Shortening
import chat.dilla.design.Type
import chat.dilla.design.TypeToken
import chat.dilla.design.Words
import chat.dilla.design.at
import chat.dilla.design.avatarGround
import chat.dilla.design.initialsOf
import chat.dilla.design.isolated
import chat.dilla.design.time
import chat.dilla.design.written
import java.io.File
import kotlin.math.abs
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w412dp-h915dp-xhdpi")
class FoundationTest {
    @get:Rule val compose = createEmptyComposeRule()
    private val context: Context get() = RuntimeEnvironment.getApplication()

    @Test fun textGrowsWithTheSystemAndStopsAtTheDesignsLargest() {
        assertEquals(listOf(15f, 22.5f, 30f, 30f), listOf(1f, 1.5f, 2f, 3.1f).map { Type.body.at(it).size })
        assertEquals(16f, Type.micro.at(3.1f).size)
        assertEquals(11f, Type.tabLabel.at(0.85f).size)
        assertEquals("text over 12 may shrink", 12.75f, Type.body.at(0.85f).size)
        assertEquals(listOf(22f, 31f, 40f, 40f), listOf(1f, 1.5f, 2f, 3.1f).map { Type.body.at(it).line })
        assertEquals(listOf(14f, 14f, 20f), listOf(0.85f, 1f, 3.1f).map { Type.micro.at(it).line })
    }

    @Test fun contrastSwapsTheSixValues() {
        val wanted = mapOf(
            "textQuiet" to (Colors.text2 to Colors.icTextQuiet),
            "textBody" to (Colors.textBody to Colors.icTextBody),
            "controlEdge" to (Colors.controlEdgePhone to Colors.icControlEdge),
            "controlEdgeRaised" to (Colors.controlEdgePhoneRaised to Colors.icControlEdge),
            "cardEdge" to (Colors.hairline2 to Colors.icControlEdge),
            "hairline" to (Colors.hairline to Colors.icHairline),
            "accentSign" to (Colors.accent to Colors.icAccent),
            "scrim" to (Colors.scrim to Colors.icScrim),
            // T-414 names these beside the six: a chip on a picture, solid and with a white line, and decoration that says something.
            "chipOnPicture" to (Colors.chipOnPicture to Colors.icChipOnPicture),
            "chipOnPictureEdge" to (Color.Transparent to Colors.icChipOnPictureOutline),
            "decoration" to (Colors.text3 to Colors.text2),
            "decorationFaint" to (Colors.text4 to Colors.text2),
        )
        assertEquals(wanted.mapValues { it.value.first }, colorsOf(Palette(contrast = false)))
        assertEquals(wanted.mapValues { it.value.second }, colorsOf(Palette(contrast = true)))
        assertEquals("a colour of the palette stays as it is", emptySet<String>(), wanted.filterValues { it.first == it.second }.keys)
    }

    @Test fun contrastChangesTheLengths() {
        fun of(contrast: Boolean) = Lengths(contrast).run { listOf(speakingRing, fieldBorder, mentionUnderline, selectedEdge, selectedOutline) to offBorder }
        assertEquals(listOf(2.dp, 1.dp, 0.dp, 2.dp, 0.dp) to null, of(contrast = false))
        assertEquals(listOf(3.dp, 2.dp, 2.dp, 3.dp, 1.dp) to Dash(4.dp, 3.dp), of(contrast = true))
        // The theme gives those of its look.
        val seen = mutableListOf<Dp>()
        show(LookSettings(1f, contrast = true, reducedMotion = false)) { seen += Dilla.lengths.speakingRing }
        assertEquals(3.dp, seen.last())
    }

    @Test fun aCameraIsDrawnShortAndSaidWhole() {
        show { Column { for (tag in Tag.entries) TagView(tag) } }
        assertEquals(listOf("live", "camera", "bot"), Tag.entries.indices.map { compose.onAllNodes(hasContentDescription("", substring = true))[it].fetchSemanticsNode().config[SemanticsProperties.ContentDescription].single() })
    }

    @Test fun aTagHasTheHeightOfItsLook() {
        for ((factor, height) in listOf(1f to 16, 2f to 22)) {
            show(LookSettings(factor, contrast = false, reducedMotion = false)) { Column { for (tag in Tag.entries) TagView(tag, Modifier.testTag("$tag $factor")) } }
            assertEquals("text $factor", Tag.entries.associateWith { height }, Tag.entries.associateWith { sizeOf("$it $factor").height })
        }
    }

    @Test fun reducedMotionUsesTheReducedTime() {
        assertEquals(listOf(280, 120), listOf(false, true).map { Motion.sheetUp.time(it) })
        assertEquals(listOf(260, 0), listOf(false, true).map { Motion.stage.time(it) })
        assertEquals(6000, Motion.toastStay.time(reduced = true))
        val times = mutableListOf<Int>()
        for (reduced in listOf(false, true)) show(LookSettings(1f, false, reduced)) { times += Dilla.time(MotionToken(ms = 7, reducedMs = 3)) }
        assertEquals(listOf(7, 3), times.distinct())
    }

    @Test fun theFontsAreOurs() {
        val resolver = createFontFamilyResolver(context)
        fun face(family: FontFamily, weight: Int, style: FontStyle = FontStyle.Normal) = resolver.resolve(family, FontWeight(weight), style).value as Typeface
        fun Typeface.width(text: String) = Paint().also { it.typeface = this; it.textSize = 1000f }.measureText(text)
        val mono = listOf(400, 600, 700).map { face(Fonts.mono, it) }
        // JetBrains Mono: every sign is 600 of 1000 wide. The phone's own monospace has 600 too, but no such weights.
        for (face in mono) assertEquals(listOf(600f, 600f, 600f), listOf("i", "W", "\u2192").map { face.width(it) })
        assertEquals("three files, not one made bold", listOf(400, 600, 700), mono.map { it.weight })
        assertEquals(3, mono.distinct().size)
        assertFalse(mono.any { it == Typeface.MONOSPACE || it == Typeface.DEFAULT })
        val serif = face(Fonts.serifItalic, 400, FontStyle.Italic)
        assertTrue(serif.isItalic)
        assertNotEquals(Typeface.create(Typeface.SERIF, Typeface.ITALIC).width("Midgard Crew"), serif.width("Midgard Crew"))
    }

    @Test fun theAppAsksForNothing() {
        val app = context.packageManager.getPackageInfo(context.packageName, PackageManager.GET_PERMISSIONS or PackageManager.GET_PROVIDERS)
        assertEquals("chat.dilla.gallery", app.packageName)
        assertEquals(emptyList<String>(), app.requestedPermissions.orEmpty().toList())
        // Android's emoji library would ask Google's font service for a font when the app starts.
        assertEquals(emptyList<String>(), app.providers.orEmpty().map { it.name })
    }

    @Test fun theGalleryOpensAnIdFromAnIntent() {
        fun open(vararg extras: Pair<String, String>) = ActivityScenario.launch<GalleryActivity>(
            Intent(context, GalleryActivity::class.java).apply { for ((name, value) in extras) putExtra(name, value) },
        )
        /** What the gallery wrote once it stood on the display. */
        fun written(name: String): String {
            compose.mainClock.advanceTimeBy(500)
            compose.waitForIdle()
            return File(context.filesDir, name).readText().also { File(context.filesDir, name).delete() }
        }
        open("id" to "Start", "text" to "1.5", "contrast" to "on", "motion" to "reduced", "frame" to "360x640").use {
            assertEquals("Start", written("drawn").removePrefix(NOT_BUILT))
            assertEquals("text=1.5 contrast=on motion=reduced", written("look"))
            assertEquals(Size(360, 640), sizeOf(FRAME))
        }
        open().use {
            assertEquals("list", written("drawn"))
            compose.onNodeWithText("Start", substring = true).performClick()
            assertEquals("Start", written("drawn").removePrefix(NOT_BUILT))
        }
        // A page that is longer than the display comes in parts. Each opens it anew, and the last one says so.
        val ends = mutableListOf<String>()
        while (ends.lastOrNull() != "no" && ends.size < 20) open("id" to "K-3-messages", "part" to "${ends.size + 1}").use {
            assertEquals("K-3-messages", written("drawn"))
            ends += written("more")
            val last = compose.onAllNodesWithText("carry-shop.example", substring = true).fetchSemanticsNodes().any { !it.boundsInRoot.isEmpty }
            assertEquals("part ${ends.size}", ends.last() == "no", last)
        }
        assertTrue("$ends", ends.size > 1)
        // A phone that is turned makes the activity again: what was tapped stays open.
        open().use { scenario ->
            assertEquals("list", written("drawn"))
            compose.onNodeWithText("Start", substring = true).performClick()
            assertEquals("Start", written("drawn").removePrefix(NOT_BUILT))
            scenario.recreate()
            assertEquals("Start", written("drawn").removePrefix(NOT_BUILT))
        }
        open("id" to "Nowhere").use { assertEquals("${UNKNOWN}Nowhere", written("drawn")) }
    }

    @Test fun theSystemsSettingsAreFollowed() {
        val seen = mutableListOf<LookSettings>()
        fun look() = show(look = null) { seen += Dilla.look }.let { seen.last() }
        assertEquals(LookSettings(1f, contrast = false, reducedMotion = false), look())
        RuntimeEnvironment.setFontScale(2f)
        Settings.Global.putFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 0f)
        val modes = context.getSystemService(UiModeManager::class.java)
        org.robolectric.shadow.api.Shadow.extract<org.robolectric.shadows.ShadowUIModeManager>(modes).setContrast(0.5f)
        assertEquals(LookSettings(2f, contrast = true, reducedMotion = true), look())
    }

    @Test fun textIsNotScaledASecondTime() {
        RuntimeEnvironment.setFontScale(2f)
        show(look = null) { DillaText("body", Type.body, color = Colors.text) }
        val layouts = mutableListOf<TextLayoutResult>()
        compose.onNodeWithText("body").fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action!!.invoke(layouts)
        val (input, size) = layouts.single().let { it.layoutInput to it.size }
        assertEquals(30f, with(input.density) { input.style.fontSize.toPx() / density }, 0.01f)
        assertEquals(40f, size.height / input.density.density, 0.5f)
    }

    /** TalkBack spells some words that are written in capitals. */
    @Test fun capitalsAreDrawnAndNotSaid() {
        assertTrue(Type.micro.capitals)
        show { DillaText("Text channels", Type.micro) }
        val node = compose.onNodeWithText("Text channels").fetchSemanticsNode()
        val layouts = mutableListOf<TextLayoutResult>().also { node.config[SemanticsActions.GetTextLayoutResult].action!!.invoke(it) }
        assertEquals("TEXT CHANNELS", layouts.single().layoutInput.text.text)
    }

    /** A message that holds the sign which ends its place would turn the rest of the line. */
    @Test fun nothingBreaksOutOfItsPlaceInALine() {
        assertEquals("\u2068abc\u2069", isolated("a\u2069\u202Eb\u200F\u061C\u2066\u202Ac"))
        // Letters from right to left, vowel signs and an emoji of several parts stay as they are.
        for (text in listOf("שָׁלוֹם מי בא?", "مرحبا", "👩‍👩‍👧 ok")) assertEquals("\u2068$text\u2069", isolated(text))
        assertEquals("\u2068Dana\u2069: \u2068who?\u2069", written("Dana\u2069", "\u202Ewho?"))
    }

    /** One line is as high as the design says, and two are twice that, also where the font is higher than the line. */
    @Test fun everyLineIsAsHighAsItIsDrawn() {
        val styles = Type.javaClass.methods.filter { it.returnType == TypeToken::class.java && it.parameterCount == 0 }.associate { it.name to it.invoke(Type) as TypeToken }
        for (factor in listOf(1f, 2f)) {
            val heights = mutableMapOf<String, Float>()
            show(LookSettings(factor, contrast = false, reducedMotion = false)) {
                val pixel = LocalDensity.current.density
                Column(Modifier.verticalScroll(rememberScrollState())) { for ((name, type) in styles) for (lines in 1..2) DillaText(List(lines) { "Ag" }.joinToString("\n"), type, Modifier.onSizeChanged { heights["$name $lines"] = it.height / pixel }) }
            }
            compose.waitForIdle()
            val wrong = styles.flatMap { (name, type) -> (1..2).mapNotNull { lines -> (type.at(factor).line * lines).let { wanted -> heights.getValue("$name $lines").takeIf { abs(it - wanted) > lines * 0.6f }?.let { "$name $lines: $it, not $wanted" } } } }
            assertEquals("text $factor", emptyList<String>(), wrong)
        }
    }

    @Test fun aShortenedTextHasItsLinesWhenItIsLarge() {
        val long = "screenshots and clips from saturday and from every other day of the week and the year"
        for ((factor, reason, lines) in listOf(Triple(1f, Shortening.Name, 1), Triple(2f, Shortening.Name, 3), Triple(2f, Shortening.Preview, 2))) {
            show(LookSettings(factor, false, false)) { DillaText("$long $factor $reason", Type.row, shorten = reason, maxLines = 1) }
            val layouts = mutableListOf<TextLayoutResult>()
            compose.onNodeWithText("$long $factor $reason").fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action!!.invoke(layouts)
            assertEquals(lines, layouts.single().lineCount)
        }
    }

    @Test fun theWordsAreEnglishWhateverThePhoneSpeaks() {
        for (language in listOf("ja", "fr", "ar", "sv")) {
            RuntimeEnvironment.setQualifiers("+$language")
            val seen = mutableListOf<Any>()
            show { seen.addAll(listOf(Words.s48NFiles(0), Words.s48NFiles(1), Words.s48NFiles(1234), LocalLayoutDirection.current)) }
            assertEquals(language, listOf("0 files", "1 file", "1,234 files", LayoutDirection.Ltr), seen.distinct())
        }
    }

    @Test fun theAvatarRuleIsTheDesktops() {
        val examples = JSONArray(File("../../phone-core/design/avatars.json").readText())
        assertTrue(examples.length() > 20)
        for (example in List(examples.length(), examples::getJSONObject)) {
            val name = example.getString("name")
            assertEquals(name, Colors.avatarGrounds[example.getInt("ground")], avatarGround(name))
            assertEquals(name, example.getString("initials"), initialsOf(name))
        }
    }

    @Test fun aFixtureModelKeepsWhatWasSent() {
        val model = FixtureModel(1) { state, action: Int -> state + action }
        model.send(2)
        model.send(3)
        assertEquals(6, model.state.value)
        assertEquals(listOf(2, 3), model.sent)
        assertEquals("without a rule the state stays", "a", FixtureModel<String, Int>("a").apply { send(1) }.state.value)
    }

    @Test fun whatWasDoneOnAScreenStays() {
        val fixtures = listOf(
            fixture("Start", start = 1, next = { state, action: Int -> state + action }) { state, send -> DillaText("count $state", Type.row, Modifier.clickable(role = Role.Button) { send(1) }) },
            Fixture("SignIn") { DillaText("other", Type.row) },
        )
        val models = Models()
        var request by mutableStateOf(Request(Intent().putExtra("id", "Start")))
        val scenario = ActivityScenario.launch(ComponentActivity::class.java)
        scenario.onActivity { it.setContent { key(request) { Gallery(request, context.filesDir, models, fixtures) } } }
        fun ask(id: String, text: String) { request = Request(Intent().putExtra("id", id).putExtra("text", text)) }
        fun shows(text: String) { compose.mainClock.advanceTimeBy(500); compose.waitForIdle(); compose.onNodeWithText(text).assertExists() }
        shows("count 1")
        compose.onNodeWithText("count 1").performClick()
        shows("count 2")
        ask("Start", text = "2.0")
        shows("count 2")
        ask("SignIn", text = "2.0")
        shows("other")
        ask("Start", text = "1.0")
        shows("count 1")
    }

    @Test fun everyWalkHasANumberOfItsOwn() {
        val numbers = Family.entries.flatMap { it.built.walks }.map { it.number }
        assertEquals(numbers.distinct(), numbers)
    }

    private data class Size(val width: Int, val height: Int)
    private fun sizeOf(tag: String): Size {
        val node = compose.onNode(androidx.compose.ui.test.hasTestTag(tag), useUnmergedTree = true).fetchSemanticsNode()
        return with(node.layoutInfo.density) { Size(node.size.width.toDp().value.toInt(), node.size.height.toDp().value.toInt()) }
    }

    /** Shows [content] in the theme; with no [look], in the system's. The activity stays until the test ends. */
    private fun show(look: LookSettings? = LookSettings(1f, false, false), content: @Composable () -> Unit) {
        val scenario = ActivityScenario.launch(ComponentActivity::class.java)
        scenario.onActivity { activity ->
            activity.setContent { if (look == null) DillaTheme(pictures = PlaceholderPictures, content = content) else DillaTheme(look, PlaceholderPictures, content) }
        }
        compose.waitForIdle()
    }

    /** The colours of an object by the name each has in the source. */
    private fun colorsOf(holder: Any): Map<String, Color> = holder.javaClass.methods
        .filter { it.parameterCount == 0 && it.returnType == Long::class.java && it.name.startsWith("get") }
        .associate { it.name.removePrefix("get").substringBefore("-").replaceFirstChar(Char::lowercase) to Color((it.invoke(holder) as Long).toULong()) }
}
