package chat.dilla.gallery

import android.accessibilityservice.AccessibilityServiceInfo
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Bundle
import android.view.View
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
import androidx.compose.ui.unit.toSize
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import chat.dilla.design.DillaTheme
import chat.dilla.design.Floats
import chat.dilla.design.LocalSecretPages
import chat.dilla.design.LocalWatchCover
import chat.dilla.design.LookSettings
import chat.dilla.design.SecretPages
import chat.dilla.design.Type
import chat.dilla.design.WatchCover
import chat.dilla.design.at
import java.lang.reflect.Method
import kotlin.math.roundToInt
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf

/** The families of a sweep: the one that is asked for, or with "" each one that has fixtures. */
fun familiesToSweep(name: String): List<Family> =
    if (name.isEmpty()) Family.entries.filter { it.built.fixtures.isNotEmpty() }
    else listOf(requireNotNull(Family.entries.firstOrNull { it.id == name }) { "there is no family $name, only ${Family.entries.joinToString { it.id }}" })

/** One opening of a fixture, and what was gathered on the way through it. */
class Page(val id: String, val factor: Float, val name: String) {
    val reading = Reading()
    /** What something that floats has hidden at a step through the page, and what stood free at one. */
    internal val covered = mutableSetOf<String>()
    internal val free = mutableSetOf<String>()
    /** By the part, what a check says if no other step shows the part. */
    internal val under = mutableMapOf<Pair<Check, Int>, String>()
    /** What a finding of a check is called in, by the part it is about: right in one place of a list is right. */
    internal val fine = mutableSetOf<Pair<Check, Int>>()
    internal val wrong = mutableMapOf<Pair<Check, Int>, Pair<Float, String>>()
}

/**
 * What is on the display: every part, and those of them where a screen reader stops: there a control and what it holds are one.
 * [opening]: as the page opens, with its lists somewhere. [atStart]: they are all at their start.
 */
class Shown(val page: Page, val parts: List<SemanticsNode>, val stops: List<SemanticsNode>, val opening: Boolean, val atStart: Boolean) {
    /** The window as it is painted, drawn once for all that ask. */
    val picture: Bitmap by lazy { painted(parts.first()) }

    /** A finding about a part of a list counts only if the part is never fine, wherever the list stands. */
    fun orElsewhere(check: Check, node: SemanticsNode, finding: String?): String? {
        if (!node.scrolls()) return finding
        // A list may forget what it showed as it opened, and then a part is never seen again under the same id.
        if (opening) return null
        val seen = node.boundsInRoot.let { it.width * it.height }
        // Of several places, the one where most of it is in sight says best what is wrong.
        if (finding == null) page.fine += check to node.id
        else if (seen >= (page.wrong[check to node.id]?.first ?: 0f)) page.wrong[check to node.id] = seen to finding
        return null
    }
}

/** What is wrong with what is shown, and with the page once all its lists are at their end; nothing when all is well. */
class Check(val atEnd: (Shown) -> List<String> = { emptyList() }, val look: Check.(Shown) -> List<String>)

/** [check] is null for what the sweep itself finds: a page that crashes, is blank, or goes away. */
class Finding(val check: Check?, val text: String)

/** Opens fixtures one after the other in each size and text size, and gives what the checks find, with the id in front. */
@OptIn(ExperimentalTestApi::class)
class Sweep {
    enum class Phone(val narrow: Int, val long: Int) { Small(360, 640), Usual(412, 915) }
    private class Visit(val fixture: Fixture, val page: Page)

    /** How long the openings of each kind took, in milliseconds. */
    val times = mutableMapOf<String, MutableList<Long>>()

    fun run(fixtures: List<Fixture>, textSizes: List<Float> = listOf(1f, LARGEST), phones: List<Phone> = Phone.entries, check: Check): List<String> =
        run(fixtures, listOf(check), textSizes, phones).map { it.text }

    /** All [checks] look at the same opening of a page. */
    fun run(fixtures: List<Fixture>, checks: List<Check>, textSizes: List<Float> = listOf(1f, LARGEST), phones: List<Phone> = Phone.entries): List<Finding> = buildList {
        for (phone in phones) for ((sideways, turned) in fixtures.groupBy { it.sideways }) for (factor in textSizes) {
            val (width, height) = if (sideways) phone.long to phone.narrow else phone.narrow to phone.long
            RuntimeEnvironment.setQualifiers("w${width}dp-h${height}dp-${if (sideways) "land" else "port"}-xhdpi")
            // The phone's own setting too: a text that goes round the theme grows by it, as it would on a phone.
            RuntimeEnvironment.setFontScale(factor)
            val kind = "$width x $height, text $factor"
            var left = turned.map { Visit(it, Page(it.id, factor, "${it.id}, $kind")) }
            while (left.isNotEmpty()) left = visit(left, checks, times.getOrPut(kind) { mutableListOf() })
        }
    }

