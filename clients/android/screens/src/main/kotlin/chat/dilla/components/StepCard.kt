package chat.dilla.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.GlowToken
import chat.dilla.design.Icons
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.TypeToken
import chat.dilla.design.Words
import chat.dilla.design.at
import kotlin.math.min

/** The light behind the top of a page. */
internal fun Modifier.glow(glow: GlowToken): Modifier = drawBehind {
    val (across, down) = glow.width * size.width to glow.height * size.height
    val light = Brush.radialGradient(0f to glow.color, glow.end to glow.edge, center = Offset.Zero, radius = across)
    clipRect { translate(glow.x * size.width, glow.y * size.height) { scale(1f, down / across, Offset.Zero) { drawCircle(light, across, Offset.Zero) } } }
}

/**
 * A page of the way in. It scrolls as a whole, also behind the keyboard; where there is room, a `Spacer(Modifier.weight(1f))` in
 * [content] pushes what follows it to the lower edge. [place]: where this step belongs. [onBack] is null where no way leads back.
 *
 * Another [title] is another page: it stands at its top, a reader is told of it, and is at the title, which [content] draws with [pageTitle].
 */
@Composable
fun OnboardingPage(place: String?, onBack: (() -> Unit)?, title: String, content: @Composable ColumnScope.() -> Unit) = key(title) { BoxWithConstraints(Modifier.fillMaxSize().background(Colors.ground).glow(Colors.glowOnboarding).safeDrawingPadding().semantics { paneTitle = title }) {
    // One column for all of it: a weight in a column that scrolls gives what is left of the page and never less than nothing, but a
    // column with a weight inside of it would be pressed into the height of the page.
    Column(Modifier.verticalScroll(rememberScrollState()).heightIn(min = maxHeight).padding(start = Sizes.marginForm, end = Sizes.marginForm, bottom = Sizes.buttonBelow)) {
        // The sign of the way back stands at the margin, its room for the finger reaches beyond.
        if (place != null) Row(Modifier.fillMaxWidth().heightIn(min = Sizes.touchTarget).offset(x = if (onBack == null) 0.dp else -Sizes.marginBanner), verticalAlignment = Alignment.CenterVertically) {
            if (onBack != null) BackButton(onBack)
            DillaText(place, Type.`interface`, Modifier.weight(1f), Dilla.colors.textQuiet)
        }
        content()
    }
} }

/** The title of a page, for a reader. It takes the focus as its page comes; a phone that is turned shows the same page, and moves nobody. */
@Composable
internal fun Modifier.pageTitle(): Modifier {
    val focus = remember { FocusRequester() }
    var isOld by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        if (!isOld) focus.requestFocus()
        isOld = true
    }
    return focusRequester(focus).focusable().semantics { heading() }
}

@Composable
internal fun Gap(height: Dp) = Spacer(Modifier.height(height))

/** How far along the way in this is: the words, and a mark for each step. */
@Composable
fun StepLine(step: Int, words: String, steps: Int = 4, modifier: Modifier = Modifier) = Row(modifier.fillMaxWidth(), Arrangement.spacedBy(Sizes.stepGap), Alignment.CenterVertically) {
    DillaText(words, Type.micro.copy(weight = Type.body.weight), Modifier.weight(1f), Dilla.colors.textQuiet)
    for (at in 1..steps) Box(
        Modifier.size(if (at == step) Sizes.stepMarkActive else Sizes.stepMark, Sizes.stepMarkHeight).background(if (at <= step) Colors.accent else Colors.controlEdge, CircleShape),
    )
}

/** What a step is about, and a sentence under it. */
@Composable
fun StepTitle(title: String, text: String?) {
    Gap(Sizes.formTitleTop)
    DillaText(title, Type.heading, Modifier.pageTitle(), Colors.text)
    if (text != null) DillaText(text, Type.body, Modifier.padding(top = Sizes.fieldLabelGap), Dilla.colors.textQuiet)
}

