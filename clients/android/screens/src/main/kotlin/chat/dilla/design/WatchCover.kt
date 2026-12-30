package chat.dilla.design

import android.app.Activity
import android.os.Build
import android.view.WindowManager
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.staticCompositionLocalOf

/**
 * Who shows the screens gives one of these in [LocalWatchCover]. [cover] is told true as a share begins to be watched and false once nothing is. The system's
 * picture of the app among the recent ones then shows nothing of it. The person's own screenshots stay theirs: this is for the picture the system keeps.
 */
class WatchCover(private val cover: (Boolean) -> Unit) {
    private var open = 0
    internal fun enter() { if (open++ == 0) cover(true) }
    internal fun leave() { if (--open == 0) cover(false) }
}
/** Without one a share is not watched: the system would keep a picture of it. */
val LocalWatchCover = staticCompositionLocalOf<WatchCover> { error("no WatchCover around a share that is watched") }

/** Something is watched here. */
@Composable
fun WatchedShare() {
    val cover = LocalWatchCover.current
    DisposableEffect(cover) {
        cover.enter()
        onDispose { cover.leave() }
    }
}

/**
 * For an activity on [sdk]: from Android 13 the system takes no picture of it for the recent apps; before, the window is kept from every capture, while watching only.
 */
fun recentsCover(activity: Activity, sdk: Int = Build.VERSION.SDK_INT): (Boolean) -> Unit = { on ->
    if (sdk >= Build.VERSION_CODES.TIRAMISU) activity.setRecentsScreenshotEnabled(!on)
    else if (on) activity.window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
    else activity.window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
}
