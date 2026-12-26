package chat.dilla.design

import androidx.compose.ui.Alignment
import androidx.compose.ui.text.SpanStyle
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.foundation.layout.size
import androidx.compose.ui.input.key.type
import android.content.Context
import android.content.res.Configuration
import android.content.res.Resources
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.TweenSpec
import androidx.compose.animation.core.tween
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.semantics.SemanticsPropertyKey
import androidx.compose.ui.semantics.SemanticsPropertyReceiver
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import chat.dilla.model.PictureRef
import java.util.Locale

/** Paints pictures, videos and photos of people. The app has one, the gallery a stand-in. */
interface PictureSource {
    /** Fills the place that [modifier] gives. What the picture is, the view around it says. */
    @Composable
    fun Picture(picture: PictureRef, modifier: Modifier)
}

private val LocalLook = staticCompositionLocalOf<LookSettings> { error("no DillaTheme around this view") }
private val LocalPalette = staticCompositionLocalOf<Palette> { error("no DillaTheme around this view") }
private val LocalLengths = staticCompositionLocalOf<Lengths> { error("no DillaTheme around this view") }
private val LocalPictures = staticCompositionLocalOf<PictureSource> { error("no DillaTheme around this view") }

/** What the theme gives the views inside it. */
object Dilla {
    val look: LookSettings @Composable @ReadOnlyComposable get() = LocalLook.current
    val colors: Palette @Composable @ReadOnlyComposable get() = LocalPalette.current
    val lengths: Lengths @Composable @ReadOnlyComposable get() = LocalLengths.current
    val pictures: PictureSource @Composable @ReadOnlyComposable get() = LocalPictures.current

    /** How long a movement takes, in milliseconds: 0 where it only appears. */
    @Composable
    @ReadOnlyComposable
    fun time(motion: MotionToken): Int = motion.time(look.reducedMotion)

    /** The movement, on the design's one curve. */
    @Composable
    @ReadOnlyComposable
    fun <T> tween(motion: MotionToken): TweenSpec<T> = TweenSpec(time(motion), easing = Curve)
}
private val Curve = Motion.curve.run { CubicBezierEasing(x1, y1, x2, y2) }

/** Around every screen. The gallery and the tests give a [look] of their own. */
@Composable
fun DillaTheme(look: LookSettings = systemLook(), pictures: PictureSource, content: @Composable () -> Unit) {
    CompositionLocalProvider(
        LocalLook provides look,
        LocalPalette provides remember(look.contrast) { Palette(look.contrast) },
        LocalLengths provides remember(look.contrast) { Lengths(look.contrast) },
        LocalPictures provides pictures,
        // The words are English, so their plurals, their numbers and their direction are too, whatever the phone speaks.
        LocalResources provides englishResources(),
        LocalLayoutDirection provides LayoutDirection.Ltr,
        content = content,
    )
}

@Composable
private fun englishResources(): Resources {
    val context: Context = LocalContext.current
    val configuration = LocalConfiguration.current
    return remember(context, configuration) { context.createConfigurationContext(Configuration(configuration).apply { setLocale(Locale.ENGLISH) }).resources }
}

/** How high the fonts are of themselves, in parts of their size. */
private const val MONO_HEIGHT = 1.32f
private const val SERIF_HEIGHT = 1.36f
private val HIGHER_THAN_ITS_FONT = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None)
/** Without this, Compose gives the first and the last line the height of the font, and only those between them their own. */
private val LOWER_THAN_ITS_FONT = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.Both, LineHeightStyle.Mode.Tight)

