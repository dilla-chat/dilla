package chat.dilla.design

import androidx.compose.ui.graphics.Color
import java.util.Locale

// The rule of the desktop (avatar.rs), so that a person looks the same on both. It counts code points, not Chars.

/** The ground behind the initials: FNV-1a over `avatar58:` and the name, one step for each code point. */
fun avatarGround(name: String): Color {
    var hash = AFTER_PREFIX
    name.codePoints().forEach { hash = (hash xor it.toUInt()) * PRIME }
    return Colors.avatarGrounds[(hash % Colors.avatarGrounds.size.toUInt()).toInt()]
}
/** FNV-1a's hash after `avatar58:`. */
private const val AFTER_PREFIX = 1_803_007_137u
private const val PRIME = 16_777_619u

/** The first letters of the first two words, or the first two of the only one. */
fun initialsOf(name: String): String {
    val words = name.map { if (it.isWhitespace()) ' ' else it }.joinToString("").split(' ').filter { it.isNotEmpty() }
    val initials = if (words.size > 1) words[0].first(1) + words[1].first(1) else words.firstOrNull().orEmpty().first(2)
    return initials.uppercase(Locale.ROOT)
}
private fun String.first(codePoints: Int): String = substring(0, offsetByCodePoints(0, minOf(codePoints, codePointCount(0, length))))
