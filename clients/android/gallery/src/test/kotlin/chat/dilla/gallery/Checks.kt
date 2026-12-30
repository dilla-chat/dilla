package chat.dilla.gallery

import android.graphics.Bitmap
import androidx.compose.runtime.key
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.isSpecified
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.isSpecified
import chat.dilla.design.Floats
import chat.dilla.design.HasFixedSize
import chat.dilla.design.MayShorten
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.TypeToken
import chat.dilla.design.at
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

private val CONTROLS = listOf(SemanticsActions.OnClick, SemanticsActions.OnLongClick, SemanticsActions.SetText, SemanticsActions.SetProgress)
/** What can be tapped, typed in or moved, also when a screen reader does not find it. A link inside a text is as high as its line: no size is asked of it. */
private val Shown.controls: List<SemanticsNode> get() = parts.filter { node -> CONTROLS.any { it in node.config } && node.config.none { it.key.name == "LinkTestMarker" } }
/** How a part is called in a finding. */
private val SemanticsNode.called: String get() = speech().joinToString().ifEmpty { "a control without a name" }.let { "\"$it\"" }
internal val SemanticsNode.hasNoRoom: Boolean get() = size.width == 0 || size.height == 0

private class Text(val node: SemanticsNode, val words: String, val layout: TextLayoutResult)
/** Every text that is not blank, also inside of a control. */
private val Shown.texts: List<Text>
    get() = parts.filter { SemanticsActions.GetTextLayoutResult in it.config }.mapNotNull { node ->
        val words = (node.config.getOrNull(SemanticsProperties.EditableText)?.text ?: node.config.getOrNull(SemanticsProperties.Text)?.joinToString { it.text }).orEmpty()
        val layout = mutableListOf<TextLayoutResult>().also { node.config[SemanticsActions.GetTextLayoutResult].action?.invoke(it) }.firstOrNull()
        if (layout == null || words.isBlank()) null else Text(node, words, layout)
    }

/**
 * Text is whole, or ends in an ellipsis where its component says that it may ([MayShorten]), after enough to tell what it was. What a
 * field holds scrolls.
 */
val noTextIsCut = Check { shown ->
    val squeezed = shown.parts.filter { it.hasNoRoom && it.speech().isNotEmpty() }.map { "${it.called} has no room: it is ${(it.size.width / it.inDp).toInt()} x ${(it.size.height / it.inDp).toInt()}" }
    squeezed + shown.texts.filter { SemanticsActions.SetText !in it.node.config && !it.node.hasNoRoom }.mapNotNull { text ->
        val layout = text.layout
        when {
            text.node.isCut(text.node.place, text.node.boundsInRoot) -> "\"${text.words}\" is cut off by what is around it"
            !layout.isTooLong -> null
            MayShorten !in text.node.config || layout.layoutInput.overflow !in listOf(TextOverflow.Ellipsis, TextOverflow.MiddleEllipsis) -> "\"${text.words}\" is cut"
            layout.lettersShown < LEAST_LETTERS -> "\"${text.words}\" is shortened to ${layout.lettersShown} letters"
            else -> null
        }
    }
}
private const val LEAST_LETTERS = 3
private val TextLayoutResult.lettersShown: Int
    get() = layoutInput.text.text.take(getLineEnd(lineCount - 1, visibleEnd = true)).count { it.isLetterOrDigit() }

/** `hasVisualOverflow` says yes to any text that is narrower than its place could be, so this asks the lines. */
private val TextLayoutResult.isTooLong: Boolean
    get() = multiParagraph.didExceedMaxLines || size.height < multiParagraph.height - ROUNDING ||
        (0 until lineCount).any { getLineRight(it) - getLineLeft(it) > size.width + ROUNDING }

/**
 * Every text has the size of a style of the design at the phone's text size, and its lines: one that goes round the theme has not.
 * One that is marked with [HasFixedSize] is right in any size.
 */
