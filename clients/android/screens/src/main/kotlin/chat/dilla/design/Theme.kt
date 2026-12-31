package chat.dilla.design

import android.content.Context
import android.content.res.Configuration
import android.content.res.Resources
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.TweenSpec
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.type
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
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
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
    /** Fills the place that [modifier] gives; one that is to be seen [whole] is as large as it can be there and not cut. What the picture is, the view around it says. */
    @Composable
    fun Picture(picture: PictureRef, modifier: Modifier, whole: Boolean)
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
/** Roboto's own height, of its size: what the phone's face draws for a line without any room added. */
private const val SYSTEM_HEIGHT = 1.17f
private val HIGHER_THAN_ITS_FONT = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None)
private fun fontHeight(family: TypeFamily) = when (family) { TypeFamily.SerifItalic -> SERIF_HEIGHT; TypeFamily.System -> SYSTEM_HEIGHT; TypeFamily.Mono -> MONO_HEIGHT }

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
            lineHeightStyle = if (scaled.line < scaled.size * fontHeight(family)) LOWER_THAN_ITS_FONT else HIGHER_THAN_ITS_FONT,
            // The words are English, but what people write runs as its first letter does.
            textDirection = TextDirection.Content,
            letterSpacing = tracking.em,
            fontWeight = FontWeight(weight),
            // People's words in the phone's own face (round 5), Dilla's in JetBrains Mono.
            fontFamily = when (family) { TypeFamily.SerifItalic -> Fonts.serifItalic; TypeFamily.System -> FontFamily.Default; TypeFamily.Mono -> Fonts.mono },
            fontStyle = if (serif) FontStyle.Italic else FontStyle.Normal,
            textAlign = align,
        )
    }
}

/**
 * A text of the design. It is shown whole, on as many lines as it takes, unless [shorten] names a reason of T-410 to end it in
 * "…": then after [maxLines], and at a larger text not before the lines that T-410 gives it. A style in capitals only draws
 * them: a screen reader gets the text as it is written, and does not spell it. Nor does it get the signs of [isolated]. Signs that
 * turn letters round are never drawn, whoever wrote them. [strong]: a name that was put in with [isolated] stands out.
 * [marks]: what else does, of the text as it is drawn.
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
    strong: Boolean = false,
    marks: ((String) -> List<AnnotatedString.Range<SpanStyle>>)? = null,
    onLayout: ((TextLayoutResult) -> Unit)? = null,
) {
    val shown = plainButIsolates(text)
    val said = plain(shown)
    val written = if (type.capitals || said != shown) Modifier.semantics { this.text = AnnotatedString(said) } else Modifier
    val losesMiddle = shorten == Shortening.Handle || (shorten == Shortening.File && Dilla.look.textFactor <= 1f)
    val standsOut = if (strong) shown.isolates().map { AnnotatedString.Range(SpanStyle(Colors.text, fontWeight = FontWeight.Bold), it.first, it.last + 1) } else marks?.invoke(shown).orEmpty()
    BasicText(
        text = AnnotatedString(if (type.capitals) shown.uppercase(Locale.ROOT) else shown, standsOut),
        modifier = modifier.then(written).then(if (shorten == null) Modifier else Modifier.semantics { mayShorten = true }),
        style = type.style(color, align),
        overflow = if (losesMiddle) TextOverflow.MiddleEllipsis else if (shorten == null || shorten == Shortening.File) TextOverflow.Clip else TextOverflow.Ellipsis,
        softWrap = !losesMiddle,
        maxLines = if (shorten != null && Dilla.look.textFactor > 1f) maxOf(maxLines, shorten.lines) else maxLines,
        onTextLayout = onLayout,
    )
}

/** For a text whose size is fixed on purpose: initials in their disc, an emoji in its cell. The sweep lists them by page. */
fun Modifier.fixedSize(): Modifier = semantics { hasFixedSize = true }

/** Over a list that goes on under it: what it hides comes into sight with the next pull, or when this goes. */
fun Modifier.floats(): Modifier = semantics { floats = true }

// What the sweep has to know of a text, and no reader hears: that "…" is right at its end, that it does not grow, and that a part may hide others.
val MayShorten = SemanticsPropertyKey<Boolean>("MayShorten")
val HasFixedSize = SemanticsPropertyKey<Boolean>("HasFixedSize")
val Floats = SemanticsPropertyKey<Boolean>("Floats")
private var SemanticsPropertyReceiver.mayShorten by MayShorten
private var SemanticsPropertyReceiver.hasFixedSize by HasFixedSize
private var SemanticsPropertyReceiver.floats by Floats
