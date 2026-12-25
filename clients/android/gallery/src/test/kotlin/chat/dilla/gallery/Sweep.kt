package chat.dilla.gallery

import android.accessibilityservice.AccessibilityServiceInfo
import android.content.Context
import android.os.Bundle
import android.view.accessibility.AccessibilityManager
import android.view.accessibility.AccessibilityNodeInfo
import android.view.accessibility.AccessibilityNodeProvider
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.input.pointer.PointerType
import androidx.compose.ui.layout.LayoutInfo
import androidx.compose.ui.platform.ViewRootForTest
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.SemanticsPropertyKey
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.runEmptyComposeUiTest
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.toSize
import androidx.test.core.app.ActivityScenario
import chat.dilla.design.DillaTheme
import chat.dilla.design.LookSettings
import chat.dilla.design.Sizes
import kotlin.math.roundToInt
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf

/** The families of a sweep: the one that is asked for, or with "" each one that has fixtures. */
fun familiesToSweep(name: String): List<Family> =
    if (name.isEmpty()) Family.entries.filter { it.built.fixtures.isNotEmpty() }
    else listOf(requireNotNull(Family.entries.firstOrNull { it.id == name }) { "there is no family $name, only ${Family.entries.joinToString { it.id }}" })

/** What is on the display: every part, and those of them where a screen reader stops: there a control and what it holds are one. */
class Shown(val parts: List<SemanticsNode>, val stops: List<SemanticsNode>, private val scrolling: Scrolling) {
    /** A finding about a part of a list counts only if the part is never [fine], wherever the list stands. */
    fun orElsewhere(node: SemanticsNode, finding: String?): String? {
        if (SCROLLS.none { node.isIn(it) }) return finding
        val seen = node.boundsInRoot.let { it.width * it.height }
        // Of several places, the one where most of it is in sight says best what is wrong.
        if (finding == null) scrolling.fine += node.id else if (seen >= (scrolling.wrong[node.id]?.first ?: 0f)) scrolling.wrong[node.id] = seen to finding
        return null
    }
}
class Scrolling { val fine = mutableSetOf<Int>(); val wrong = mutableMapOf<Int, Pair<Float, String>>() }

/** What is wrong with what is shown; nothing when all is well. */
typealias Check = (Shown) -> List<String>

/** Opens fixtures one after the other in each size and text size, and gives what a check finds, with the id in front. */
@OptIn(ExperimentalTestApi::class)
class Sweep {
    enum class Phone(val narrow: Int, val long: Int) { Small(360, 640), Usual(412, 915) }
    private class Visit(val fixture: Fixture, val factor: Float, val name: String)

    fun run(fixtures: List<Fixture>, textSizes: List<Float> = listOf(1f, LARGEST), phones: List<Phone> = Phone.entries, check: Check): List<String> = buildList {
        for (phone in phones) for ((sideways, turned) in fixtures.groupBy { it.sideways }) {
            val (width, height) = if (sideways) phone.long to phone.narrow else phone.narrow to phone.long
            RuntimeEnvironment.setQualifiers("w${width}dp-h${height}dp-${if (sideways) "land" else "port"}-xhdpi")
            var left = turned.flatMap { fixture -> textSizes.map { Visit(fixture, it, "${fixture.id}, $width x $height, text $it") } }
            while (left.isNotEmpty()) left = visit(left, check)
        }
    }

    /** Goes through [visits] and gives those that are left when one of them crashed: Compose draws nothing more after that. */
    private fun MutableList<String>.visit(visits: List<Visit>, check: Check): List<Visit> {
        var current by mutableStateOf<Visit?>(null)
        try {
            runEmptyComposeUiTest {
                ActivityScenario.launch(ComponentActivity::class.java).use { scenario ->
                    scenario.onActivity { activity -> activity.setContent { current?.let { key(it) { Opened(it) } } } }
                    for (visit in visits) {
                        current = visit
                        everyPart(check).forEach { add("${visit.name}: $it") }
                    }
                }
            }
        } catch (changed: ComposeChanged) {
            throw changed
        } catch (crash: Throwable) {
            val broken = current ?: throw crash
            add("${broken.name}: it crashes: ${crash.message ?: crash}")
            return visits.drop(visits.indexOf(broken) + 1)
        }
        return emptyList()
    }

    @Composable
    private fun Opened(visit: Visit) = DillaTheme(LookSettings(visit.factor, contrast = false, reducedMotion = false), PlaceholderPictures) {
        CompositionLocalProvider(LocalModels provides remember { Models().of(visit.fixture.id) }) { Box(Modifier.fillMaxSize()) { visit.fixture.screen() } }
    }

