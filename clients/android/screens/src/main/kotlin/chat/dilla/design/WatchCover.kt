package chat.dilla.design

import android.app.Activity
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.view.WindowManager
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import chat.dilla.model.PictureRef

/**
 * Who shows the screens gives one of these in [LocalWatchCover]. [cover] is told true as a share begins to be watched and false once nothing is. The system's
 * picture of the app among the recent ones then shows nothing of it. The person's own screenshots stay theirs: this is for the picture the system keeps.
 */
class WatchCover(private val cover: (Boolean) -> Unit) {
    private var open = 0
    private var isOn = false
    private val main = Handler(Looper.getMainLooper())
    // From the stage to the small picture the one goes as the other comes: the cover is lifted only once nothing has come.
    private val lift = Runnable { if (open == 0 && isOn) { isOn = false; cover(false) } }
    internal fun enter() {
        main.removeCallbacks(lift)
        if (open++ == 0 && !isOn) { isOn = true; cover(true) }
    }
    internal fun leave() { if (--open == 0) main.post(lift) }
}
/** Without one a share is not watched: the system would keep a picture of it. */
val LocalWatchCover = staticCompositionLocalOf<WatchCover> { error("no WatchCover around a share that is watched") }

/**
 * A frame of a share or a camera, from the engine: the only way one is drawn, so none is drawn without the cover. It is never saved, and the app takes no picture of it.
 */
@Composable
fun SharePicture(picture: PictureRef, modifier: Modifier = Modifier, whole: Boolean = false) {
    WatchedShare()
    Dilla.pictures.Picture(picture, modifier, whole)
}

/** Something is watched here. */
@Composable
private fun WatchedShare() {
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