    /** Goes through [visits] and gives those that are left when one of them crashed: Compose draws nothing more after that. */
    private fun MutableList<Finding>.visit(visits: List<Visit>, checks: List<Check>, times: MutableList<Long>): List<Visit> {
        var current by mutableStateOf<Visit?>(null)
        try {
            runEmptyComposeUiTest {
                ActivityScenario.launch(ComponentActivity::class.java).use { scenario ->
                    lateinit var content: View
                    scenario.onActivity { activity ->
                        activity.setContent { current?.let { key(it) { Opened(it) } } }
                        content = activity.findViewById(android.R.id.content)
                        // Whatever the test's Android tells the window, the page hears of a phone's bars.
                        ViewCompat.setOnApplyWindowInsetsListener(content) { _, _ -> Bars.insets(content.resources.displayMetrics.density) }
                    }
                    for (visit in visits) {
                        val from = System.nanoTime()
                        current = visit
                        waitForIdle()
                        if (visit.fixture.after > 0) mainClock.advanceTimeBy(visit.fixture.after + 100L)
                        runOnUiThread { ViewCompat.dispatchApplyWindowInsets(content, WindowInsetsCompat.CONSUMED) }
                        everyPart(visit.page, checks).forEach { add(Finding(it.check, "${visit.page.name}: ${it.text}")) }
                        times += (System.nanoTime() - from) / 1_000_000
                    }
                }
            }
        } catch (changed: ComposeChanged) {
            throw changed
        } catch (crash: Throwable) {
            val broken = current ?: throw crash
            add(Finding(null, "${broken.page.name}: it crashes: ${crash.message ?: crash}"))
            return visits.drop(visits.indexOf(broken) + 1)
        }
        return emptyList()
    }

    /** With the largest text comes what else a person may ask of the look, in the same opening. */
    @Composable
    private fun Opened(visit: Visit) = DillaTheme(LookSettings(visit.page.factor, contrast = visit.page.factor > 1f, reducedMotion = visit.page.factor > 1f), PlaceholderPictures) {
        CompositionLocalProvider(LocalModels provides remember { Models().of(visit.fixture.id) }, LocalSecretPages provides remember { SecretPages {} }, LocalWatchCover provides remember { WatchCover {} }) { Box(Modifier.fillMaxSize()) { visit.fixture.screen() } }
    }

    /**
     * The checks of what is on the display as the page opens, and of what comes there when each area that scrolls, also one inside
     * another, goes from its start to its end. A conversation opens at its end, so every area first goes to its start.
     */
    private fun ComposeUiTest.everyPart(page: Page, checks: List<Check>): List<Finding> {
        val found = mutableListOf<Finding>()
        val walked = mutableSetOf<Int>()
        fun look(opening: Boolean = false, atStart: Boolean = false): Shown = shown(page, opening, atStart).also { shown ->
            // Without this a check that finds nothing to look at would pass.
            if (shown.stops.none { it.speech().isNotEmpty() }) found += Finding(null, "nothing is on the screen")
            val windows = shown.parts.map { it.top().id }.distinct().size
            if (windows > 1) found += Finding(null, "it has $windows windows, and the checks compare nothing between two. Draw the sheet in the page, or let the fixture say that the design needs a dialog")
            for (check in checks) check.look(check, shown).forEach { found += Finding(check, it) }
        }
        // A list inside another that moves is walked once all of it is in sight there, and else where the other one ends: a row of
        // pictures at the edge would be walked while half of it is outside the page.
        fun walk(forward: Boolean, wholeOnly: Boolean = false, look: () -> Unit) {
            while (true) {
                val area = shown(page).areas.firstOrNull { it.id !in walked && (!wholeOnly || it.isWholeInSight()) } ?: return
                walked += area.id
                var steps = 0
                while (move(area, forward, isFirst = steps == 0)) {
                    if (++steps > MOST_STEPS) { found += Finding(null, "a list has no end after $MOST_STEPS steps"); break }
                    look()
                    walk(forward, wholeOnly = true, look)
                }
            }
        }
        val opened = shown(page)
        // Read now: a part that a list lets go of no longer knows where it stood.
        val fixed = opened.fixed()
        val lists = opened.areas.filterNot { it.scrolls() }.associate { list -> list.id to opened.stops.firstOrNull { stop -> stop.speech().isNotEmpty() && stop.above().any { it.id == list.id } }?.speech()?.joinToString().orEmpty() }
        if (opened.areas.isEmpty()) look(atStart = true)
        else {
            // Before anything moves: a sheet that is pulled down with its list is gone after that.
            look(opening = true)
            walk(forward = false) {}
            // Only where a list went away has something closed: a button that leads to the newest message goes by itself when it is there.
            val now = shown(page)
            val closed = lists.filterKeys { id -> now.parts.none { it.id == id } }.values
            if (closed.isNotEmpty()) for (gone in (fixed - now.fixed().toSet()).ifEmpty { closed }) found += Finding(null, "\"$gone\" is gone once its list was scrolled to the start")
            walked.clear()
            look(atStart = true)
            walk(forward = true) { look() }
        }
        val end = shown(page)
        for (check in checks) check.atEnd(end).forEach { found += Finding(check, it) }
        page.wrong.filterKeys { it !in page.fine && it !in page.under }.forEach { (at, wrong) -> found += Finding(at.first, wrong.second) }
        page.under.filterKeys { it !in page.fine }.forEach { (at, words) -> found += Finding(at.first, words) }
        return found.distinctBy { it.check to it.text }
    }

