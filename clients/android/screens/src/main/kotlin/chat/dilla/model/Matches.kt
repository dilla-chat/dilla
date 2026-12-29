package chat.dilla.model

import java.text.Normalizer
import java.util.Locale

/**
 * Where [text] has what [query] looks for, as the engine finds it: each word of the query is the beginning of a word of the text, whether in capitals
 * or not, with accents or without.
 */
fun matches(text: String, query: String): List<IntRange> {
    val wanted = words(query).map { "${it.folded}" }.distinct()
    return words(text).mapNotNull { word -> wanted.filter { word.folded.startsWith(it) }.maxOfOrNull { it.length }?.let { word.from until word.ends[it - 1] } }
}
/** How many words the engine would look for. `clients/phone-core/cases/search-words.json` has examples and the rule, for both phones. */
fun wordsIn(query: String): Int = words(query).size

/** [folded]: as it is compared. [ends]: for each sign of that, where in the text it ends, with the accents that follow it. */
private class Word(val from: Int) {
    val folded = StringBuilder()
    val ends = mutableListOf<Int>()
}
private fun words(text: String): List<Word> = buildList {
    var word: Word? = null
    var at = 0
    while (at < text.length) {
        val sign = text.codePointAt(at)
        val end = at + Character.charCount(sign)
        if (sign.isAccent) word?.run { ends[ends.lastIndex] = end }
        else if (!sign.isInWord) word = null
        else {
            val now = word ?: Word(at).also { word = it; add(it) }
            for (each in sign.folded()) { now.folded.append(each); now.ends += end }
        }
        at = end
    }
}
/** One with a sign of its own. The engine leaves it out, and the word goes on. */
private val Int.isAccent: Boolean get() = this in 0x0300..0x036F || this in 0x1AB0..0x1AFF || this in 0x1DC0..0x1DFF || this in 0x20D0..0x20FF || this in 0xFE20..0xFE2F
/** Also the signs for vowels, which are no letters in many scripts. */
private val Int.isInWord: Boolean get() = Character.isAlphabetic(this) || Character.getType(this).toByte().let { it == Character.DECIMAL_DIGIT_NUMBER || it == Character.LETTER_NUMBER || it == Character.OTHER_NUMBER }
/** Accents are taken off the Latin letters only: what is one sign in another script stays it. */
private fun Int.folded(): String {
    val small = String(Character.toChars(this)).lowercase(Locale.ROOT)
    return if (this in 0xC0..0x24F || this in 0x1E00..0x1EFF) Normalizer.normalize(small, Normalizer.Form.NFD).filterNot { it.code.isAccent } else small
}