val everyTextHasAStyle = Check { shown ->
    val styles = STYLES.map { it.at(shown.page.factor) }
    shown.texts.filter { HasFixedSize !in it.node.config }.mapNotNull { text ->
        val input = text.layout.layoutInput
        val sizes = listOf(input.style.fontSize) + input.text.spanStyles.map { it.item.fontSize }.filter { it.isSpecified }
        if (sizes.any { !it.isSp }) return@mapNotNull "\"${text.words}\" has no size of its own"
        fun TextUnit.shown() = with(input.density) { toPx() / density }
        val wrong = sizes.map { it.shown() }.firstOrNull { size -> styles.none { it.size.isAbout(size) } }
        if (wrong != null) return@mapNotNull "\"${text.words}\" is $wrong high, and no style is at text ${shown.page.factor}"
        val size = sizes.first().shown()
        val line = input.style.lineHeight.let { if (it.isEm) it.value * size else if (it.isSp) it.shown() else 0f }
        // Two styles meet in a size at different texts, such as body as designed and a tab's label at its largest, but not in their lines.
        if (styles.any { it.size.isAbout(size) && it.line.isAbout(line) }) null
        else "\"${text.words}\" is $size high in lines of ${(line * 10).roundToInt() / 10f}, and no style is at text ${shown.page.factor}"
    }
}
private fun Float.isAbout(other: Float) = abs(this - other) < 0.1f
private val STYLES: List<TypeToken> = Type.javaClass.methods.filter { it.returnType == TypeToken::class.java && it.parameterCount == 0 }.map { it.invoke(Type) as TypeToken }

/**
 * Every text is seen: within its place the window has a spot in the text's own colour. It asks what was painted, so it also finds what
 * lies under a plain ground, which neither a finger nor a screen reader notices. What it cannot tell:
 * - a text under another text of its colour counts as seen. Over a ground of its colour it is not: its place has to have a second colour too;
 * - of a text that is half covered it says nothing;
 * - it knows the colour that was asked for. A text that is drawn half transparent with its parent is reported: give it a colour instead;
 * - what a sheet covers in a part without semantics is left out, and so is a control without a text;
 * - what [Floats] hides of a list, or its shadow, counts only if no step of the walk shows it;
 * - an emoji has colours of its own: it counts as seen if its place is not all of one colour.
 */
val everyTextIsSeen = Check { shown ->
    val floating = shown.parts.filter { Floats in it.config }
    shown.texts.filterNot { it.node.hasNoRoom || it.node.isCleared }.mapNotNull { text ->
        val style = text.layout.layoutInput
        val colors = (listOf(style.style.color) + style.text.spanStyles.map { it.item.color }).filter { it.isSpecified }.ifEmpty { listOf(Color.Black) }.map { it.toArgb() }
        val finding = if (if (EMOJI_ALONE.matches(text.words)) shown.picture.hasSeveralColors(text.node.boundsInRoot) else shown.picture.has(colors, text.node.boundsInRoot) && (text.words.isBlank() || shown.picture.hasSeveralColors(text.node.boundsInRoot))) null else "\"${text.words}\" is not to be seen: something is painted over it"
        // Where something floats over it a pull brings it out, so another step has to show it. What does not scroll stays hidden.
        val isUnder = finding != null && text.node.scrolls() && floating.any { over -> over.boundsInRoot.inflate(over.layoutInfo.density.run { Sizes.shadowFloatingBlur.toPx() }).overlaps(text.node.boundsInRoot) && over.withAllBelow().none { it.id == text.node.id } }
        if (isUnder && !shown.opening) { shown.page.under[this to text.node.id] = "\"${text.words}\" is only ever seen under what floats over it"; null } else shown.orElsewhere(this, text.node, finding)
    }
}
/** A flag is two letters of its own kind, and a keycap a digit in a box. */
private val EMOJI_ALONE = Regex("""[^\p{L}\p{N}]*(?:\p{IsExtended_Pictographic}|[\x{1F1E6}-\x{1F1FF}]{2}|[0-9#*]\x{FE0F}?\x{20E3})[^\p{L}\p{N}]*""")
internal fun Bitmap.has(colors: List<Int>, place: Rect) = rows(place).any { row -> row.any { spot -> colors.any { it.isNear(spot) } } }
private fun Bitmap.hasSeveralColors(place: Rect): Boolean {
    val ground = rows(place).firstOrNull()?.first() ?: return false
    return rows(place).any { row -> row.any { it != ground } }
}
/** What was painted at [place], line by line. The array is the same each time. */
private fun Bitmap.rows(place: Rect): Sequence<IntArray> {
    val (left, top) = max(0, place.left.toInt()) to max(0, place.top.toInt())
    val (across, down) = min(width, place.right.toInt()) - left to min(height, place.bottom.toInt()) - top
    if (across <= 0 || down <= 0) return emptySequence()
    val row = IntArray(across)
    return (0 until down).asSequence().map { y -> row.also { getPixels(it, 0, across, left, top + y, across, 1) } }
}
/** The edges of a letter are mixed with its ground, and a small one is little more than edges. */
private fun Int.isNear(other: Int): Boolean = listOf(16, 8, 0).all { abs((this shr it and 0xFF) - (other shr it and 0xFF)) <= 24 }