    /** What is wrong with the order in which a fixture is read, in each size. */
    fun readingProblems(fixture: Fixture, wanted: List<String>): List<String> = buildList {
        for (phone in Phone.entries) {
            val reading = Reading()
            addAll(run(listOf(fixture), listOf(1f), listOf(phone), reading.collect))
            reading.problems(wanted).forEach { add("${fixture.id}, ${phone.narrow} x ${phone.long}: $it") }
        }
    }

    /**
     * A check of what is on the display and of what comes there when each area that scrolls, also one inside another, goes from its
     * start to its end. A conversation opens at its end, so every area first goes to its start.
     */
    private fun ComposeUiTest.everyPart(check: Check): Set<String> {
        val scrolling = Scrolling()
        val found = mutableSetOf<String>()
        val walked = mutableSetOf<Int>()
        fun next() = shown(scrolling).areas.firstOrNull { it.id !in walked }?.also { walked += it.id }
        fun walk(look: () -> Unit, forward: Boolean) {
            look()
            while (true) {
                val area = next() ?: return
                var steps = 0
                while (move(area, forward)) {
                    if (++steps > MOST_STEPS) { found += "a list has no end after $MOST_STEPS steps"; break }
                    walk(look, forward)
                }
            }
        }
        walk({}, forward = false)
        walked.clear()
        walk({
            val shown = shown(scrolling)
            // Without this a check that finds nothing to look at would pass.
            found += somethingIsDrawn(shown)
            found += check(shown)
        }, forward = true)
        return found + scrolling.wrong.filterKeys { it !in scrolling.fine }.values.map { it.second }
    }

    /** Whether there was something left to scroll. */
    private fun ComposeUiTest.move(area: SemanticsNode, forward: Boolean): Boolean {
        val across = SemanticsProperties.HorizontalScrollAxisRange in area.config
        val range = area.config[if (across) SemanticsProperties.HorizontalScrollAxisRange else SemanticsProperties.VerticalScrollAxisRange]
        // A list that is built from its lower end is walked the other way round. That is all right: [Reading] puts each place where it belongs.
        val step = (if (across) area.size.width else area.size.height) * if (forward) STEP else -STEP
        val before = range.value()
        runOnUiThread { area.config[SemanticsActions.ScrollBy].action?.invoke(if (across) step else 0f, if (across) 0f else step) }
        waitForIdle()
        return range.value() != before
    }

    private fun ComposeUiTest.shown(scrolling: Scrolling): Shown {
        waitForIdle()
        fun nodes(whole: Boolean) = onAllNodes(isRoot(), useUnmergedTree = whole).fetchSemanticsNodes().flatMap { it.withAllBelow() }
        val parts = nodes(whole = true).filter { it.layoutInfo.isPlaced }
        val stops = nodes(whole = false).map { it.id }.toSet()
        return Shown(parts, parts.filter { it.id in stops && !it.isHidden }, scrolling)
    }

    companion object {
        /** From here on no text grows: the largest size of every style is at most twice its size. */
        const val LARGEST = 2f
        private const val MOST_STEPS = 200
        private const val STEP = 0.8f
    }
}

private fun SemanticsNode.withAllBelow(): List<SemanticsNode> = listOf(this) + children.flatMap { it.withAllBelow() }
private fun SemanticsNode.above(): Sequence<SemanticsNode> = generateSequence(parent) { it.parent }
private fun SemanticsNode.top(): SemanticsNode = above().lastOrNull() ?: this
private fun SemanticsNode.isIn(scroll: SemanticsPropertyKey<*>) = above().any { scroll in it.config }

private val SCROLLS = listOf(SemanticsProperties.VerticalScrollAxisRange, SemanticsProperties.HorizontalScrollAxisRange)
/** What scrolls and can be reached: what lies behind a sheet stays as it is. */
private val Shown.areas: List<SemanticsNode>
    get() = parts.filter { area -> SemanticsActions.ScrollBy in area.config && SCROLLS.any { it in area.config } && area.points().any { at -> area.met(Met.Finger, at).any { it.semanticsId == area.id } } }

/** The whole place of a part, also where it is cut off. */
private val SemanticsNode.place: Rect get() = Rect(positionInRoot, size.toSize())
private val SemanticsNode.inDp: Float get() = layoutInfo.density.density