/** A quiet label with a line after it, or with [centred] one on each side. [accent]: it is one to look for. */
@Composable
fun SectionLine(text: String, modifier: Modifier = Modifier, centred: Boolean = false, accent: Boolean = false, type: TypeToken? = null) = Row(modifier.fillMaxWidth(), Arrangement.spacedBy(Sizes.rowGap), Alignment.CenterVertically) {
    val line = if (accent) Colors.accent else Dilla.colors.hairline
    if (centred) LineAcross(line)
    DillaText(text, type ?: if (accent) Type.micro.copy(weight = BOLD) else Type.micro.copy(weight = Type.body.weight), color = if (accent) Dilla.colors.accentSign else Dilla.colors.textQuiet)
    LineAcross(line)
}
@Composable
private fun RowScope.LineAcross(color: Color) = Box(Modifier.weight(1f).height(1.dp).background(color))

@Composable
fun Card(modifier: Modifier = Modifier, around: PaddingValues = PaddingValues(Sizes.cardPadding), content: @Composable ColumnScope.() -> Unit) {
    val shape = RoundedCornerShape(Sizes.radiusCard)
    Column(modifier.fillMaxWidth().background(Colors.surface, shape).border(1.dp, Dilla.colors.cardEdge, shape).padding(around), content = content)
}

/** A card that tells of something that went wrong, with a [text] on what it means. It stays until the person closes it. Without [warns], news: no yellow edge. */
@Composable
fun WarningCard(title: String, text: String, onClose: () -> Unit, modifier: Modifier = Modifier, warns: Boolean = true) {
    val shape = RoundedCornerShape(Sizes.radiusCard)
    Box(
        modifier.fillMaxWidth().clip(shape).background(Colors.surface).border(1.dp, Dilla.colors.cardEdge, shape)
            .drawWithContent { drawContent(); if (warns) drawRect(Colors.warn, size = Size(Sizes.bannerEdge.toPx(), size.height)) }.semantics { isTraversalGroup = true },
    ) {
        Column(Modifier.padding(Sizes.cardPadding).padding(end = Sizes.touchTarget - Sizes.cardPadding), Arrangement.spacedBy(Sizes.fieldGap)) {
            DillaText(title, Type.body.copy(weight = BOLD), Modifier.semantics { liveRegion = LiveRegionMode.Polite }, Colors.text)
            DillaText(text, Type.interfaceLarge, Modifier.semantics { traversalIndex = 2f }, Colors.textStrong)
        }
        // Its sign stands at the height of the first line, and it is read after that line.
        val line = Type.body.at(Dilla.look.textFactor).line.dp
        SignButton(Words.shellLightboxClose(), onClose, Modifier.align(Alignment.TopEnd).padding(top = Sizes.cardPadding + (line - Sizes.touchTarget) / 2).semantics { traversalIndex = 1f }) {
            Sign(Icons.close, Sizes.searchIcon, Colors.textStrong)
        }
    }
}

/** Half as strong as the tint of a row: the edge of the card says it already. */
private val CHOSEN = Colors.tintAccent.run { copy(alpha = alpha / 2) }

/** One of several to pick from. Put them in a `selectableGroup()`. */
@Composable
fun ChoiceCard(title: String, text: String, chosen: Boolean, onChoose: () -> Unit, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(Sizes.radiusCard)
    Row(
        modifier.fillMaxWidth().clip(shape).background(Colors.surface).then(if (chosen) Modifier.background(CHOSEN) else Modifier).border(1.dp, if (chosen) Colors.accent else Dilla.colors.cardEdge, shape)
            .selectable(chosen, null, Touch.raised(Sizes.radiusCard), role = Role.RadioButton, onClick = onChoose).padding(Sizes.choiceCardPadding),
        Arrangement.spacedBy(Sizes.pickRowGap),
    ) {
        // Beside the first line, also where that is higher than the ring.
        Box(Modifier.heightIn(min = if (Dilla.look.stacks) Type.body.largestLine.dp else 0.dp), Alignment.Center) {
            Box(Modifier.size(Sizes.radio).border(if (chosen) Sizes.radioRing else 1.dp, if (chosen) Colors.accent else Dilla.colors.controlEdge, CircleShape))
        }
        Column(Modifier.weight(1f), Arrangement.spacedBy(Sizes.rowPreviewGap)) {
            DillaText(title, Type.body.copy(weight = SEMI_BOLD), color = Colors.text)
            DillaText(text, Type.`interface`, color = Colors.textStrong)
        }
    }
}
