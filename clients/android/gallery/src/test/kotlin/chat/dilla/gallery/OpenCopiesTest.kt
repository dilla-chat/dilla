package chat.dilla.gallery

import chat.dilla.design.safeName
import chat.dilla.model.OpenCopies
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** Of a decrypted file nothing is left on the phone once its reason is over. */
class OpenCopiesTest {
    @get:Rule val phone = TemporaryFolder()
    private val folder get() = File(phone.root, "open")
    private fun left() = folder.walkTopDown().filter { it.isFile }.map { it.readText() }.toList().sorted()

    @Test fun nothingIsLeftOfARemovedMessage() {
        val copies = OpenCopies(folder)
        copies.put("a", "map.webp", "the map".toByteArray())
        copies.put("a", "map.webp", "another map".toByteArray())
        copies.put("b", "key.webp", "the key".toByteArray())
        assertEquals(listOf("another map", "the key", "the map"), left())
        copies.remove("a")
        assertEquals(listOf("the key"), left())
        assertEquals("not even its folder", 1, folder.list()?.size)
    }
    @Test fun nothingIsLeftOnceTheConversationIsLeft() {
        val copies = OpenCopies(folder)
        copies.put("a", "map.webp", "the map".toByteArray())
        copies.clear()
        assertEquals(emptyList<String>(), left())
        copies.put("a", "map.webp", "the map".toByteArray())
        assertEquals("it can be used again", listOf("the map"), left())
    }
    /** The app was ended while a copy was there. */
    @Test fun theNextStartClearsWhatWasLeft() {
        OpenCopies(folder).put("a", "map.webp", "the map".toByteArray())
        OpenCopies(folder).clear()
        assertEquals(0, folder.list()?.size)
    }
    /** Another app shows it, in a share sheet or a list of files. */
    @Test fun aNameLeadsNowhere() {
        val copies = OpenCopies(folder)
        val turned = ((0x202A..0x202E) + (0x2066..0x2069) + listOf(0x200E, 0x200F, 0x061C)).map { "${it.toChar()}gpj.apk" }
        val long = "\u6f22".repeat(300)
        val names = listOf("../../escaped", "/etc/escaped", "..", ".", "", " ", "a/..", "\u0000", long, ".hidden", ". .hidden", "\u202E.hidden", "\u200D", "\u202E", "map.\u202Egpj.apk", ".$long.apk", "\uD83E\uDDCC".repeat(100) + ".webp", "x." + long) + turned
        for (name in names) {
            val file = copies.put("a", name, "x".toByteArray())
            assertTrue("$name: $file", file.isFile && file.canonicalFile.parentFile?.parentFile == folder.canonicalFile && !file.name.startsWith("."))
            val turns = file.name.filter { Character.getDirectionality(it).toInt() in Character.DIRECTIONALITY_LEFT_TO_RIGHT_EMBEDDING..Character.DIRECTIONALITY_POP_DIRECTIONAL_ISOLATE || it in "\u200E\u200F\u061C" }
            assertEquals("$name turns nothing round", "", turns)
            assertTrue("$name has a name: ${file.name}", file.name.any { it.isLetterOrDigit() || it.isSurrogate() } && file.name.toByteArray().size <= 255)
            assertTrue("no half sign in $name", "\uFFFD" !in String(file.name.toByteArray()) && "?" !in String(file.name.toByteArray()))
        }
        copies.clear()
        assertEquals(listOf("open"), phone.root.list()?.toList())
    }
    /** What Dilla shows and what the other app shows are the same. Only a dot in front goes, as it would hide the file, and of a long one the middle. */
    @Test fun aCopyIsNamedAsDillaShowsIt() {
        val copies = OpenCopies(folder)
        fun named(name: String) = copies.put("a", name, "x".toByteArray()).name
        val family = "\uD83D\uDC68\u200D\uD83D\uDC69\u200D\uD83D\uDC67.webp"
        for (name in listOf("map.webp", "\u202Egpj.apk", "a\u2066b\u2069.pdf", "raid/plan.pdf", family, " \u05D0\u05D1.pdf ")) assertEquals(safeName(name, "file"), named(name))
        assertEquals(listOf("gpj.apk", family, "hidden", "file"), listOf("\u202Egpj.apk", family, ".hidden", "..").map(::named))
        val long = named("\u6f22".repeat(300) + ".webp")
        assertTrue(long, long.endsWith("\u6f22.webp") && long.toByteArray().size in 250..255)
    }
    @Test fun itIsPrintedWithoutNames() {
        val copies = OpenCopies(folder).apply { put("a", "divorce.webp", "x".toByteArray()) }
        assertTrue("$copies", "divorce" !in "$copies")
    }
}
