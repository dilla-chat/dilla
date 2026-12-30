package chat.dilla.gallery

import android.content.Intent
import android.text.InputType
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.ViewRootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.lifecycle.Lifecycle
import androidx.test.core.app.ActivityScenario
import chat.dilla.design.DillaTheme
import chat.dilla.design.LocalSecretPages
import chat.dilla.design.LocalWatchCover
import chat.dilla.design.LookSettings
import chat.dilla.design.SecretPages
import chat.dilla.design.WatchCover
import java.time.Duration
import kotlin.math.roundToInt
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowSystemClock

/** For tests of a [family]'s screens on a whole phone: with its bars, its keyboard and a screen reader that runs. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
abstract class OnPhone(private val family: Built) {
    @get:Rule val compose = createEmptyComposeRule()
    @Before fun aReaderRuns() = screenReaderOn(RuntimeEnvironment.getApplication())

    /** Nothing of it is cut, and it stands between the clock and the keyboard. */
    protected fun assertWhole(what: String, node: SemanticsNode, keyboard: Boolean = true, height: Int = 640) {
        val place = node.inDp().run { Rect(left, top, right, bottom) }
        assertEquals("$what is whole", node.size.height / node.density, place.height, 1f)
        assertTrue("$what at $place", place.top >= Bars.STATUS - 1 && place.bottom <= height - (if (keyboard) KEYBOARD else 0) + 1)
    }

    protected fun button(text: String) = compose.onNode(hasText(text) and hasClickAction() and !hasSetTextAction())
    protected fun isOff(text: String) = SemanticsProperties.Disabled in button(text).fetchSemanticsNode().config
    protected fun field() = compose.onNode(hasSetTextAction())
    protected fun assertTyped(where: String, text: String, cursor: TextRange) {
        // It may be off while the instance is asked, and then takes no text, but it shows what was typed.
        val field = compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsProperties.EditableText)).fetchSemanticsNode().config
        assertEquals(where, text to cursor, field[SemanticsProperties.EditableText].text to field[SemanticsProperties.TextSelectionRange])
    }

    protected fun isKeyboardUp(): Boolean {
        compose.waitForIdle()
        return shadowOf(content.context.getSystemService(InputMethodManager::class.java)).isSoftInputVisible
    }

    protected fun open(id: String, width: Int = 412, height: Int = 915, text: Float = 1f, keyboard: Int = 0, test: () -> Unit) =
        show({ CompositionLocalProvider(LocalModels provides Models().of(id)) { family.fixtures.single { it.id == id }.screen() } }, width, height, text, keyboard, test)

    /** What the phone's own keyboard writes through, in the field that has the cursor. */
    protected fun keyboard(): InputConnection {
        fun View.all(): List<View> = listOf(this) + ((this as? ViewGroup)?.let { group -> (0 until group.childCount).flatMap { group.getChildAt(it).all() } } ?: emptyList())
        return compose.runOnUiThread { content.all().firstNotNullOf { it.onCreateInputConnection(EditorInfo()) } }
    }

    /** The app is left, or the screen locked, and then opened again. */
    protected fun leave(isBack: Boolean = true) { launched.moveToState(Lifecycle.State.CREATED); if (isBack) launched.moveToState(Lifecycle.State.RESUMED) }
    /** Opened again after [leave] without coming back. */
    protected fun comeBack() = launched.moveToState(Lifecycle.State.RESUMED)
    /** The phone is turned: the page goes, and the app is not left. */
    protected fun turn() { launched.recreate() }
    private lateinit var launched: ActivityScenario<ComponentActivity>

    protected fun show(screen: @Composable () -> Unit, width: Int = 412, height: Int = 915, text: Float = 1f, keyboard: Int = 0, test: () -> Unit) {
        RuntimeEnvironment.setQualifiers("w${width}dp-h${height}dp-${if (width > height) "land" else "port"}-xhdpi")
        ActivityScenario.launch(ComponentActivity::class.java).use { scenario ->
            launched = scenario
            // A model of a fixture is made while it is shown: once, not at each recomposition.
            scenario.onActivity { activity ->
                activity.setContent { DillaTheme(LookSettings(text, contrast = false, reducedMotion = false), PlaceholderPictures) { CompositionLocalProvider(LocalSecretPages provides remember { SecretPages {} }, LocalWatchCover provides remember { WatchCover {} }) { Box(Modifier.fillMaxSize()) { screen() } } } }
                content = activity.findViewById(android.R.id.content)
                ViewCompat.setOnApplyWindowInsetsListener(content) { _, _ -> bars(shownKeyboard, content.resources.displayMetrics.density) }
            }
            shownKeyboard = keyboard
            tellInsets()
            test()
        }
    }
    protected lateinit var content: View
    private var shownKeyboard = 0
    private fun tellInsets() {
        compose.runOnUiThread { ViewCompat.dispatchApplyWindowInsets(content, WindowInsetsCompat.CONSUMED) }
        compose.waitForIdle()
    }
    protected fun showKeyboard() {
        shownKeyboard = KEYBOARD
        tellInsets()
    }
    private fun bars(keyboard: Int, density: Float): WindowInsetsCompat = WindowInsetsCompat.Builder(Bars.insets(density))
        .setInsets(WindowInsetsCompat.Type.ime(), Insets.of(0, 0, 0, (keyboard * density).roundToInt()))
        .setVisible(WindowInsetsCompat.Type.ime(), keyboard > 0).build()

    protected fun gallery(vararg extras: Pair<String, String>, test: (ActivityScenario<GalleryActivity>) -> Unit) {
        RuntimeEnvironment.setQualifiers("w412dp-h915dp-port-xhdpi")
        val intent = Intent(RuntimeEnvironment.getApplication(), GalleryActivity::class.java).apply { for ((name, value) in extras) putExtra(name, value) }
        ActivityScenario.launch<GalleryActivity>(intent).use(test)
    }

    /** Later than a double tap. */
    protected fun later() = ShadowSystemClock.advanceBy(Duration.ofSeconds(1))
    protected fun parts() = compose.onAllNodes(isRoot(), useUnmergedTree = true).fetchSemanticsNodes().flatMap { it.withAllBelow() }
    protected fun stops(): List<SemanticsNode> {
        val ids = compose.onAllNodes(isRoot()).fetchSemanticsNodes().flatMap { it.withAllBelow() }.map { it.id }.toSet()
        return parts().filter { it.id in ids && !it.isHidden }
    }
    protected fun controls() = stops().filter { SemanticsActions.OnClick in it.config && SemanticsProperties.Disabled !in it.config }
    protected fun said() = stops().map { it.speech().joinToString() }.filter { it.isNotEmpty() }
    protected fun part(text: String) = parts().first { node -> node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == text } == true }
    protected fun SemanticsNode.layout(): TextLayoutResult = mutableListOf<TextLayoutResult>().also { config[SemanticsActions.GetTextLayoutResult].action?.invoke(it) }.single()
    protected val SemanticsNode.density: Float get() = layoutInfo.density.density
    protected fun SemanticsNode.inDp(): Rect = boundsInRoot.run { Rect(left / density, top / density, right / density, bottom / density) }
    protected fun SemanticsNode.press(): Boolean = compose.runOnUiThread { (root as ViewRootForTest).view.accessibilityNodeProvider.performAction(id, AccessibilityNodeInfo.ACTION_CLICK, null) }

    /** With the largest text on a small phone, held upright and on its side, and the keyboard over the lower part where the page has a field. */
    protected fun assertReachable(id: String, button: String) {
        for ((width, height) in listOf(360 to 640, 640 to 360)) open(id, width, height, text = 2f) {
            val where = "$id at $width x $height"
            val fields = compose.onAllNodes(hasSetTextAction())
            val last = fields.fetchSemanticsNodes().lastIndex
            if (last >= 0) {
                fields[last].performScrollTo().performClick()
                // Only now does the keyboard come up.
                showKeyboard()
                val field = fields.fetchSemanticsNodes().last()
                assertEquals("$where: the field has the focus", true, field.config[SemanticsProperties.Focused])
                // On its side the phone has less room than the field and its label are high.
                if (height > width) assertWhole("$where, the field", field)
            }
            val main = compose.onAllNodes(hasText(button) and hasClickAction()).onLast().performScrollTo().fetchSemanticsNode()
            val place = main.inDp()
            val end = height - (if (last >= 0) KEYBOARD else 0)
            // On its side there may be less room beside a keyboard than the button is high. It has all of that then, and is not behind the keyboard.
            if (height > width || main.size.height <= (end - Bars.STATUS) * main.density) assertWhole("$where, the button", main, keyboard = last >= 0, height)
            else assertTrue("$where, the button at $place, with ${end - Bars.STATUS}", minOf(place.bottom, end.toFloat()) - place.top >= minOf(end - Bars.STATUS, 48) - 1)
        }
    }

    /** What the keyboard takes the last field for, or that at [which]. */
    protected fun kindOf(which: Int? = null, screen: @Composable () -> Unit): Int {
        var kind = 0
        show(screen) {
            compose.onAllNodes(hasSetTextAction()).run { get(which ?: fetchSemanticsNodes().lastIndex) }.performScrollTo().performClick()
            compose.runOnUiThread { kind = EditorInfo().also { (compose.onAllNodes(isRoot())[0].fetchSemanticsNode().root as ViewRootForTest).view.onCreateInputConnection(it) }.inputType }
        }
        return kind and (InputType.TYPE_MASK_CLASS or InputType.TYPE_MASK_VARIATION)
    }

    /** Whether the page is left out of the app switcher's picture, a screenshot and a recording. */
    protected fun isCovered(vararg extras: Pair<String, String>): Boolean {
        var covered = false
        gallery(*extras) { scenario -> compose.waitForIdle(); scenario.onActivity { covered = it.window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0 } }
        return covered
    }

    /** TalkBack presses through the tree of semantics, not on the glass. On a page that is [waiting] only the fields are left. What [sendsNothing] is tested by itself. */
    protected fun pressEveryControl(waiting: Set<String> = emptySet(), sendsNothing: Set<String> = emptySet()) {
        for (fixture in family.fixtures) {
            val models = Models().of(fixture.id)
            show({ CompositionLocalProvider(LocalModels provides models) { fixture.screen() } }) {
                val model = models.model<Any?, Any?>("") { error("${fixture.id} has no model") }
                val pressed = controls().map { it.id }
                assertEquals(fixture.id, fixture.id in waiting, controls().none { SemanticsProperties.EditableText !in it.config })
                for (id in pressed) {
                    val control = controls().firstOrNull { it.id == id } ?: continue
                    if (control.speech().singleOrNull() in sendsNothing) continue
                    val before = model.sent.size
                    val isThere = control.config.getOrNull(SemanticsProperties.Selected) == true
                    assertTrue("${fixture.id}: ${control.speech()} takes no press", control.press())
                    compose.waitForIdle()
                    val now = controls().firstOrNull { it.id == id }
                    if (SemanticsProperties.EditableText in control.config) {
                        assertTrue("${fixture.id}: ${control.speech()} has no cursor", now!!.config[SemanticsProperties.Focused])
                        continue
                    }
                    assertTrue("${fixture.id}: ${control.speech()} does nothing", model.sent.size > before || isThere || now?.config?.getOrNull(SemanticsProperties.Selected) == true)
                }
            }
        }
    }

    /** A name given to a whole does not silence its parts by itself: TalkBack would say both. */
    protected fun assertNothingIsReadTwice() {
        for (fixture in family.fixtures) show({ CompositionLocalProvider(LocalModels provides Models().of(fixture.id)) { fixture.screen() } }) {
            for (stop in stops().filter { SemanticsProperties.ContentDescription in it.config }) {
                val again = stop.children.flatMap { child -> child.withAllBelow().filter { part -> !part.isHidden && !part.config.isMergingSemanticsOfDescendants && part.above().takeWhile { it.id != stop.id }.none { it.config.isMergingSemanticsOfDescendants } } }
                    .flatMap { it.config.getOrNull(SemanticsProperties.Text).orEmpty().map { text -> text.text } + it.config.getOrNull(SemanticsProperties.ContentDescription).orEmpty() }
                assertEquals("${fixture.id}: ${stop.speech()} says its parts as well", emptyList<String>(), again)
            }
        }
    }

    protected companion object {
        /** In dp, as the brief asks: what a keyboard leaves of a small phone. */
        const val KEYBOARD = 236
    }
}