    /** Whether all of it is in sight: what an area around it cuts off, its bounds have not. */
    private fun SemanticsNode.isWholeInSight(): Boolean = boundsInRoot.height >= size.height - 1 && boundsInRoot.width >= size.width - 1

    /** What is said outside of every area that scrolls. */
    private fun Shown.fixed(): List<String> = stops.filterNot { it.scrolls() }.map { it.speech().joinToString() }.filter { it.isNotEmpty() }

    /** Whether there was something left to scroll. */
    private fun ComposeUiTest.move(area: SemanticsNode, forward: Boolean, isFirst: Boolean): Boolean {
        val across = SemanticsProperties.HorizontalScrollAxisRange in area.config
        val range = area.config[if (across) SemanticsProperties.HorizontalScrollAxisRange else SemanticsProperties.VerticalScrollAxisRange]
        // A list that is built from its lower end is walked the other way round. That is all right: [Reading] puts each place where it belongs.
        val step = (if (across) area.size.width else area.size.height) * (if (isFirst || checkNotNull(area.root).semanticsOwner.rootSemanticsNode.hasFloating()) SHORT_STEP else STEP) * if (forward) 1 else -1
        val before = range.value()
        runOnUiThread { area.config[SemanticsActions.ScrollBy].action?.invoke(if (across) step else 0f, if (across) 0f else step) }
        waitForIdle()
        return range.value() != before
    }

    private fun ComposeUiTest.shown(page: Page, opening: Boolean = false, atStart: Boolean = false): Shown {
        waitForIdle()
        fun nodes(whole: Boolean) = onAllNodes(isRoot(), useUnmergedTree = whole).fetchSemanticsNodes().flatMap { it.withAllBelow() }
        val parts = nodes(whole = true).filter { it.layoutInfo.isPlaced }
        val stops = nodes(whole = false).map { it.id }.toSet()
        return Shown(page, parts, parts.filter { it.id in stops && !it.isHidden }, opening, atStart)
    }

    companion object {
        /** From here on no text grows: the largest size of every style is at most twice its size. */
        const val LARGEST = 2f
        private const val MOST_STEPS = 200
        private const val STEP = 0.8f
        /** Where something floats over the list, all of it stands at two places at least. The first step is one of these too: what floats may only come with it. */
        private const val SHORT_STEP = 0.4f
    }
}

/** The bars of a phone that is moved by gestures, in dp: the clock above, the line below. */
object Bars {
    const val STATUS = 32
    const val NAVIGATION = 24

    fun insets(density: Float): WindowInsetsCompat = WindowInsetsCompat.Builder()
        .setInsets(WindowInsetsCompat.Type.statusBars(), Insets.of(0, (STATUS * density).roundToInt(), 0, 0))
        .setInsets(WindowInsetsCompat.Type.navigationBars(), Insets.of(0, 0, 0, (NAVIGATION * density).roundToInt()))
        .build()
}

