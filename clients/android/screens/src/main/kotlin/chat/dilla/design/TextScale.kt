package chat.dilla.design

/** A text style at one text size of the phone, in sp of the normal size: nothing scales it again. */
data class ScaledType(val size: Float, val line: Float)

/**
 * The style where the phone's texts are [factor] times their normal size. It never goes above its largest size, and its line
 * moves along between the two that the design gives. A style of 12 or less never goes under its own size.
 */
fun TypeToken.at(factor: Float): ScaledType {
    val least = if (size <= SMALL) size else 0f
    val scaled = (size * factor).coerceIn(least, largestSize)
    val way = (scaled - size) / (largestSize - size)
    return ScaledType(scaled, if (way < 0) line * scaled / size else line + (largestLine - line) * way)
}
private const val SMALL = 12f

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
