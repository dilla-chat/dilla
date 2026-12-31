package chat.dilla.gallery

import android.content.ClipDescription
import android.content.ClipboardManager
import chat.dilla.components.copyToClipboard
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

/** What is copied from a message goes to the clipboard as sensitive: Android 13 and later show no preview of it. */
@RunWith(RobolectricTestRunner::class)
class ClipboardTest {
    private val context = RuntimeEnvironment.getApplication()
    private fun copied() = checkNotNull(context.getSystemService(ClipboardManager::class.java).primaryClip)

    // The phone the tests run as is newer than 13; older ones read the same key by its text.
    @Test fun aCopiedMessageIsMarkedSensitive() {
        copyToClipboard(context, "the retry lives in sealed_command.rs")
        assertEquals("the retry lives in sealed_command.rs", copied().getItemAt(0).text.toString())
        assertTrue("sensitive", copied().description.extras.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE))
    }
}
