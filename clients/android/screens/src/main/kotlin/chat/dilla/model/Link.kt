package chat.dilla.model

/**
 * An address of http or https that may be drawn as a link and opened. There is no other way to one than [of], and what opens, [address],
 * is what is [shown]: only the https in front may have been left out by whoever wrote it.
 *
 * The desktop's `safe_link`: a real host, no name or password in front of it, no letters in it that pass for others, and no sign that
 * nobody sees or that turns the letters round. The links of a message come parsed from the shared core; this is no parser, only what
 * keeps a phone from ever drawing or opening one that breaks the rule.
 */
@JvmInline
value class Link private constructor(val shown: String) {
    val address: String get() = if (SCHEME.containsMatchIn(shown)) shown else "https://$shown"
    /** Where it leads, for a line that has no room for all of it. */
    val host: String get() = checkNotNull(WEB.matchEntire(shown)).groupValues[1]
    override fun toString() = "Link(${shown.length})"

    companion object {
        /** Null for what may only stand there as a text. */
        fun of(written: String): Link? = if (written.hasUnseen() || !WEB.matches(written)) null else Link(written)
    }
}

private fun String.hasUnseen(): Boolean {
    var at = 0
    while (at < length) {
        val sign = codePointAt(at)
        if (Character.isISOControl(sign) || Character.isWhitespace(sign) || Character.getType(sign) == Character.FORMAT.toInt() || sign in UNSEEN || sign in TAGS) return true
        at += Character.charCount(sign)
    }
    return false
}
/** Line and paragraph separators and the fillers that are drawn as nothing. */
private val UNSEEN = setOf(0x2028, 0x2029, 0x34F, 0x115F, 0x1160, 0x180E, 0x2800, 0x3164, 0xFFA0) + (0x206A..0x206F)
private val TAGS = 0xE0000..0xE007F
private val SCHEME = Regex("^https?://", RegexOption.IGNORE_CASE)
/** With its scheme, or a host with a dot in it. The first group is the host. */
private val WEB = Regex("""(?:(?=https?://)https?://|(?!https?://)(?=[a-z0-9-]+\.))([a-z0-9][a-z0-9.-]*|\[[0-9a-f:.]+])(?::[0-9]+)?(?:[/?#].*)?""", RegexOption.IGNORE_CASE)
