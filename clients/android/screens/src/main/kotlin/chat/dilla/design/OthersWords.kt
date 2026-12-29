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
 * The name of a file, as the desktop's `safe_name` has it: no signs that turn it, no controls, `_` for what divides a path, and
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
    val ending = if (dot > 0 && clean.length - dot <= LONGEST_ENDING) clean.substring(dot) else ""
    val whole = if (clean.bytes() <= MOST_BYTES) clean else clean.dropLast(ending.length).cutToBytes(MOST_BYTES - ending.bytes()).trimEnd() + ending
    return whole.withoutDotInFront().ifEmpty { unnamed }
}

private fun cleanName(name: String) = name.filterNot { it in TURNS || it.isISOControl() }.map { if (it == '/' || it == '\\') '_' else it }.joinToString("").trim { it.isWhitespace() }
private fun String.withoutDotInFront() = trimStart { it == '.' || it.isWhitespace() || it.category == CharCategory.FORMAT }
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