/** Whether an edge above, or the end of the screen, cuts [whole] to [seen]. What can be scrolled into view is not cut. */
private fun SemanticsNode.isCut(whole: Rect, seen: Rect): Boolean {
    val visible = seen.intersect(top().place)
    val scrollsAcross = isIn(SemanticsProperties.HorizontalScrollAxisRange)
    val scrollsDown = isIn(SemanticsProperties.VerticalScrollAxisRange)
    // Of a part that is out of sight altogether nobody knows in which direction.
    if (visible.isEmpty) return !scrollsAcross && !scrollsDown
    return visible.width < whole.width - ROUNDING && !scrollsAcross || visible.height < whole.height - ROUNDING && !scrollsDown
}

private val SemanticsNode.isHidden: Boolean get() = SemanticsProperties.HideFromAccessibility in config

/** What a screen reader says at a stop, part by part, without what the system adds ("button"). [typed]: also what stands in a field. */
private fun SemanticsNode.speech(typed: Boolean = true, whole: Boolean = config.isMergingSemanticsOfDescendants): List<String> {
    if (isHidden) return emptyList()
    val name = config.getOrNull(SemanticsProperties.ContentDescription)
    val own = name ?: config.getOrNull(SemanticsProperties.Text)?.map { it.text } ?: listOfNotNull(config.getOrNull(SemanticsProperties.EditableText)?.text?.takeIf { typed })
    // A name given to the whole replaces what its parts would say. A control inside is a stop of its own.
    val below = if (whole && name == null) children.filterNot { it.config.isMergingSemanticsOfDescendants }.flatMap { it.speech(typed, whole = true) } else emptyList()
    // The state of a switch is the one that the list of the design writes down.
    val state = config.getOrNull(SemanticsProperties.StateDescription)
        ?: config.getOrNull(SemanticsProperties.ToggleableState)?.takeIf { config.getOrNull(SemanticsProperties.Role) == Role.Switch }?.name
    return (own + below + listOfNotNull(state)).filter { it.isNotBlank() }
}

private val CONTROLS = listOf(SemanticsActions.OnClick, SemanticsActions.OnLongClick, SemanticsActions.SetText, SemanticsActions.SetProgress)
/** What can be tapped, typed in or moved. A link inside a text is as high as its line: no size is asked of it. */
private val Shown.controls: List<SemanticsNode> get() = parts.filter { node -> CONTROLS.any { it in node.config } && !node.isHidden && node.config.none { it.key.name == "LinkTestMarker" } }
/** How a control is called in a finding. */
private val SemanticsNode.called: String get() = speech().joinToString().ifEmpty { "a control without a name" }.let { "\"$it\"" }

val somethingIsDrawn: Check = { shown -> if (shown.stops.any { it.speech().isNotEmpty() }) emptyList() else listOf("nothing is on the screen") }

/** Text is whole, or ends in an ellipsis where its component says that it may ([MAY_SHORTEN]). What a field holds scrolls. */
val noTextIsCut: Check = { shown ->
    shown.parts.filter { SemanticsActions.GetTextLayoutResult in it.config && SemanticsActions.SetText !in it.config }.mapNotNull { node ->
        val layout = mutableListOf<TextLayoutResult>().also { node.config[SemanticsActions.GetTextLayoutResult].action?.invoke(it) }.firstOrNull()
        val text = node.config.getOrNull(SemanticsProperties.Text)?.joinToString { it.text }
        when {
            layout == null || text.isNullOrBlank() -> null
            node.isCut(node.place, node.boundsInRoot) -> "\"$text\" is cut off by what is around it"
            !layout.isTooLong -> null
            node.config.getOrNull(SemanticsProperties.TestTag) != MAY_SHORTEN || layout.layoutInput.overflow != TextOverflow.Ellipsis -> "\"$text\" is cut"
            else -> null
        }
    }
}

/** `hasVisualOverflow` says yes to any text that is narrower than its place could be, so this asks the lines. */
private val TextLayoutResult.isTooLong: Boolean
    get() = multiParagraph.didExceedMaxLines || size.height < multiParagraph.height - ROUNDING ||
        (0 until lineCount).any { getLineRight(it) - getLineLeft(it) > size.width + ROUNDING }

/** Who meets something at a point: a finger, or the finger of someone who uses a screen reader. */
private enum class Met(val question: String) { Finger("hitTest-"), Reader("hitTestSemantics-") }

/**
 * The parts at a point of the screen, from the root to the innermost, as Compose finds them: with what covers and cuts them, and with
 * the room it adds around what is small. Its own answer is internal, hence by name.
 */
