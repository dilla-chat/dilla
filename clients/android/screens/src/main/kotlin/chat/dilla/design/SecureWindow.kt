package chat.dilla.design

import android.view.Window
import android.view.WindowManager
import java.util.WeakHashMap

/**
 * The one owner of a window's FLAG_SECURE. Each [Reason] is held or let go by its own owner; the flag is set with the first and lifted only once none is left, so the
 * one never lifts it under the other. A dialog or a popup window that shows a secret or a share goes through here with its own window too.
 *
 * Only the reasons are kept, by a weak key: a window that is let go is collected, and its entry with it.
 */
object SecureWindow {
    enum class Reason { SecretPage, WatchedShare }
    private val held = WeakHashMap<Window, MutableSet<Reason>>()

    fun hold(window: Window, reason: Reason, on: Boolean) = synchronized(held) {
        val reasons = held.getOrPut(window) { mutableSetOf() }
        val was = reasons.isNotEmpty()
        if (on) reasons += reason else reasons -= reason
        if (reasons.isNotEmpty() && !was) window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        else if (reasons.isEmpty() && was) window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
        if (reasons.isEmpty()) held.remove(window)
    }
}
