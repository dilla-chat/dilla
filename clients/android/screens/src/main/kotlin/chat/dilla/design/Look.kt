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
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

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
 * The colours that change when the phone asks for more contrast (T-414), by what they are for: the iPhone's palette has the same
 * names. A view takes these from here and never from [Colors], and every other colour from [Colors].
 */
class Palette(contrast: Boolean) {
    /** Hints, times, counts, placeholders. */
    val textQuiet: Color = if (contrast) Colors.icTextQuiet else Colors.text2
    /** Message text. */
    val textBody: Color = if (contrast) Colors.icTextBody else Colors.textBody
    /** The border of a button, a field or a chip. */
    val controlEdge: Color = if (contrast) Colors.icControlEdge else Colors.controlEdgePhone
    /** The same on raised ground: a filled control, a toast. */
    val controlEdgeRaised: Color = if (contrast) Colors.icControlEdge else Colors.controlEdgePhoneRaised
    /** The border of a card or a sheet. */
    val cardEdge: Color = if (contrast) Colors.icControlEdge else Colors.hairline2
    /** Lines between rows and bars. */
    val hairline: Color = if (contrast) Colors.icHairline else Colors.hairline
    /** The accent on links, icons and the back arrow. What is filled with the accent, and the edge of what is selected, keep Colors.accent. */
    val accentSign: Color = if (contrast) Colors.icAccent else Colors.accent
    /** Behind a sheet. */
    val scrim: Color = if (contrast) Colors.icScrim else Colors.scrim
    /** The ground of words that lie on a picture, and the line around it. */
    val chipOnPicture: Color = if (contrast) Colors.icChipOnPicture else Colors.chipOnPicture
    val chipOnPictureEdge: Color = if (contrast) Colors.icChipOnPictureOutline else Color.Transparent
    /**
     * A sign that is more than decoration, though it is drawn as faintly: a chevron, the arrow of a reply, the ring of someone idle, the edge of a
     * banner, a preview or a toast (the boards' #5C636E, the iPhone's faintSign).
     */
    val faintSign: Color = if (contrast) Colors.text2 else Colors.edge
    /** A decoration that says something and is drawn in Text 3, such as a role chip or a device's sign. One that says nothing, and a disabled button, keep Colors.text3 and text4. */
    val decoration: Color = if (contrast) Colors.text2 else Colors.text3
}

/** The lengths that change when the phone asks for more contrast (T-414), by what they are for. A view takes these from here and never from [Sizes]. */
class Lengths(contrast: Boolean) {
    /** Around somebody who speaks. */
    val speakingRing: Dp = if (contrast) Sizes.icSpeakingRing else Sizes.speakingRing
    /** The border of the message field, and of every field with the focus. */
    val fieldBorder: Dp = if (contrast) Sizes.icFieldBorder else 1.dp
    /** Under the tint of a mention of you. Without more contrast there is none. */
    val mentionUnderline: Dp = if (contrast) Sizes.icMentionUnderline else 0.dp
    /** At the left of a row or a message that is selected. */
    val selectedEdge: Dp = if (contrast) Sizes.icSelectedEdge else Sizes.activeEdge
    /** Around what is selected, beside that edge. */
    val selectedOutline: Dp = if (contrast) 1.dp else 0.dp
    /** The border of a button that is off. Without more contrast it has none. */
    val offBorder: Dash? = if (contrast) Dash(Sizes.icOffButtonDash, Sizes.icOffButtonGap) else null
}
/** A dashed line: so long, then so far to the next. */
data class Dash(val length: Dp, val gap: Dp)

/** In milliseconds. */
fun MotionToken.time(reduced: Boolean): Int = if (reduced) reducedMs else ms