/** What the window of [node] shows, as Android paints it. */
internal fun painted(node: SemanticsNode): Bitmap {
    val view = (node.root as ViewRootForTest).view
    return Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888).also { bitmap -> InstrumentationRegistry.getInstrumentation().runOnMainSync { view.draw(Canvas(bitmap)) } }
}

internal fun SemanticsNode.withAllBelow(): List<SemanticsNode> = listOf(this) + children.flatMap { it.withAllBelow() }
internal fun SemanticsNode.above(): Sequence<SemanticsNode> = generateSequence(parent) { it.parent }
internal fun SemanticsNode.top(): SemanticsNode = above().lastOrNull() ?: this
internal fun SemanticsNode.isIn(scroll: SemanticsPropertyKey<*>) = above().any { scroll in it.config }
internal fun SemanticsNode.scrolls() = SCROLLS.any { isIn(it) }

private val SCROLLS = listOf(SemanticsProperties.VerticalScrollAxisRange, SemanticsProperties.HorizontalScrollAxisRange)
private val Shown.growsUpwards: Boolean get() = areas.any { it.config.getOrNull(SemanticsProperties.VerticalScrollAxisRange)?.reverseScrolling == true }
/** What scrolls and can be reached: what lies behind a sheet stays as it is. */
internal val Shown.areas: List<SemanticsNode>
    get() = parts.filter { area -> SemanticsActions.ScrollBy in area.config && SCROLLS.any { it in area.config } && area.points().any { at -> area.met(Met.Finger, at).any { it.semanticsId == area.id } } }

/** The whole place of a part, also where it is cut off. */
internal val SemanticsNode.place: Rect get() = Rect(positionInRoot, size.toSize())
internal val SemanticsNode.inDp: Float get() = layoutInfo.density.density

/** Whether an edge above, or the end of the screen, cuts [whole] to [seen]. What can be scrolled into view is not cut. */
internal fun SemanticsNode.isCut(whole: Rect, seen: Rect): Boolean {
    val visible = seen.intersect(top().place)
    val scrollsAcross = isIn(SemanticsProperties.HorizontalScrollAxisRange)
    val scrollsDown = isIn(SemanticsProperties.VerticalScrollAxisRange)
    // Of a part that is out of sight altogether nobody knows in which direction.
    if (visible.isEmpty) return !scrollsAcross && !scrollsDown
    return visible.width < whole.width - ROUNDING && !scrollsAcross || visible.height < whole.height - ROUNDING && !scrollsDown
}

/** Whether it lies in a part that a screen reader does not enter, such as the page behind a sheet. */
internal val SemanticsNode.isCleared: Boolean get() = above().any { it.config.isClearingSemantics }
internal val SemanticsNode.isHidden: Boolean get() = SemanticsProperties.HideFromAccessibility in config
/** Whether what is hidden here can be done at the stop it belongs to, as an action of the same name: a chip under a message. */
internal fun SemanticsNode.hasTwin(): Boolean {
    val name = (config.getOrNull(SemanticsProperties.ContentDescription) ?: return false).joinToString()
    fun SemanticsNode.actions() = config.getOrNull(SemanticsActions.CustomActions).orEmpty().map { it.label }
    return isHidden && above().map { whole -> whole.withAllBelow().flatMap { it.actions() } }.firstOrNull { it.isNotEmpty() }.orEmpty().contains(name)
}

/** What a screen reader says at a stop, part by part, without what the system adds ("button"). [alone]: only what names it, not what stands in a field nor how a switch stands. */
internal fun SemanticsNode.speech(alone: Boolean = false, whole: Boolean = config.isMergingSemanticsOfDescendants): List<String> {
    if (isHidden) return emptyList()
    val name = config.getOrNull(SemanticsProperties.ContentDescription)
    val own = name ?: config.getOrNull(SemanticsProperties.Text)?.map { it.text }.orEmpty()
    // What stands in a field, after its label. Given a name, a field says that alone.
    // What a hidden one says is the phone's own, "bullet" or how many they are: it is not on the list.
    val typed = config.getOrNull(SemanticsProperties.EditableText)?.text?.takeIf { !alone && name == null && SemanticsProperties.Password !in config }
    // A name given to the whole replaces what its parts would say. A control inside is a stop of its own.
    val below = if (whole && name == null) children.filterNot { it.config.isMergingSemanticsOfDescendants }.flatMap { it.speech(alone, whole = true) } else emptyList()
    // The state of a switch is the one that the list of the design writes down.
    val state = config.getOrNull(SemanticsProperties.StateDescription)
        ?: config.getOrNull(SemanticsProperties.ToggleableState)?.takeIf { config.getOrNull(SemanticsProperties.Role) == Role.Switch }?.name
    return (own + below + listOfNotNull(typed, state.takeIf { !alone })).filter { it.isNotBlank() }
}

