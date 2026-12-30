package chat.dilla.design

import androidx.compose.ui.semantics.SemanticsPropertyReceiver
import androidx.compose.ui.semantics.contentDescription

// What other people have written: names, texts, addresses and the names of their files. Each rule stands here once, for all components.

private const val FIRST_STRONG_ISOLATE = '\u2068'
private const val POP_ISOLATE = '\u2069'
/** All signs that turn letters round. In a text of a person they would end its place in the line, and turn what stands after it. */
private val TURNS = (('\u202A'..'\u202E') + ('\u2066'..'\u206F') + listOf('\u200E', '\u200F', '\u061C')).toSet()

private fun Char.isHarmful() = this in TURNS || (isISOControl() && this != '\n' && this != '\t')

/** Without the signs that turn letters and without controls. Letters that run from right to left and emoji of several parts stay whole. */
fun plain(text: String): String = if (text.none { it.isHarmful() }) text else text.filterNot { it.isHarmful() }

/** As [plain], for a text that is drawn and may hold what [isolated] gives: an isolate that nobody opened or closed is not from there. */
internal fun plainButIsolates(text: String): String {
    if (text.none { it.isHarmful() }) return text
    val open = mutableListOf<Int>()
    val kept = BooleanArray(text.length) { !text[it].isHarmful() }
    for ((at, sign) in text.withIndex()) when (sign) {
        FIRST_STRONG_ISOLATE -> open += at
        POP_ISOLATE -> open.removeLastOrNull()?.let { from ->
            kept[from] = true
            kept[at] = true
        }
    }
    return text.filterIndexed { at, _ -> kept[at] }
}

/** Where the names stand that [isolated] put into a text: found by their place, as a word of ours can be written like a name. */
internal fun String.isolates(): List<IntRange> = indices.filter { this[it] == FIRST_STRONG_ISOLATE }.mapNotNull { from -> indexOf(POP_ISOLATE, from).takeIf { it >= 0 }?.let { from..it } }

/** A name or a text of somebody within a line of ours: it runs in its own direction and does not turn what stands around it. */
fun isolated(text: String): String = "$FIRST_STRONG_ISOLATE${plain(text)}$POP_ISOLATE"

/** What somebody wrote, with who it was in front. */
fun written(author: String?, text: String): String = if (author == null) isolated(text) else "${isolated(author)}: ${isolated(text)}"

/** What a screen reader says of something: [plain], also where a name is in it. */
internal var SemanticsPropertyReceiver.spokenName: String
    get() = error("only to be set")
    set(value) { contentDescription = plain(value) }

/**
 * The name of a file, as the desktop's `safe_name` has it: no signs that turn it, none that nobody sees (the desktop's leaves those), no controls, `_` for what divides a path, and
 * at most 255 bytes. [unnamed] when nothing is left. "\u202Egnp.exe" would read as a picture otherwise.
 */
fun safeName(name: String, unnamed: String): String = cleanName(name).cutToBytes(MOST_BYTES).ifEmpty { unnamed }

/**
 * [safeName] for a file that is written: another app shows its name, and it is to be the same one. A dot in front would hide it, and goes with all that cannot be seen there, and a long name keeps its ending, which says what it is.
 * [unnamed] where nothing is left.
 */
fun fileName(name: String, unnamed: String): String {
    val clean = cleanName(name).withoutDotInFront()
    val dot = clean.lastIndexOf('.')
    // As one sees it: what is hidden in it does not make it longer.
    val ending = clean.substring(dot.coerceAtLeast(0)).seen().takeIf { dot > 0 && it.length <= LONGEST_ENDING }.orEmpty()
    val whole = if (clean.bytes() <= MOST_BYTES) clean else (if (ending.isEmpty()) clean else clean.substring(0, dot)).cutToBytes(MOST_BYTES - ending.bytes()).trimEnd() + ending
    return whole.withoutDotInFront().ifEmpty { unnamed }
}

private fun cleanName(name: String) = name.withoutHidden().filterNot { it in TURNS || it.isISOControl() }.map { if (it == '/' || it == '\\') '_' else it }.joinToString("").trim { it.isWhitespace() }
private fun String.withoutDotInFront() = trimStart { it == '.' || it.isWhitespace() || it.category == CharCategory.FORMAT }
/** Signs that nobody sees, as they could carry a text of their own. Those that make a word or an emoji what it is stay: [MAKERS], and the letters of a flag as far as they are one. */
private fun String.withoutHidden(): String {
    if (all { it in ' '..'~' }) return this
    val signs = codePoints().toArray()
    val kept = StringBuilder(length)
    var at = 0
    while (at < signs.size) {
        val sign = signs[at]
        if (sign.isKept()) kept.appendCodePoint(sign)
        at++
        if (sign == BLACK_FLAG) {
            var end = at
            while (end < signs.size && signs[end] in FLAG_LETTERS) end++
            if (end - at in 3..6 && signs.getOrNull(end) == END_OF_FLAG) while (at <= end) kept.appendCodePoint(signs[at++])
        }
    }
    return kept.toString()
}
private fun Int.isKept() = this in MAKERS || !(HIDDEN.any { this in it } || (Character.getType(this) == Character.FORMAT.toInt() && this !in SEEN))
/** Joiner, non-joiner, and whether a sign is drawn as a text or as an emoji. */
private val MAKERS = setOf(0x200D, 0x200C, 0xFE0E, 0xFE0F)
/** They have the kind of the hidden ones, and are drawn: signs of Arabic, Syriac and Kaithi that stand around a number. */
private val SEEN = (0x0600..0x0605).toSet() + setOf(0x06DD, 0x070F, 0x0890, 0x0891, 0x08E2, 0x110BD, 0x110CD)
/** Of another kind, and not drawn either: fillers, the other selectors, and what Unicode keeps free for such signs. */
private val HIDDEN = listOf(0x034F..0x034F, 0x115F..0x1160, 0x17B4..0x17B5, 0x180B..0x180F, 0x2060..0x206F, 0x3164..0x3164, 0xFE00..0xFE0F, 0xFFA0..0xFFA0, 0xFFF0..0xFFFB, 0xE0000..0xE0FFF)
private const val BLACK_FLAG = 0x1F3F4
private val FLAG_LETTERS = (0xE0030..0xE0039).toSet() + (0xE0061..0xE007A)
private const val END_OF_FLAG = 0xE007F
private fun String.seen() = filterNot { it.code in MAKERS }
private fun String.bytes() = toByteArray().size
/** Never a half of a sign. */
private fun String.cutToBytes(most: Int): String {
    var bytes = 0
    var end = 0
    while (end < length) {
        val sign = codePointAt(end)
        bytes += when { sign < 0x80 -> 1; sign < 0x800 -> 2; sign < 0x10000 -> 3; else -> 4 }
        if (bytes > most) break
        end += Character.charCount(sign)
    }
    return substring(0, end)
}
/** With its dot, in characters. What is longer is no ending. */
private const val LONGEST_ENDING = 16
private const val MOST_BYTES = 255
