package chat.dilla.design

import android.app.Activity
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import chat.dilla.model.ShareFrame

/**
 * Who shows the screens gives one of these in [LocalWatchCover]. [cover] is told true as a share begins to be watched and false once nothing is. The system's
 * picture of the app among the recent ones then shows nothing of it. The person's own screenshots stay theirs: this is for the picture the system keeps.
 *
 * [watched]: the shares whose picture is drawn now, told as that changes. A share is watched only while its picture is drawn: on a page without it, it leaves
 * the set the engine counts, and it comes back as the person returns. From the stage to the small picture the one goes as the other comes: what goes is let go
 * only once nothing has come back.
 */
class WatchCover(private val watched: (Set<ShareFrame>) -> Unit = {}, private val cover: (Boolean) -> Unit) {
    private val drawn = mutableMapOf<ShareFrame, Int>()
    private var told = emptySet<ShareFrame>()
    private var isOn = false
    private val main = Handler(Looper.getMainLooper())
    private val lift = Runnable { tell() }
    private fun tell() {
        val now = drawn.keys.toSet()
        if (now != told) { told = now; watched(now) }
        if (now.isEmpty() && isOn) { isOn = false; cover(false) }
    }
    internal fun enter(frame: ShareFrame) {
        drawn[frame] = (drawn[frame] ?: 0) + 1
        if (!isOn) { isOn = true; cover(true) }
        if (frame !in told) { told = told + frame; watched(told) }
    }
    internal fun leave(frame: ShareFrame) {
        val left = (drawn[frame] ?: 1) - 1
        if (left > 0) drawn[frame] = left else drawn -= frame
        main.removeCallbacks(lift)
        main.post(lift)
    }
}
/** Without one a share is not watched: the system would keep a picture of it. */
val LocalWatchCover = staticCompositionLocalOf<WatchCover> { error("no WatchCover around a share that is watched") }

/**
 * A frame of a share or a camera, from the engine: the only way one is drawn, so none is drawn without the cover. It is never saved, and the app takes no picture of it.
 */
@Composable
fun SharePicture(frame: ShareFrame, modifier: Modifier = Modifier, whole: Boolean = false) {
    WatchedShare(frame)
    Dilla.pictures.Picture(frame.picture, modifier, whole)
}

/** Something is watched here. */
@Composable
private fun WatchedShare(frame: ShareFrame) {
    val cover = LocalWatchCover.current
    DisposableEffect(cover, frame) {
        cover.enter(frame)
        onDispose { cover.leave(frame) }
    }
}

/**
 * For an activity on [sdk]: from Android 13 the system takes no picture of it for the recent apps; before, the window is kept from every capture, while watching only.
 */
fun recentsCover(activity: Activity, sdk: Int = Build.VERSION.SDK_INT): (Boolean) -> Unit = { on ->
    if (sdk >= Build.VERSION_CODES.TIRAMISU) activity.setRecentsScreenshotEnabled(!on)
    else SecureWindow.hold(activity.window, SecureWindow.Reason.WatchedShare, on)
}
