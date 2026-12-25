package chat.dilla.design

import android.app.UiModeManager
import android.content.Context
import android.database.ContentObserver
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext

/** What a person asked of the look in the phone's settings. [textFactor] is 1 at the normal text size. */
data class LookSettings(val textFactor: Float, val contrast: Boolean, val reducedMotion: Boolean)

/** The phone's settings, followed while the app is open. */
@Composable
fun systemLook(): LookSettings {
    val context = LocalContext.current
    return LookSettings(
        textFactor = LocalConfiguration.current.fontScale,
        contrast = followed(context, ::asksForContrast, ::onContrast),
        reducedMotion = followed(context, ::asksForLessMotion, ::onMotion),
    )
}

/** A setting, read again each time [listen] hears of a change. [listen] gives back how to stop. */
@Composable
private fun followed(context: Context, read: (Context) -> Boolean, listen: (Context, changed: () -> Unit) -> () -> Unit): Boolean {
    var value by remember(context) { mutableStateOf(read(context)) }
    DisposableEffect(context) {
        val stop = listen(context) { value = read(context) }
        value = read(context) // It may have changed before anybody listened.
        onDispose { stop() }
    }
    return value
}

/** Android has a public way to ask only since 14. */
private fun asksForContrast(context: Context): Boolean =
    Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE && context.getSystemService(UiModeManager::class.java).contrast >= ENOUGH_CONTRAST

private fun onContrast(context: Context, changed: () -> Unit): () -> Unit {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.UPSIDE_DOWN_CAKE) return {}
    val modes = context.getSystemService(UiModeManager::class.java)
    val listener = UiModeManager.ContrastChangeListener { changed() }
    modes.addContrastChangeListener(context.mainExecutor, listener)
    return { modes.removeContrastChangeListener(listener) }
}

private fun asksForLessMotion(context: Context): Boolean = Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f

private fun onMotion(context: Context, changed: () -> Unit): () -> Unit {
    val observer = object : ContentObserver(Handler(Looper.getMainLooper())) {
        override fun onChange(selfChange: Boolean) = changed()
    }
    context.contentResolver.registerContentObserver(Settings.Global.getUriFor(Settings.Global.ANIMATOR_DURATION_SCALE), false, observer)
    return { context.contentResolver.unregisterContentObserver(observer) }
}

/** Android's own "medium" of its three steps. */
private const val ENOUGH_CONTRAST = 0.5f

/**
 * The colours that change when the phone asks for more contrast (T-414), by the names they have in [Colors]. A view takes these
 * from here and never from [Colors], and every other colour from [Colors].
 */
class Palette(contrast: Boolean) {
    val textBody: Color = if (contrast) Colors.icTextBody else Colors.textBody
    val text2: Color = if (contrast) Colors.icTextQuiet else Colors.text2
    /** Of a decoration that means something: a chevron, an idle ring. */
    val text3: Color = if (contrast) Colors.text2 else Colors.text3
    val text4: Color = if (contrast) Colors.text2 else Colors.text4
    /** On a button that cannot be tapped: it stays, and the button gets its dashed border and the reason beside it. */
    val textDisabled: Color = Colors.text4
    val controlEdgePhone: Color = if (contrast) Colors.icControlEdge else Colors.controlEdgePhone
    val controlEdgePhoneRaised: Color = if (contrast) Colors.icControlEdge else Colors.controlEdgePhoneRaised
    /** The border of cards and sheets. */
    val hairline2: Color = if (contrast) Colors.icControlEdge else Colors.hairline2
    val hairline: Color = if (contrast) Colors.icHairline else Colors.hairline
    /** Of links, icons and the back arrow. */
    val accent: Color = if (contrast) Colors.icAccent else Colors.accent
    /** Of a ground and of the edge of what is selected: 414-1.2 draws that edge as it is without contrast. */
    val accentFill: Color = Colors.accent
    val scrim: Color = if (contrast) Colors.icScrim else Colors.scrim
    /** Under a text over a picture: solid with contrast. */
    val chipOnPicture: Color = if (contrast) Colors.chipOnPicture.copy(alpha = 1f) else Colors.chipOnPicture
}

/** In milliseconds. */
fun MotionToken.time(reduced: Boolean): Int = if (reduced) reducedMs else ms
