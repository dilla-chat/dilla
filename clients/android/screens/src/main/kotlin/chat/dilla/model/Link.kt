package chat.dilla.model

/**
 * An address that may be drawn as a link and opened: a page of http or https, or one address to write a letter to. There is no other way to one
 * than [of], and what opens, [address], is what is [shown]: only the https in front may have been left out by whoever wrote it.
 *
 * The desktop's `safe_link`: a real host, no name or password in front of it, no letters in it that pass for others, no sign that nobody
 * sees or that turns the letters round, and nothing after the address of a letter, as that could put a file into it. The links of a message
 * come parsed from the shared core; this is no parser, only what keeps a phone from ever drawing or opening one that breaks the rule.
 */
@JvmInline
value class Link private constructor(val shown: String) {
    val address: String
        get() = LETTER.matchEntire(shown)?.let { "mailto:${it.groupValues[1]}" } ?: if (SCHEME.containsMatchIn(shown)) shown else "https://$shown"
    /** Where it leads, for a line that has no room for all of it. */
    val host: String get() = LETTER.matchEntire(shown)?.groupValues?.get(2) ?: checkNotNull(WEB.matchEntire(shown)).groupValues[1]
    override fun toString() = "Link(${shown.length})"

    companion object {
        /** Null for what may only stand there as a text. */
        fun of(written: String): Link? = if (written.hasUnseen() || !(WEB.matches(written) || LETTER.matches(written))) null else Link(written)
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

// Both cases are written out. An engine that ignores the case may take a long s and the sign of Kelvin for s and k as well.
/** What stands between two dots of a host. */
private const val PART = "[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?"
private const val HTTP = "[Hh][Tt][Tt][Pp][Ss]?://"
private val SCHEME = Regex("^$HTTP")
/**
 * With its scheme, or a host with a dot and a letter in it: numbers alone would be drawn turned round before Hebrew or Arabic letters.
 * The first group is the host.
 */
private val WEB = Regex("""(?:$HTTP|(?!$HTTP)(?=[0-9.-]*[A-Za-z])(?=[A-Za-z0-9-]+\.))([A-Za-z0-9][A-Za-z0-9.-]*|\[[0-9A-Fa-f:.]+])(?::[0-9]+)?(?:[/?#].*)?""")
/** One address, whole and in its second group the domain. It holds no percent sign: a mail app reads %2C as a comma, and then there are two. */
private val LETTER = Regex("""[Mm][Aa][Ii][Ll][Tt][Oo]:([A-Za-z0-9._+-]+@([A-Za-z0-9](?:[A-Za-z0-9.-]*[A-Za-z0-9])?))""")

/**
 * The instance that an invite or an address leads to, as a person has to see it before anything is sent there. Its name is drawn in ASCII
 * alone: one that only looks like another ("аpple.com" with a Cyrillic letter) is there in the form that shows it ("xn--pple-43d.com"),
 * which the shared core gives. This is no parser: it keeps a phone from ever showing, and so from asking, one that breaks the rule.
 */
@JvmInline
value class Host private constructor(val shown: String) {
    /** The name alone, as an instance calls itself. */
    val name: String get() = shown.replace(PORT, "")
    override fun toString() = "Host(${shown.length})"

    companion object {
        /** Null for what leads nowhere, or could be taken for another. */
        fun of(name: String): Host? = HOST.matchEntire(name)?.takeIf { it.groupValues[1].isEmpty() || it.groupValues[1].toIntOrNull() in PORTS }?.let { Host(name) }
    }
}
/** Its first group is the port. */
private val HOST = Regex("""(?:$PART(?:\.$PART)*|\[[0-9A-Fa-f:.]+])(?::([0-9]+))?""")
private val PORTS = 1..65535
private val PORT = Regex(":[0-9]+$")
