package chat.dilla.design

/** A text style at one text size of the phone, in sp of the normal size: nothing scales it again. */
data class ScaledType(val size: Float, val line: Float)

/**
 * The style where the phone's texts are [factor] times their normal size. It never goes above its largest size, and its line
 * moves along between the two that the design gives. A style of 12 or less never goes under its own size.
 */
fun TypeToken.at(factor: Float): ScaledType {
    steps?.let { return it.at(this, factor) }
    val least = if (size <= SMALL) size else 0f
    val scaled = (size * factor).coerceIn(least, largestSize)
    val way = (scaled - size) / (largestSize - size)
    return ScaledType(scaled, if (way < 0) line * scaled / size else line + (largestLine - line) * way)
}
private const val SMALL = 12f

/**
 * A style of round 5, drawn at three sizes (0.85, 1.0 and 1.3): between them it goes in a straight line, under the smallest in
 * proportion, never under 11 in JetBrains Mono; above the large one it grows with the phone's factor up to its largest, its
 * lines 1.3 times its size.
 */
private fun TypeSteps.at(style: TypeToken, factor: Float): ScaledType = when {
    factor <= SMALLEST_FACTOR -> {
        val size = smallestSize * factor / SMALLEST_FACTOR
        val floor = if (style.family == TypeFamily.Mono) minOf(MONO_FLOOR, smallestSize) else 0f
        ScaledType(size.coerceAtLeast(floor), smallestLine * size.coerceAtLeast(floor) / smallestSize)
    }
    factor <= 1f -> between(factor, SMALLEST_FACTOR, 1f, smallestSize, smallestLine, style.size, style.line)
    factor <= LARGE_FACTOR -> between(factor, 1f, LARGE_FACTOR, style.size, style.line, largeSize, largeLine)
    else -> (largeSize * factor / LARGE_FACTOR).coerceAtMost(style.largestSize).let { ScaledType(it, maxOf(largeLine, it * AX_LINE)) }
}
private fun between(factor: Float, from: Float, to: Float, size0: Float, line0: Float, size1: Float, line1: Float): ScaledType {
    val way = (factor - from) / (to - from)
    return ScaledType(size0 + (size1 - size0) * way, line0 + (line1 - line0) * way)
}
/** The phone's text sizes at which round 5 draws its smallest and its large step. */
const val SMALLEST_FACTOR = 0.85f
const val LARGE_FACTOR = 1.3f
private const val MONO_FLOOR = 11f
private const val AX_LINE = 1.3f

/** The texts that may end in "…" by design, and after how many lines at a larger text: T-410, and for names its board, which draws three. Any other text is shown whole. */
enum class Shortening(val lines: Int) {
    Name(lines = 3), Preview(lines = 2), Header(lines = 1),
    /** Names under the title of a page. */
    About(lines = 2),
    /** Two people of one name can have handles that differ only at the end: it loses its middle. */
    Handle(lines = 1),
    /** The name of a file ends in what it really is: one line loses its middle, and a larger text shows the whole. */
    File(lines = Int.MAX_VALUE),
}