/** The style at the text size of the theme. It is measured in dp and turned into sp, so that the phone's own factor falls out. */
@Composable
@ReadOnlyComposable
fun TypeToken.style(color: Color = Color.Unspecified, align: TextAlign = TextAlign.Unspecified): TextStyle {
    val scaled = at(Dilla.look.textFactor)
    val serif = family == TypeFamily.SerifItalic
    return with(LocalDensity.current) {
        TextStyle(
            color = color,
            fontSize = scaled.size.dp.toSp(),
            // In em: Compose turns a line in sp into pixels by the ratio of two sp values, which Android's own curve for large text bends.
            lineHeight = (scaled.line / scaled.size).em,
            // As the design's browser draws it: the text in the middle of its line, the first and the last included.
            lineHeightStyle = if (scaled.line < scaled.size * (if (serif) SERIF_HEIGHT else MONO_HEIGHT)) LOWER_THAN_ITS_FONT else HIGHER_THAN_ITS_FONT,
            // The words are English, but what people write runs as its first letter does.
            textDirection = TextDirection.Content,
            letterSpacing = tracking.em,
            fontWeight = FontWeight(weight),
            fontFamily = if (serif) Fonts.serifItalic else Fonts.mono,
            fontStyle = if (serif) FontStyle.Italic else FontStyle.Normal,
            textAlign = align,
        )
    }
}

/**
 * A text of the design. It is shown whole, on as many lines as it takes, unless [shorten] names a reason of T-410 to end it in
 * "…": then after [maxLines], and at a larger text not before the lines that T-410 gives it. A style in capitals only draws
 * them: a screen reader gets the text as it is written, and does not spell it. Nor does it get the signs of [isolated].
 */
@Composable
fun DillaText(
    text: String,
    type: TypeToken,
    modifier: Modifier = Modifier,
    color: Color = Dilla.colors.textBody,
    align: TextAlign = TextAlign.Unspecified,
    shorten: Shortening? = null,
    maxLines: Int = shorten?.lines ?: Int.MAX_VALUE,
    strong: String? = null,
    onLayout: ((TextLayoutResult) -> Unit)? = null,
) {
    val written = if (type.capitals || text.any { it in ISOLATES }) Modifier.semantics { this.text = AnnotatedString(text.withoutIsolates()) } else Modifier
    val at = if (strong == null) -1 else text.indexOf(strong)
    val standsOut = if (strong == null || at < 0) emptyList() else listOf(AnnotatedString.Range(SpanStyle(Colors.text, fontWeight = FontWeight.Bold), at, at + strong.length))
    BasicText(
        text = AnnotatedString(if (type.capitals) text.uppercase(Locale.ROOT) else text, standsOut),
        modifier = modifier.then(written).then(if (shorten == null) Modifier else Modifier.semantics { mayShorten = true }),
        style = type.style(color, align),
        overflow = if (shorten == null) TextOverflow.Clip else TextOverflow.Ellipsis,
        maxLines = if (shorten != null && Dilla.look.textFactor > 1f) maxOf(maxLines, shorten.lines) else maxLines,
        onTextLayout = onLayout,
    )
}

/** For a text whose size is fixed on purpose: initials in their disc, an emoji in its cell. The sweep lists them by page. */
fun Modifier.fixedSize(): Modifier = semantics { hasFixedSize = true }

// What the sweep has to know of a text, and no reader hears: that "…" is right at its end, and that it does not grow.
val MayShorten = SemanticsPropertyKey<Boolean>("MayShorten")
val HasFixedSize = SemanticsPropertyKey<Boolean>("HasFixedSize")
private var SemanticsPropertyReceiver.mayShorten by MayShorten
private var SemanticsPropertyReceiver.hasFixedSize by HasFixedSize

private const val FIRST_STRONG_ISOLATE = '\u2068'
private const val POP_ISOLATE = '\u2069'
/** All signs that turn letters round. In a text of a person they would end its place in the line, and turn what stands after it. */
private val TURNS = ('\u202A'..'\u202E') + ('\u2066'..'\u2069') + listOf('\u200E', '\u200F', '\u061C')
private val ISOLATES = charArrayOf(FIRST_STRONG_ISOLATE, POP_ISOLATE)

/** A name or a text of somebody within a line of ours: it runs in its own direction and does not turn what stands around it. */
fun isolated(text: String): String = "$FIRST_STRONG_ISOLATE${text.filterNot { it in TURNS }}$POP_ISOLATE"

/** What somebody wrote, with who it was in front. */
fun written(author: String?, text: String): String = if (author == null) isolated(text) else "${isolated(author)}: ${isolated(text)}"

/** For what is said and not drawn: a reader has no use for the signs of [isolated]. */
fun String.withoutIsolates(): String = filterNot { it in ISOLATES }
