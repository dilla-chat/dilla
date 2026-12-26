// area: none
package chat.dilla.m0.client

import kotlinx.coroutines.runBlocking
import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption.ATOMIC_MOVE
import java.nio.file.attribute.PosixFilePermissions
import kotlin.system.exitProcess

/** The client as the program that check-b.mjs talks to: `--secrets <file> --data <folder>`. */
fun main(args: Array<String>) {
    if (args.size != 4 || args[0] != "--secrets" || args[2] != "--data") {
        System.err.println("usage: --secrets <file> --data <folder>")
        exitProcess(2)
    }
    val data = File(args[3])
    val operations = Operations(File(args[1]).readText(), File(data, "store"), KeysInFiles(File(data, "keys")))
    runBlocking {
        for (line in generateSequence(::readLine)) {
            val asked = Operations.flat(line)
            val op = Operations.ALL.firstOrNull { it == asked["op"] } ?: "none"
            val answer = try {
                val fields = operations.run(op, asked["n"]?.toInt() ?: 1)
                "\"ok\":true" + if (fields.isEmpty()) "" else ",$fields"
            } catch (e: Exception) {
                "\"ok\":false,\"code\":\"${Operations.code(e)}\""
            }
            println("""{"id":${asked["id"]},"op":"$op",$answer}""")
        }
        operations.run("offline")
    }
    exitProcess(0)
}

/** For test accounts. A real client on this computer would ask its keyring. */
private class KeysInFiles(private val folder: File) : KeyStore {
    override fun load(name: String): ByteArray? = File(folder, name).takeIf(File::exists)?.readBytes()

    override fun save(name: String, value: ByteArray) {
        val mine = PosixFilePermissions.asFileAttribute(PosixFilePermissions.fromString("rwx------"))
        Files.createDirectories(folder.toPath(), mine)
        val part = File(folder, "$name.part")
        part.writeBytes(value)
        Files.move(part.toPath(), File(folder, name).toPath(), ATOMIC_MOVE)
    }

    override fun remove(name: String) {
        Files.deleteIfExists(File(folder, name).toPath())
    }
}