/** The middle, then points all over it, none at the edge. */
internal fun SemanticsNode.points(): List<Offset> = listOf(0.5f, 0.1f, 0.3f, 0.7f, 0.9f).let { parts -> parts.flatMap { y -> parts.map { x -> Offset(place.left + place.width * x, place.top + place.height * y) } } }

internal fun LayoutInfo.isIn(ids: Set<Int>): Int? = generateSequence(this) { it.parentInfo }.firstOrNull { it.semanticsId in ids }?.semanticsId

/** Who meets something at a point: a finger, or the finger of someone who uses a screen reader. */
internal enum class Met(name: String) {
    Finger("hitTest-"), Reader("hitTestSemantics-");

    /** Looked up once: a page asks it thousands of times. */
    val question: Method by lazy { Class.forName("androidx.compose.ui.node.LayoutNode").methods.single { it.name.startsWith(name) && "default" !in it.name } }
}

/**
 * The parts at a point of the screen, from the root to the innermost, as Compose finds them: with what covers and cuts them, and with
 * the room it adds around what is small. Its own answer is internal, hence by name.
 */
internal fun SemanticsNode.met(who: Met, at: Offset): List<LayoutInfo> = insideCompose("where a tap lands", "LayoutNode.hitTest, HitTestResult and Modifier.Node.coordinator") {
    val found = newHitTestResult.newInstance() as List<*>
    who.question.invoke(top().layoutInfo, at.packedValue, found, PointerType.Touch.hashCode(), true)
    found.map { layoutNode.invoke(coordinator.invoke(it)) as LayoutInfo }
}
private val newHitTestResult by lazy { Class.forName("androidx.compose.ui.node.HitTestResult").getConstructor() }
private val coordinator by lazy { Modifier.Node::class.java.methods.single { it.name.startsWith("getCoordinator") } }
private val layoutNode by lazy { Class.forName("androidx.compose.ui.node.NodeCoordinator").getMethod("getLayoutNode") }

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
/** What a screen reader says at each stop, in the order Compose gives Android. Null when it gives several stops no order. */
internal fun Shown.readAloud(): List<Pair<Int, String>>? = stops.groupBy { it.top().id }.values.flatMap { stops ->
    val byId = stops.associateBy { it.id }
    val provider = (stops.first().root as ViewRootForTest).view.accessibilityNodeProvider
    // One stop alone has no neighbour, and what is scrolled out of sight has no place in the order.
    val speaking = stops.filter { it.speech().isNotEmpty() && !it.boundsInRoot.isEmpty }
    val first = parts.firstOrNull { provider.neighbour(it.id, PREVIOUS) == null && provider.neighbour(it.id, NEXT) != null }
        ?: if (speaking.size > 1) return null else speaking.firstOrNull()
    generateSequence(first?.id) { provider.neighbour(it, NEXT) }
        // Compose names a stop just below the edge as well, and first of all, as it has an empty place at the upper left.
        .mapNotNull { id -> byId[id]?.takeUnless { it.boundsInRoot.isEmpty }?.speech()?.takeIf { it.isNotEmpty() }?.let { id to it.joinToString(" · ") } }.toList()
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
    /** By the id of a stop, what can be done there besides a tap, in the order in which it is offered. */
    private val actions = mutableMapOf<Int, List<String>>()
    /** The list writes " · " where a reader pauses. A comma is as good. */
    val said: List<String> get() = stops.map { it.second.spokenAlike() }

    /** Where the last reading begins and ends. */
    private var before = 0
    private var after = 0

    /**
     * What is new goes on below what was read before and above the next known stop, such as the bar at the lower edge. [upwards]: the
     * list is built from its lower end, so the new stands above the old and below the known stop before it, such as a header. [lists]: by the stop, the
     * list that it is in. Next to a stop of its own list it goes on there: of another list below it the first stops may be out of sight.
     */
    fun add(read: List<Pair<Int, String>>, upwards: Boolean, offered: Map<Int, List<String>> = emptyMap(), lists: Map<Int, Int> = emptyMap()) {
        actions += offered
        fun placeOf(id: Int) = stops.indexOfFirst { it.first == id }.takeIf { it >= 0 }
        for ((at, stop) in read.withIndex()) if (placeOf(stop.first) == null) {
            val above = read.getOrNull(at - 1)?.let { placeOf(it.first) }?.plus(1)
            val below = read.drop(at + 1).firstNotNullOfOrNull { placeOf(it.first) }
            val goesOn = lists[stop.first]?.let { list -> read.getOrNull(at - 1)?.first?.let { lists[it] } == list } == true
            stops.add(if (upwards || goesOn) above ?: below ?: before else below ?: above ?: after, stop)
        }
        if (read.isEmpty()) return
        before = placeOf(read.first().first) ?: 0
        after = (placeOf(read.last().first) ?: 0) + 1
    }

    /** What is wrong when these stops are wanted in this order, and no others. [offered]: by its text, what can be done at a stop; null asks nothing about that. */
    fun problems(wanted: List<String>, offered: Map<String, List<String>>? = null): List<String> {
        var from = 0
        val unknown = said.toMutableList()
        for (stop in wanted.map { it.spokenAlike() }) {
            val at = said.drop(from).indexOf(stop)
            if (at < 0) return listOf(if (stop in said) "\"$stop\" is read too early" else "\"$stop\" is not read") + "read: ${said.joinToString(" | ")}"
            from += at + 1
            unknown -= stop
        }
        val wantedActions = offered?.mapKeys { it.key.spokenAlike() }
        val otherActions = if (wantedActions == null) emptyList() else stops.mapNotNull { (id, stop) ->
            val (has, wants) = actions[id].orEmpty() to wantedActions[stop.spokenAlike()].orEmpty()
            if (has.map { it.spokenAlike() } == wants.map { it.spokenAlike() }) null else "\"$stop\" offers $has, and the list has $wants"
        }
        return unknown.map { "\"$it\" is read, and the list does not have it" } + otherActions
    }
}
private fun String.spokenAlike() = replace(" · ", ", ")

