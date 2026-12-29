package chat.dilla.model

import java.text.Normalizer

/**
 * Where [text] has what [query] looks for, as the engine finds it: each word of the query is the beginning of a word of the text, whether in capitals
 * or not, with accents or without.
 */
fun matches(text: String, query: String): List<IntRange> {
    val wanted = words(query).map { at -> folded(query, at) }.distinct()
    return words(text).mapNotNull { at ->
        val word = folded(text, at)
        wanted.filter { word.startsWith(it) }.maxOfOrNull { it.length }?.let { at.first until at.first + it }
    }
}
/** How many words the engine would look for. */
fun wordsIn(query: String): Int = words(query).size
private fun words(text: String): List<IntRange> = buildList {
    var from = -1
    for (at in 0..text.length) {
        val inWord = at < text.length && text[at].isLetterOrDigit()
        if (inWord && from < 0) from = at
        if (!inWord && from >= 0) { add(from until at); from = -1 }
    }
}
private fun folded(text: String, at: IntRange) = String(CharArray(at.last - at.first + 1) { text[at.first + it].folded() })
/** Only of the Latin letters: what is one sign in another script stays it. */
private fun Char.folded(): Char = lowercaseChar().let { if (it in '\u00E0'..'\u017F') Normalizer.normalize("$it", Normalizer.Form.NFD).first() else it }
