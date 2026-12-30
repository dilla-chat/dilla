package chat.dilla.app

import android.os.ParcelFileDescriptor
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.test.core.app.ActivityScenario
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.unit.height
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import chat.dilla.screens.R as Words

/**
 * The app's own root draws in the theme with the phone's look, as the gallery does: Start's words grow and shrink with the phone's text size.
 * (The iPhone drew its root outside the theme once, and only the gallery's tests saw the look.) Changes the font scale of emulator-5590 and puts it back.
 */
@RunWith(AndroidJUnit4::class)
class TextSizeOnThePhone {
    /** No activity of its own: each size gets an activity started after the size is set (a size changed under a running one makes it anew). */
    @get:Rule val compose = createEmptyComposeRule()
    private val shell = InstrumentationRegistry.getInstrumentation().uiAutomation
    private fun run(command: String) = ParcelFileDescriptor.AutoCloseInputStream(shell.executeShellCommand(command)).use { it.readBytes().decodeToString().trim() }

    /** The height of Start's "Instance address" at this font scale. */
    private fun heightAt(scale: Float): Float {
        run("settings put system font_scale $scale")
        val label = InstrumentationRegistry.getInstrumentation().targetContext.getString(Words.string.a1_start_instance_address)
        return ActivityScenario.launch(MainActivity::class.java).use {
            compose.waitUntil(15_000) { compose.onAllNodes(hasText(label)).fetchSemanticsNodes().isNotEmpty() }
            compose.onAllNodes(hasText(label), useUnmergedTree = true).onFirst().getBoundsInRoot().height.value
        }
    }

    @Test fun startsWordsFollowThePhonesTextSize() {
        val before = run("settings get system font_scale").toFloatOrNull() ?: 1f
        try {
            val usual = heightAt(1f)
            val large = heightAt(1.5f)
            val small = heightAt(0.85f)
            assertTrue("larger: $usual to $large", large > usual * 1.2f)
            assertTrue("smaller: $usual to $small", small < usual)
        } finally {
            run("settings put system font_scale $before")
        }
    }
}
