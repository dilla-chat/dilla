package chat.dilla.design

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.staticCompositionLocalOf

/**
 * Who shows the screens gives one of these in [LocalSecretPages]. [cover] is told true as the first page with a secret opens and
 * false once the last is gone. The app then keeps its window out of screenshots, recordings and the picture among the recent apps.
 *
 * iOS cannot keep a page out of a screenshot. There it is covered in the app switcher, and while the screen is recorded or mirrored.
 */
class SecretPages(private val cover: (Boolean) -> Unit) {
    private var open = 0
    internal fun enter() { if (open++ == 0) cover(true) }
    internal fun leave() { if (--open == 0) cover(false) }
}
/** Without one a page with a secret does not open: it would be there for every camera. */
val LocalSecretPages = staticCompositionLocalOf<SecretPages> { error("no SecretPages around a page that shows a secret") }

/** On this page stands a key or a code that is to be read. */
@Composable
fun SecretPage() {
    val pages = LocalSecretPages.current
    DisposableEffect(pages) {
        pages.enter()
        onDispose { pages.leave() }
    }
}
