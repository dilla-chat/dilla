package chat.dilla.gallery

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
    @Test fun aNameLeadsNowhere() {
        val copies = OpenCopies(folder)
        for (name in listOf("../../escaped", "/etc/escaped", "..", ".", "", "a/..", "\u0000", "\u6f22".repeat(300), ".hidden")) {
            val file = copies.put("a", name, "x".toByteArray())
            assertTrue("$name: $file", file.isFile && file.canonicalFile.parentFile?.parentFile == folder.canonicalFile && !file.name.startsWith("."))
        }
        copies.clear()
        assertEquals(listOf("open"), phone.root.list()?.toList())
    }
    @Test fun itIsPrintedWithoutNames() {
        val copies = OpenCopies(folder).apply { put("a", "divorce.webp", "x".toByteArray()) }
        assertTrue("$copies", "divorce" !in "$copies")
    }
}
