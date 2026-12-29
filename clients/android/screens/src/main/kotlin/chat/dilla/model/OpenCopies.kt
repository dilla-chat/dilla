package chat.dilla.model

import java.io.File
import java.util.UUID

/**
 * Decrypted files that something outside the app has to read, as the share sheet does. What the app shows or plays itself stays in memory, and never comes here. [folder] is the app's own, holds nothing
 * else, and is in no backup. The app calls [clear] at every start before anything is shown, and when a conversation is left; [remove] when a message is removed or its author is blocked, and when
 * the sheet is closed.
 */
class OpenCopies(private val folder: File) {
    private val of = mutableMapOf<String, MutableList<File>>()

    /** A copy of what the engine has opened of the [message]. [name] is somebody else's text: only its last part is used, and it leads nowhere. */
    @Synchronized fun put(message: String, name: String, bytes: ByteArray): File {
        val place = File(folder, UUID.randomUUID().toString())
        // Known before it is written, so that a half of one goes as well.
        of.getOrPut(message, ::mutableListOf) += place
        check(place.mkdirs())
        val last = name.substringAfterLast('/').filterNot { it.isISOControl() }.trimStart('.').takeLast(LONGEST).ifBlank { UNNAMED }
        return File(place, last).also { it.writeBytes(bytes) }
    }

    @Synchronized fun remove(message: String) { of.remove(message)?.forEach { it.deleteRecursively() } }

    /** Also what an app that was ended has left there. */
    @Synchronized fun clear() {
        of.clear()
        folder.listFiles()?.forEach { it.deleteRecursively() }
    }

    override fun toString() = printed(of.size)
    private companion object {
        /** In characters: a name of 255 bytes is the most that a phone takes, and one can have three. */
        const val LONGEST = 80
        const val UNNAMED = "file"
    }
}
