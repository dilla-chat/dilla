// area: the running client: the store and its key, the state the screens read
package chat.dilla.m0.client

import com.sun.jna.Library
import com.sun.jna.Native
import java.io.File
import java.nio.ByteBuffer
import java.nio.channels.FileChannel
import java.nio.file.Files
import java.nio.file.StandardOpenOption.CREATE
import java.nio.file.StandardOpenOption.READ
import java.nio.file.StandardOpenOption.TRUNCATE_EXISTING
import java.nio.file.StandardOpenOption.WRITE
import java.nio.file.attribute.PosixFilePermissions
import java.security.SecureRandom

/** A store's files, beside each other in the client's folder, and its key, which is kept elsewhere. */
internal class StoreFiles(private val folder: File, private val keys: KeyStore) {
    val store = File(folder, "store.db")

    /** There while an erase is not finished. */
    private val erasing = File(folder, "store.db.erasing")

    /**
     * A random name under which the key is kept. The server's address cannot be it, since two folders may belong to one server,
     * and neither can the folder's path, which iOS changes when it updates the app. Both phones do the same.
     */
    private val id = File(folder, "store.db.id")
    private val lock = File(folder, "store.db.lock")

    /** The core locks the store after it was given the key. Until then this holds off an erase, which would take the key away. */
    private val door = File(folder, "store.db.door")

    val isErasing get() = erasing.exists()

    /** Runs `body` with the key while nobody else can open or erase the store. The core has locked it when `body` ends. */
    fun open(body: (ByteArray) -> Unit) = locked(door) {
        if (isErasing) erase()
        body(key())
    }

    /** What `open` holds. Such a file is never deleted: who waits for it would lock one that is gone (store.rs). */
    private fun <T> locked(lock: File, body: () -> T): T {
        Files.createDirectories(folder.toPath(), PosixFilePermissions.asFileAttribute(PosixFilePermissions.fromString("rwx------")))
        FileChannel.open(lock.toPath(), CREATE, WRITE).close()
        val file = CLibrary.instance.open(lock.path, READ_WRITE_CLOSE_ON_EXEC)
        if (file < 0) throw DillaError("E_STORE_OPEN")
        try {
            if (CLibrary.instance.flock(file, EXCLUSIVE_NOW) != 0) throw DillaError(Origin.CORE, "E_STORE_LOCKED")
            return body()
        } finally {
            CLibrary.instance.close(file)
        }
    }

    /** The store's key, or a new one for a new store. Its name is on the disk before it, and it is saved before the store is made. */
    private fun key(): ByteArray {
        val kept = keyName()?.let(keys::load)
        if (kept?.size == KEY_BYTES) return kept
        // A store whose key is gone cannot be read again, and a new key would only hide that.
        if (store.exists()) throw DillaError("E_STORE_KEY_LOST")
        val name = random(16).hex()
        durable(id, name.toByteArray())
        return random(KEY_BYTES).also { keys.save("store-$name", it) }
    }

    /** E_STORE_LOCKED, and nothing goes, while somebody has the store open. */
    fun eraseAll() = locked(door, ::erase)

    /** The mark is on the disk before anything goes, so whatever cuts this short, the next open finishes it. */
    private fun erase() = locked(lock) { // The core's own, which it holds for as long as a store is open.
        durable(erasing, ByteArray(0))
        keyName()?.let(keys::remove)
        for (suffix in listOf("", "-wal", "-shm", "-journal")) Files.deleteIfExists(File(store.path + suffix).toPath())
        Files.deleteIfExists(id.toPath())
        Files.delete(erasing.toPath())
    }

    private fun keyName(): String? = if (id.exists()) "store-${id.readText()}" else null
    private fun random(count: Int) = ByteArray(count).also(SecureRandom()::nextBytes)

    /** Written, and there after a power cut: without its key's name a store would be lost. */
    private fun durable(file: File, bytes: ByteArray) {
        FileChannel.open(file.toPath(), CREATE, WRITE, TRUNCATE_EXISTING).use {
            it.write(ByteBuffer.wrap(bytes))
            it.force(true)
        }
        FileChannel.open(folder.toPath(), READ).use { it.force(true) }
    }

    private companion object {
        /** 32 of key and 16 of salt. */
        const val KEY_BYTES = 48

        // The numbers of Linux, and so of Android.
        const val READ_WRITE_CLOSE_ON_EXEC = 0x80002
        const val EXCLUSIVE_NOW = 6
    }
}

/** Java locks a file in another way (`fcntl`), which a lock of the core's (`flock`) takes no notice of. */
private interface CLibrary : Library {
    fun open(path: String, flags: Int): Int
    fun flock(file: Int, operation: Int): Int
    fun close(file: Int): Int

    companion object {
        val instance: CLibrary by lazy { Native.load("c", CLibrary::class.java) }
    }
}
