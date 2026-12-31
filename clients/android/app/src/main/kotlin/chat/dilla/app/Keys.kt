package chat.dilla.app

import java.io.File
import java.security.KeyStore as JavaKeyStore
import java.security.MessageDigest
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** The engine's keystore, as SURFACE.md has it: `get`, `set`, `delete` by account. A missing entry is no error. */
interface KeyStore {
    fun get(account: String): ByteArray?
    fun set(account: String, secret: ByteArray)
    fun delete(account: String)
}

/** What wraps a secret before it is written: AES-GCM with a key the app never sees. */
interface Sealer {
    fun seal(plain: ByteArray): ByteArray
    fun open(sealed: ByteArray): ByteArray
}

/**
 * Each secret in a file of its own in [dir] (the app's `noBackupFilesDir`, so no backup takes it along), sealed by [sealer]. The file's name is a digest
 * of the account, so not even what is kept can be read off the folder. Written whole or not at all. Engine errors for a keystore that fails
 * (KeyStoreError.Unavailable) are the adapter's, with T3.
 */
class SealedKeys(private val dir: File, private val sealer: Sealer) : KeyStore {
    init { dir.mkdirs() }
    private fun fileOf(name: String) = File(dir, MessageDigest.getInstance("SHA-256").digest(name.toByteArray()).joinToString("") { "%02x".format(it) })
    override fun get(account: String): ByteArray? = fileOf(account).takeIf { it.exists() }?.let { sealer.open(it.readBytes()) }
    override fun set(account: String, secret: ByteArray) {
        val file = fileOf(account)
        val next = File(dir, file.name + ".new")
        next.writeBytes(sealer.seal(secret))
        check(next.renameTo(file)) { "the key could not be kept" }
    }
    override fun delete(account: String) { fileOf(account).delete() }
}

/** One AES key in the Android Keystore, without an unlock prompt, that never leaves it. A new nonce for every secret, kept in front of it. */
class KeystoreSealer(private val alias: String = "chat.dilla.keys") : Sealer {
    private fun key(): SecretKey {
        val store = JavaKeyStore.getInstance(PROVIDER).apply { load(null) }
        (store.getKey(alias, null) as? SecretKey)?.let { return it }
        val generator = KeyGenerator.getInstance("AES", PROVIDER)
        generator.init(
            android.security.keystore.KeyGenParameterSpec.Builder(alias, android.security.keystore.KeyProperties.PURPOSE_ENCRYPT or android.security.keystore.KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(android.security.keystore.KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(android.security.keystore.KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(KEY_BITS)
                .setRandomizedEncryptionRequired(true)
                .build(),
        )
        return generator.generateKey()
    }
    override fun seal(plain: ByteArray): ByteArray {
        val cipher = Cipher.getInstance(TRANSFORMATION).apply { init(Cipher.ENCRYPT_MODE, key()) }
        return cipher.iv + cipher.doFinal(plain)
    }
    override fun open(sealed: ByteArray): ByteArray {
        val cipher = Cipher.getInstance(TRANSFORMATION).apply { init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(TAG_BITS, sealed, 0, NONCE)) }
        return cipher.doFinal(sealed, NONCE, sealed.size - NONCE)
    }
    private companion object {
        const val PROVIDER = "AndroidKeyStore"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val KEY_BITS = 256
        const val TAG_BITS = 128
        const val NONCE = 12
    }
}
