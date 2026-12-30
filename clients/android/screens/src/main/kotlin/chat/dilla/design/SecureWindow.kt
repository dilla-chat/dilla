package chat.dilla.design

import android.view.Window
import android.view.WindowManager
import java.util.WeakHashMap

/**
 * The one owner of a window's FLAG_SECURE. Each [Reason] is held or let go by its own owner; the flag is set with the first and lifted only once none is left, so the
 * one never lifts it under the other.
 */
class SecureWindow private constructor(private val window: Window) {
    enum class Reason { SecretPage, WatchedShare }
    private val held = mutableSetOf<Reason>()
    fun hold(reason: Reason, on: Boolean) {
        val was = held.isNotEmpty()
        if (on) held += reason else held -= reason
        if (held.isNotEmpty() && !was) window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        else if (held.isEmpty() && was) window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
    }
    companion object {
        private val owners = WeakHashMap<Window, SecureWindow>()
        /** The owner of [window]'s flag: always the same one for it. */
        fun of(window: Window): SecureWindow = synchronized(owners) { owners.getOrPut(window) { SecureWindow(window) } }
    }
}
