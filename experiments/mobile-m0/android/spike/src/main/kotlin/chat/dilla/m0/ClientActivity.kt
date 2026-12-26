// area: the running client: the store and its key, the state the screens read
package chat.dilla.m0

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.os.SystemClock
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.widget.ScrollView
import android.widget.TextView
import chat.dilla.m0.client.Clock
import chat.dilla.m0.client.KeyStore
import chat.dilla.m0.client.Operations
import java.io.File
import java.security.GeneralSecurityException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlin.concurrent.thread
import kotlinx.coroutines.runBlocking

/**
 * The store's key, in a file of the app's that is sealed by a key Android keeps and never hands out. The sealing key asks for
 * no unlocked screen: a phone that is woken by a push reads the store while it lies in a pocket.
 */
class SealedKeys(context: Context) : KeyStore {
    private val folder = File(context.noBackupFilesDir, "keys")
    private val android = java.security.KeyStore.getInstance("AndroidKeyStore").apply { load(null) }

    override fun load(name: String): ByteArray? {
        val sealed = File(folder, name).takeIf(File::exists)?.readBytes() ?: return null
        val key = android.getKey(ALIAS, null) as? SecretKey ?: return null
        return try {
            Cipher.getInstance(SEAL).run {
                init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, sealed, 0, NONCE))
                updateAAD(name.toByteArray())
                doFinal(sealed, NONCE, sealed.size - NONCE)
            }
        } catch (_: GeneralSecurityException) {
            null // It is lost, and the client says what that means.
        }
    }

    override fun save(name: String, value: ByteArray) {
        val cipher = Cipher.getInstance(SEAL).apply {
            init(Cipher.ENCRYPT_MODE, android.getKey(ALIAS, null) as? SecretKey ?: newKey())
            updateAAD(name.toByteArray())
        }
        folder.mkdirs()
        val part = File(folder, "$name.part")
        part.outputStream().use {
            it.write(cipher.iv + cipher.doFinal(value))
            it.fd.sync()
        }
        check(part.renameTo(File(folder, name)))
    }

    override fun remove(name: String) {
        File(folder, name).delete()
    }

    private fun newKey(): SecretKey {
        val purposes = KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        val how = KeyGenParameterSpec.Builder(ALIAS, purposes).setKeySize(256)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run { init(how); generateKey() }
    }

    private companion object {
        const val ALIAS = "store"
        const val SEAL = "AES/GCM/NoPadding"
        const val NONCE = 12
    }
}

// area: none

/**
 * The client as scripts/emulator-b.mjs drives it: one operation for each start, named by the extra `op`. An intent's extras end
 * up in Android's log, so all else is in the app's private folder: `files/phone.json` holds the secrets of the test account,
 * `files/asked.json` the question's id and count, and `files/answer.json` gets the answer.
 */
open class ClientActivity : Activity() {
    private lateinit var screen: TextView

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        screen = TextView(this).apply {
            textSize = 18f
            setPadding(32, 32, 32, 32)
        }
        setContentView(ScrollView(this).apply {
            fitsSystemWindows = true
            addView(screen)
        })
        if (state == null) take(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        take(intent)
    }

    private fun take(intent: Intent) {
        val op = intent.getStringExtra("op")?.let { asked -> Operations.ALL.firstOrNull { it == asked } }
        screen.text = if (op == null) "not an operation" else "$op …"
        thread { if (op == null) write("\"ok\":false,\"code\":\"E_BAD_OP\"") else answer(op) }
    }

    private fun answer(op: String) {
        var fields = "\"ok\":true"
        var lines = listOf<String>()
        try {
            val client = client(this)
            runBlocking {
                client.run(op, asked()["n"]?.toInt() ?: 1).let { if (it.isNotEmpty()) fields += ",$it" }
                if (op == "ledger") lines = client.shown().map { if (it.status == 2uL) "(deleted)" else it.body }
            }
        } catch (e: Throwable) {
            fields = "\"ok\":false,\"code\":\"${Operations.code(e)}\""
        }
        runOnUiThread { screen.text = (listOf("$op: ${if ("true" in fields.take(9)) "done" else fields.substringAfterLast(':')}") + lines).joinToString("\n") }
        write("\"op\":\"$op\",$fields")
    }

    /** Whole or not at all: the driver reads it while the app runs. */
    private fun write(fields: String) {
        val part = File(filesDir, "answer.json.part")
        part.writeText("""{"id":${asked()["id"]},$fields}""")
        part.renameTo(File(filesDir, "answer.json"))
    }

    private fun asked() = Operations.flat(File(filesDir, "asked.json").readText())

    private companion object {
        private var running: Operations? = null

        /** One for the process: a turned screen makes a new activity. */
        @Synchronized fun client(context: Context) = running ?: Operations(
            File(context.filesDir, "phone.json").readText(), File(context.filesDir, "client"), SealedKeys(context.applicationContext),
            Clock(SystemClock::elapsedRealtimeNanos),
        ).also { running = it }
    }
}

/** The same in another process, which must not get at the store while the first has it. */
class SecondProcessActivity : ClientActivity()