private fun SemanticsNode.met(who: Met, at: Offset): List<LayoutInfo> = insideCompose("where a tap lands", "LayoutNode.hitTest, HitTestResult and Modifier.Node.coordinator") {
    val root = top().layoutInfo
    val found = Class.forName("androidx.compose.ui.node.HitTestResult").getConstructor().newInstance() as List<*>
    root.javaClass.methods.single { it.name.startsWith(who.question) && "default" !in it.name }.invoke(root, at.packedValue, found, PointerType.Touch.hashCode(), true)
    found.map { part -> coordinator.invoke(part).let { it.javaClass.getMethod("getLayoutNode").invoke(it) as LayoutInfo } }
}
private val coordinator by lazy { Modifier.Node::class.java.methods.single { it.name.startsWith("getCoordinator") } }

/** Compose has changed under the sweep. Not a finding about a screen: the whole sweep stops. */
class ComposeChanged(what: String, names: String, cause: Throwable? = null) : AssertionError(
    "Compose no longer tells the sweep $what. No screen is wrong: the sweep asks for $names inside the library, and an update has " +
        "most likely renamed or moved them. Find their new names in the sources of the new androidx.compose.ui and change them in Sweep.kt, " +
        "or go back to the Compose version before. Do not drop the check: nothing public tells this.",
    cause,
)
/** Runs [ask], which reaches by name into what Compose keeps to itself. */
fun <T> insideCompose(what: String, names: String, ask: () -> T): T = try {
    ask()
} catch (gone: Exception) {
    throw ComposeChanged(what, names, gone)
}
private fun LayoutInfo.isIn(ids: Set<Int>): Int? = generateSequence(this) { it.parentInfo }.firstOrNull { it.semanticsId in ids }?.semanticsId

/** The middle, then points all over it, none at the edge. */
private fun SemanticsNode.points(): List<Offset> = listOf(0.5f, 0.1f, 0.3f, 0.7f, 0.9f).let { parts -> parts.flatMap { y -> parts.map { x -> Offset(place.left + place.width * x, place.top + place.height * y) } } }

/** A tap works on [Sizes.touchTarget] in both directions, on the control or around it, and nothing that a screen reader stops at lies over it. */
val everyTargetIsLarge: Check = { shown ->
    val controls = shown.controls.associateBy { it.id }
    val stops = shown.stops.associateBy { it.id }
    shown.controls.mapNotNull { node ->
        // Compose would also take a tap from beyond the edge of the screen.
        fun tapped(at: Offset) = if (at in node.top().place) node.met(Met.Finger, at).lastOrNull()?.isIn(controls.keys) else null
        // How far a tap works from this point to both sides, in dp, and which control ends it.
        fun reach(from: Offset, x: Float, y: Float): Pair<Float, Int?> {
            var length = 0f
            var other: Int? = null
            for (way in listOf(-1, 1)) for (step in 1..FINEST * Sizes.touchTarget.value.toInt()) {
                val far = way * step * node.inDp / FINEST
                val hit = tapped(from + Offset(x * far, y * far))
                if (hit != node.id) { other = other ?: hit; break }
                length += 1f / FINEST
            }
            return length to other
        }
        val least = Sizes.touchTarget.value - 1
        val tries = node.points().asSequence().filter { tapped(it) == node.id }.map { reach(it, 1f, 0f) to reach(it, 0f, 1f) }
        var best: Pair<Pair<Float, Int?>, Pair<Float, Int?>>? = null
        for (now in tries) {
            if (best == null || minOf(now.first.first, now.second.first) > minOf(best.first.first, best.second.first)) best = now
            if (minOf(best.first.first, best.second.first) >= least) break
        }
        // The middle and halfway to each corner: a badge in the corner of a button is all right.
        val covers = listOf(0.5f to 0.5f, 0.25f to 0.25f, 0.75f to 0.25f, 0.25f to 0.75f, 0.75f to 0.75f).firstNotNullOfOrNull { (x, y) ->
            node.met(Met.Reader, Offset(node.place.left + node.place.width * x, node.place.top + node.place.height * y)).lastOrNull()?.isIn(stops.keys)?.let(stops::getValue)
                ?.takeIf { over -> over.id != node.id && over.speech().isNotEmpty() && over.above().none { it.id == node.id } && node.above().none { it.id == over.id } }
        }
        shown.orElsewhere(node, when {
            covers != null -> "${node.called} is covered by ${covers.called}"
            best == null -> "${node.called} cannot be tapped"
            minOf(best.first.first, best.second.first) >= least -> null
            else -> "${node.called} can be tapped on ${best.first.first.roundToInt()} x ${best.second.first.roundToInt()} only" +
                (best.first.second ?: best.second.second)?.let { ", beside ${controls.getValue(it).called}" }.orEmpty()
        })
    }
}
/** Steps to a dp. */
private const val FINEST = 2