/** The stops of a page come in the order of [wanted] and offer what [actions] has. A page without an order is at fault: it could say anything. It needs [screenReaderOn]. */
fun readInOrder(actions: (String) -> Map<String, List<String>>? = { null }, wanted: (Page) -> List<String>?): Check {
    var anyHadOne = false
    val without = mutableSetOf<String>()
    return Check(atEnd = { shown -> wanted(shown.page)?.let { all -> shown.page.reading.problems(all.filterNot { stop -> stop.spokenAlike().let { it in shown.page.covered && it !in shown.page.free && it !in shown.page.reading.said } }, actions(shown.page.id)) } ?: listOf("the list has no order for it") }) { shown ->
        if (shown.opening) return@Check emptyList()
        val read = shown.readAloud()
        if (read != null) {
            anyHadOne = true
            // What floats over a list may be there at a larger text only, where the list does not have it.
            val order = wanted(shown.page).orEmpty()
            val floating = shown.parts.filter { Floats in it.config }.flatMap { it.withAllBelow() }.map { it.id }.toSet()
            // A page that is walked in steps may never stop where such a thing leaves a line free.
            val over = shown.parts.filter { Floats in it.config }.map { it.boundsInRoot }
            val (hidden, free) = shown.stops.filter { it.id !in floating && !it.hasNoRoom }.partition { stop -> stop.scrolls() && over.any { it.overlaps(stop.boundsInRoot) } }
            shown.page.covered += hidden.map { it.speech().joinToString().spokenAlike() }
            shown.page.free += free.map { it.speech().joinToString().spokenAlike() }
            shown.page.reading.add(read.filterNot { (id, words) -> shown.page.factor > 1f && id in floating && order.none { it.spokenAlike() == words.spokenAlike() } }, shown.growsUpwards, shown.stops.associate { stop -> stop.id to stop.config.getOrNull(SemanticsActions.CustomActions).orEmpty().map { it.label } }.filterValues { it.isNotEmpty() },
                shown.stops.mapNotNull { stop -> stop.above().firstOrNull { SemanticsActions.ScrollBy in it.config }?.let { stop.id to it.id } }.toMap())
            return@Check emptyList()
        }
        without += shown.page.id
        // One page can be at fault. That several are, and none has an order, is Compose.
        if (!anyHadOne && without.size > 1) throw ComposeChanged("in which order a screen is read", "the extras $PREVIOUS and $NEXT")
        listOf("it has no order in which it is read: one part covers the others")
    }
}

/** In pixels: places are rounded to whole ones. */
internal const val ROUNDING = 1.5f
private fun SemanticsNode.hasFloating(): Boolean = Floats in config || children.any { it.hasFloating() }