/** Nothing that is read or tapped stands under the clock where a page begins, or under the line for gestures where it ends. */
val nothingStandsInTheBars = Check(atEnd = { shown -> shown.inTheBars(atStart = false) }) { shown -> if (shown.atStart) shown.inTheBars(atStart = true) else emptyList() }
private fun Shown.inTheBars(atStart: Boolean): List<String> {
    val controls = controls.map { it.id }.toSet()
    return parts.filter { it.id in controls || SemanticsProperties.Text in it.config || SemanticsProperties.ContentDescription in it.config }.mapNotNull { node ->
        val seen = node.boundsInRoot
        val screen = node.top().size.height
        val (status, line) = Bars.STATUS * node.inDp to screen - Bars.NAVIGATION * node.inDp
        // A list goes on beyond the other end, and one behind a sheet, which nobody can scroll, beyond both.
        val down = node.isIn(SemanticsProperties.VerticalScrollAxisRange)
        val above = (!down || atStart && !node.isCleared) && seen.top < status - ROUNDING
        val below = (!down || !atStart && !node.isCleared) && seen.bottom > line + ROUNDING
        // A picture that is a button, or a tab whose ground goes on to the edge, may reach into a bar: what counts is that a finger finds enough of it outside.
        val enough = node.id in controls && min(seen.bottom, line) - max(seen.top, status) >= Sizes.touchTarget.value * node.inDp - ROUNDING
        when {
            seen.isEmpty || enough || node.speech().isEmpty() && node.id !in controls -> null
            above -> "${node.called} stands under the clock"
            below -> "${node.called} stands under the line for gestures"
            else -> null
        }
    }
}

/**
 * A tap works on [Sizes.touchTarget] in both directions, on the control or around it; a screen reader finds it too, and nothing else
 * that it stops at lies over it. What no finger reaches, because a sheet covers it, and no reader finds either is out of the page.
 */
