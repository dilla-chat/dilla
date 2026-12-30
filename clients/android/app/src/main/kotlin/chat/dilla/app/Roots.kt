package chat.dilla.app

import java.security.KeyStore as JavaKeyStore
import java.security.cert.X509Certificate

/**
 * The phone's own certificate roots, for the engine's connections: without them every one fails at once (E_TLS_NO_ROOTS). The system's only; a
 * certificate authority that somebody added is not trusted. Read anew for every start, as an update of the phone can change them.
 */
fun systemRoots(): List<ByteArray> {
    val store = JavaKeyStore.getInstance("AndroidCAStore").apply { load(null) }
    return rootsOf(store.aliases().toList()) { alias -> (store.getCertificate(alias) as? X509Certificate)?.encoded }
}

/** Of the store's [aliases], those of the system ("system:"), as [encoded] gives them. */
internal fun rootsOf(aliases: List<String>, encoded: (String) -> ByteArray?): List<ByteArray> =
    aliases.filter { it.startsWith("system:") }.mapNotNull(encoded)
