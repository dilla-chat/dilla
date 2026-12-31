package chat.dilla.components

import android.annotation.SuppressLint
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.os.PersistableBundle

/**
 * What a person copies from a message, as the phone's clipboard takes it: marked sensitive, so that Android 13 and later show no
 * preview of it, and a keyboard does not offer it as a suggestion. Messages are end-to-end encrypted; their words stay out of sight.
 */
// The name came with Android 13, and the compiler writes its text in: older ones read the same key, as the system's own apps used it before.
@SuppressLint("InlinedApi")
fun sensitiveClip(text: String): ClipData = ClipData.newPlainText(null, text).apply {
    description.extras = PersistableBundle().apply { putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true) }
}

/** To the phone's clipboard, as [sensitiveClip]. */
fun copyToClipboard(context: Context, text: String) {
    context.getSystemService(ClipboardManager::class.java)?.setPrimaryClip(sensitiveClip(text))
}