val everyTargetIsLarge = Check { shown ->
    val controls = shown.controls.associateBy { it.id }
    val stops = shown.stops.associateBy { it.id }
    shown.controls.mapNotNull { node ->
        // Compose would also take a tap from beyond the edge of the screen.
        fun tapped(at: Offset) = if (at in node.top().place) node.met(Met.Finger, at).lastOrNull()?.isIn(controls.keys) else null
        // How far a tap works from this point to both sides, in dp, and which control ends it.
        fun reach(from: Offset, x: Float, y: Float): Pair<Float, Int?> {
            var length = 0f
            var other: Int? = null
            for (way in listOf(-1, 1)) for (step in 1..FINEST * Sizes.touchTarget.value.toInt()) {
                val far = way * step * node.inDp / FINEST
                val hit = tapped(from + Offset(x * far, y * far))
                if (hit != node.id) { other = other ?: hit; break }
                length += 1f / FINEST
            }
            return length to other
        }
        // One that is large enough and that the edge of its list cuts can be scrolled whole: a step of the walk may leave it a little short at both ends.
        val least = Sizes.touchTarget.value - if (node.scrolls() && node.size.height >= Sizes.touchTarget.value * node.inDp && node.boundsInRoot.height < node.size.height - ROUNDING) 2 else 1
        val reached = node.points().asSequence().filter { tapped(it) == node.id }
        if (node.id !in stops) return@mapNotNull if (reached.none() || node.hasTwin()) null else "a finger finds ${node.called}, a screen reader does not"
        val tries = reached.map { reach(it, 1f, 0f) to reach(it, 0f, 1f) }
        var best: Pair<Pair<Float, Int?>, Pair<Float, Int?>>? = null
        for (now in tries) {
            if (best == null || minOf(now.first.first, now.second.first) > minOf(best.first.first, best.second.first)) best = now
            if (minOf(best.first.first, best.second.first) >= least) break
        }
        // The middle and halfway to each corner. A sign in the middle of a picture, or a badge in the corner of a button, is all right.
        val covers = listOf(0.5f to 0.5f, 0.25f to 0.25f, 0.75f to 0.25f, 0.25f to 0.75f, 0.75f to 0.75f).map { (x, y) ->
            node.met(Met.Reader, Offset(node.place.left + node.place.width * x, node.place.top + node.place.height * y)).lastOrNull()?.isIn(stops.keys)?.let(stops::getValue)
                ?.takeIf { over -> over.id != node.id && over.speech().isNotEmpty() && over.above().none { it.id == node.id } && node.above().none { it.id == over.id } }
        }
        val cover = covers.first().takeIf { covers.count { it != null } >= MOST_POINTS }
        shown.orElsewhere(this, node, when {
            node.hasNoRoom -> "${node.called} has no room: it is drawn ${(node.size.width / node.inDp).toInt()} x ${(node.size.height / node.inDp).toInt()}"
            cover != null -> "${node.called} is covered by ${cover.called}"
            best == null -> "${node.called} cannot be tapped"
            minOf(best.first.first, best.second.first) >= least -> null
            else -> "${node.called} can be tapped on ${best.first.first.roundToInt()} x ${best.second.first.roundToInt()} only" +
                (best.first.second ?: best.second.second)?.let { ", beside ${controls.getValue(it).called}" }.orEmpty()
        })
    }
}
/** Steps to a dp. */
private const val FINEST = 2
/** Of the five points: so many taken, the middle among them, is covered. */
private const val MOST_POINTS = 3

/** A sign alone (‹ or ×) is no name, nor is what a person typed the name of its field, nor "Off" that of a switch. */
val everyControlIsNamed = Check { shown ->
    val stops = shown.stops.map { it.id }.toSet()
    shown.controls.filter { node -> node.id in stops && node.speech(alone = true).none { NAME.containsMatchIn(it) } }
        .map { "a control has no name, at ${(it.positionInRoot.x / it.inDp).toInt()}, ${(it.positionInRoot.y / it.inDp).toInt()}: ${it.speech()}" }
}
private val NAME = Regex("""[\p{L}\p{N}\p{IsExtended_Pictographic}]""")

/** Android takes [MOST_ACTIONS] actions at one stop. With one more, the page goes down as soon as anything that helps to use the phone asks for the stop. */
val noStopHasTooManyActions = Check { shown ->
    shown.parts.mapNotNull { node -> node.config.getOrNull(SemanticsActions.CustomActions)?.size?.takeIf { it > MOST_ACTIONS }?.let { "${node.called} has $it actions, and Android takes $MOST_ACTIONS" } }
}
private const val MOST_ACTIONS = 32

