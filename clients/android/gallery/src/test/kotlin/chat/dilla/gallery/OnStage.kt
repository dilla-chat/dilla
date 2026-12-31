package chat.dilla.gallery

import android.view.accessibility.AccessibilityNodeInfo
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.ViewRootForTest
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.text.TextLayoutResult
import androidx.test.core.app.ActivityScenario
import chat.dilla.design.DillaTheme
import chat.dilla.design.LocalWatchCover
import chat.dilla.design.LookSettings
import chat.dilla.design.WatchCover
import org.junit.Rule

/** For tests of single components: puts one on the screen and asks what is there. Two that are shown in one test both stay in the tree. */
abstract class OnStage {
    @get:Rule val compose = createEmptyComposeRule()
    protected lateinit var activity: ActivityScenario<ComponentActivity>

    protected fun show(look: LookSettings = LookSettings(1f, contrast = false, reducedMotion = false), content: @Composable () -> Unit) {
        activity = ActivityScenario.launch(ComponentActivity::class.java)
        activity.onActivity { it.setContent { DillaTheme(look, PlaceholderPictures) { CompositionLocalProvider(LocalWatchCover provides remember { WatchCover {} }, content = content) } } }
        compose.waitForIdle()
    }

    protected fun nodes(whole: Boolean = true): List<SemanticsNode> = compose.onAllNodes(isRoot(), useUnmergedTree = whole).fetchSemanticsNodes().flatMap { it.withAllBelow() }
    /** Where a screen reader stops, in the order of the tree. */
    protected fun stops(): List<SemanticsNode> {
        val merged = nodes(whole = false).map { it.id }.toSet()
        return nodes().filter { it.id in merged && !it.isHidden && !it.isCleared && it.speech().isNotEmpty() }
    }
    protected fun said(): List<String> = stops().map { it.speech().joinToString() }
    protected fun SemanticsNode.does(): List<CustomAccessibilityAction> = config.getOrNull(SemanticsActions.CustomActions).orEmpty()
    protected fun actionsOf(node: SemanticsNode): List<String> = node.does().map { it.label }
    protected fun actionsOf(matcher: SemanticsMatcher): List<String> = actionsOf(compose.onNode(matcher).fetchSemanticsNode())
    protected fun CustomAccessibilityAction.press() {
        compose.runOnUiThread { action() }
        compose.waitForIdle()
    }

    protected fun SemanticsNode.asAndroidAsks(): AccessibilityNodeInfo? = asAndroidAsks(compose)

    protected fun layouts(): List<TextLayoutResult> = nodes().flatMap { node ->
        mutableListOf<TextLayoutResult>().also { found -> node.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.let { compose.runOnUiThread { it(found) } } }
    }
}

/** What Android is told of it, as a service that helps to use the phone asks. Compose refuses here what Android cannot take, and not in its own tree. */
internal fun SemanticsNode.asAndroidAsks(compose: ComposeTestRule): AccessibilityNodeInfo? {
    val view = (root as ViewRootForTest).view
    return compose.runOnUiThread<AccessibilityNodeInfo?> { view.accessibilityNodeProvider.createAccessibilityNodeInfo(id) }
}
