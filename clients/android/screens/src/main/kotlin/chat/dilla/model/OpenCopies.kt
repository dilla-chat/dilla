package chat.dilla.model

import chat.dilla.design.fileName
import java.io.File
import java.util.UUID

/**
 * Decrypted files that something outside the app has to read, as the share sheet does. What the app shows or plays itself stays in memory, and never comes here. [folder] is the app's own, holds nothing
 * else, and is in no backup. The app calls [clear] at every start before anything is shown, and when a conversation is left; [remove] when a message is removed or its author is blocked, and when
 * the sheet is closed.
 */
class OpenCopies(private val folder: File) {
    private val of = mutableMapOf<String, MutableList<File>>()

    /** A copy of what the engine has opened of the [message]. [name] is somebody else's text: it leads nowhere, and the other app shows it as Dilla does. */
    @Synchronized fun put(message: String, name: String, bytes: ByteArray): File {
        val place = File(folder, UUID.randomUUID().toString())
        // Known before it is written, so that a half of one goes as well.
        of.getOrPut(message, ::mutableListOf) += place
        check(place.mkdirs())
        return File(place, fileName(name, UNNAMED)).also { it.writeBytes(bytes) }
    }

    @Synchronized fun remove(message: String) { of.remove(message)?.forEach { it.deleteRecursively() } }

    /** Also what an app that was ended has left there. */
    @Synchronized fun clear() {
        of.clear()
        folder.listFiles()?.forEach { it.deleteRecursively() }
    }

    override fun toString() = printed(of.size)
    private companion object {
        const val UNNAMED = "file"
    }
}