/** Nothing stands beyond the side edges, except in a row that scrolls sideways and in a field, which does it with a long line. */
val nothingLeavesTheSides = Check { shown ->
    shown.parts.filterNot { it.size.width == 0 || it.isIn(SemanticsProperties.HorizontalScrollAxisRange) || it.isIn(SemanticsProperties.EditableText) }.mapNotNull { node ->
        val screen = node.top().size.width
        if (node.place.left >= -ROUNDING && node.place.right <= screen + ROUNDING) null
        else "${node.called} goes from ${(node.place.left / node.inDp).toInt()} to ${(node.place.right / node.inDp).toInt()}"
    }
}

/** What a page says, and how its controls stand, to tell two ids apart that show the same: then one of them misses what makes it another. */
class Likeness {
    private val said = mutableMapOf<String, MutableSet<String>>()
    val look = Check { shown ->
        if (!shown.opening && shown.page.factor == 1f) said.getOrPut(shown.page.id) { linkedSetOf() } += shown.parts.map { node -> TELLING.joinToString("|") { key -> node.config.getOrNull(key)?.toString().orEmpty() } }.filter { it.any(Char::isLetterOrDigit) }
        emptyList()
    }

    /** The ids of [family] that show the same, each with the first of them, without those in [allowed]; and what is allowed for nothing. */
    fun problems(family: List<String>, allowed: Map<Pair<String, String>, String>): List<String> {
        val alike = family.filter { it in said }.groupBy { said.getValue(it).toSet() }.values.flatMap { same -> same.drop(1).map { same.first() to it } }
        return alike.filter { it !in allowed }.map { (one, other) -> "$one and $other show the same: one misses what makes it another, or the pair needs a reason" } +
            allowed.keys.filter { (one, other) -> one in family && other in family && (one to other) !in alike }.map { (one, other) -> "$one and $other no longer show the same: take the pair off the list" }
    }
}
private val TELLING = listOf(
    SemanticsProperties.ContentDescription, SemanticsProperties.Text, SemanticsProperties.EditableText, SemanticsProperties.StateDescription, SemanticsProperties.ToggleableState,
    SemanticsProperties.Selected, SemanticsProperties.Disabled, SemanticsProperties.Error, SemanticsProperties.ProgressBarRangeInfo,
)

/** The texts of a page that do not grow with the phone's text, by the mark [HasFixedSize]: each needs its place on a list, so that the mark hides nothing. */
class FixedSizes {
    private val marked = mutableMapOf<String, MutableSet<String>>()
    val look = Check { shown ->
        for (text in shown.texts) if (HasFixedSize in text.node.config) marked.getOrPut(shown.page.id) { linkedSetOf() } += text.words
        emptyList()
    }

    /** The marked texts of [family] that [allowed] does not name for their id, and those it names that are not there. */
    fun problems(family: List<String>, allowed: Map<String, Set<String>>): List<String> = family.flatMap { id ->
        val (found, known) = marked[id].orEmpty() to allowed[id].orEmpty()
        (found - known).map { "$id: \"$it\" does not grow with the text, and the list of what may does not say so" } + (known - found).map { "$id: \"$it\" is on the list of what does not grow, and is not there" }
    }
}

/** The pages with something that [Floats], each needs its place on a list: what it covers of a list is no finding at once. At a larger text a page may have it that has none as designed. */
class Floating {
    private val pages = linkedSetOf<String>()
    val look = Check { shown ->
        if (shown.page.factor == 1f && shown.parts.any { Floats in it.config }) pages += shown.page.id
        emptyList()
    }
    fun problems(allowed: Set<String>): List<String> = (pages - allowed).map { "$it has something that floats, and the list does not say so" } + (allowed - pages).map { "$it has nothing that floats: take it off the list" }
}