/** A sign alone (‹ or ×) is no name, and what a person typed is not the name of its field. */
val everyControlIsNamed: Check = { shown ->
    shown.controls.filter { node -> node.speech(typed = false).none { NAME.containsMatchIn(it) } }
        .map { "a control has no name, at ${(it.positionInRoot.x / it.inDp).toInt()}, ${(it.positionInRoot.y / it.inDp).toInt()}: ${it.speech()}" }
}
private val NAME = Regex("""[\p{L}\p{N}\p{IsExtended_Pictographic}]""")

/** Nothing stands beyond the side edges, except in a row that scrolls sideways. */
val nothingLeavesTheSides: Check = { shown ->
    shown.parts.filterNot { it.size.width == 0 || it.isIn(SemanticsProperties.HorizontalScrollAxisRange) }.mapNotNull { node ->
        val screen = node.top().size.width
        if (node.place.left >= -ROUNDING && node.place.right <= screen + ROUNDING) null
        else "${node.called} goes from ${(node.place.left / node.inDp).toInt()} to ${(node.place.right / node.inDp).toInt()}"
    }
}

/** What a screen reader says at each stop, in the order Compose gives Android. */
private fun Shown.readAloud(): List<Pair<Int, String>> = stops.groupBy { it.top().id }.values.flatMap { stops ->
    val byId = stops.associateBy { it.id }
    val provider = (stops.first().root as ViewRootForTest).view.accessibilityNodeProvider
    // One stop alone has no neighbour.
    // What is scrolled out of sight has no place in the order.
    val speaking = stops.filter { it.speech().isNotEmpty() && !it.boundsInRoot.isEmpty }
    val first = parts.firstOrNull { provider.neighbour(it.id, PREVIOUS) == null && provider.neighbour(it.id, NEXT) != null }
        ?: if (speaking.size > 1) throw ComposeChanged("in which order a screen is read", "the extras $PREVIOUS and $NEXT") else speaking.firstOrNull()
    generateSequence(first?.id) { provider.neighbour(it, NEXT) }
        .mapNotNull { id -> byId[id]?.speech()?.takeIf { it.isNotEmpty() }?.let { id to it.joinToString() } }.toList()
}
/** Compose keeps the order in the extras of each node, for its own tests. */
private fun AccessibilityNodeProvider.neighbour(id: Int, which: String): Int? {
    val info = AccessibilityNodeInfo()
    addExtraDataToAccessibilityNodeInfo(id, info, which, Bundle())
    return info.extras.takeIf { it.containsKey(which) }?.getInt(which)
}
// Named from the other side: "before" is the node that this one comes before.
private const val NEXT = "android.view.accessibility.extra.EXTRA_DATA_TEST_TRAVERSALBEFORE_VAL"
private const val PREVIOUS = "android.view.accessibility.extra.EXTRA_DATA_TEST_TRAVERSALAFTER_VAL"

/** Compose works out the order only while a screen reader runs. */
fun screenReaderOn(context: Context) = shadowOf(context.getSystemService(AccessibilityManager::class.java)).run {
    setEnabled(true)
    setTouchExplorationEnabled(true)
    setEnabledAccessibilityServiceList(listOf(AccessibilityServiceInfo()))
}

/** The stops of a whole screen, put together from what is read at each place of its lists. */
class Reading {
    private val stops = mutableListOf<Pair<Int, String>>()
    val collect: Check = { shown ->
        var at = 0
        for (stop in shown.readAloud()) {
            val known = stops.indexOfFirst { it.first == stop.first }
            if (known < 0) stops.add(at, stop)
            at = (if (known < 0) at else known) + 1
        }
        emptyList()
    }

    /** What is wrong when these stops are wanted in this order. Others may stand between them. */
    fun problems(wanted: List<String>): List<String> {
        val said = stops.map { it.second }
        var from = 0
        for (stop in wanted.map { it.replace(" · ", ", ") }) {
            val at = said.drop(from).indexOf(stop)
            if (at < 0) return listOf(if (stop in said) "\"$stop\" is read too early" else "\"$stop\" is not read") + "read: ${said.joinToString(" | ")}"
            from += at + 1
        }
        return emptyList()
    }
}

/** The tag that DillaText gives every text it may shorten. */
const val MAY_SHORTEN = "may-shorten"

/** In pixels: places are rounded to whole ones. */
private const val ROUNDING = 1.5f
