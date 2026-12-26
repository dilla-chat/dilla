// area: none
package chat.dilla.m0.client

import kotlinx.coroutines.delay
import uniffi.m0_core_ffi.TimelineRow
import uniffi.m0_core_ffi.shortHash
import java.io.File

/**
 * What check-b.mjs asks a client to do, the same on plain Java and on a phone. `secrets` is the text of its secrets file. An
 * answer holds counts, places and hashes; a failure is a code.
 */
class Operations(secrets: String, data: File, keys: KeyStore, clock: Clock = Clock(System::nanoTime)) {
    private val secrets = flat(secrets)
    private val client = DillaClient(secret("server"), data, keys, allowLoopback = true, clock = clock)

    /** The fields of the answer, as JSON without the braces. */
    suspend fun run(op: String, count: Int = 1): String {
        when (op) {
            "sign_in" -> {
                client.signIn(secret("username"), secret("password"), code(), secret("recovery_key"))
                client.connect()
            }
            "servers" -> client.servers().let { return """"servers":${it.size},"channels":${it.sumOf { server -> server.channels.size }}""" }
            "send" -> client.servers().first().channels.first().id.let { channel ->
                repeat(count) { client.send("from the kotlin client, ${it + 1}", channel) }
            }
            "offline" -> client.disconnect()
            "online" -> client.connect()
            "ledger" -> return """"entries":[${shown().joinToString(",", transform = ::entry)}]"""
            else -> throw DillaError("E_BAD_OP")
        }
        return ""
    }

    /** Every message that can be shown, the oldest first. A group that is not to be shown yet is brought up to date first. */
    suspend fun shown(): List<TimelineRow> = client.groups().flatMap { group ->
        try {
            stored(group)
        } catch (e: DillaError) {
            if (e != DillaError("E_REMOVALS_UNREAD")) throw e
            client.bringUpToDate(group)
            stored(group)
        }
    }

    private suspend fun stored(group: ByteArray): List<TimelineRow> {
        val rows = ArrayDeque<TimelineRow>()
        var page = client.timeline(group)
        while (page.isNotEmpty()) {
            rows.addAll(0, page)
            page = client.timeline(group, page.first().seq)
        }
        return rows.filter { it.status != 1uL && it.msgId != null }
    }

    private fun entry(row: TimelineRow): String {
        val state = if (row.status == 2uL) "deleted" else if (row.editedSeq != 0uL) "edited" else "live"
        val of = if (state == "edited") row.body.toByteArray() else row.msgId ?: ByteArray(0)
        return """[${row.seq},"${shortHash(of).hex()}","$state"]"""
    }

    /** The next step whose code was not spent. The server takes one that is a step early. */
    private suspend fun code(): String {
        val last = secret("totp_last").toLong()
        while (true) {
            val now = System.currentTimeMillis() / 30_000
            val next = maxOf(last + 1, now - 1)
            if (next <= now + 1) return Totp.code(Totp.key(secret("totp_secret")), next)
            delay(500)
        }
    }

    private fun secret(name: String) = secrets[name] ?: throw DillaError("E_BAD_SECRETS")

    companion object {
        val ALL = listOf("sign_in", "servers", "send", "offline", "online", "ledger")
        private val FIELD = Regex(""""(\w+)"\s*:\s*(?:"([^"\\]*)"|(\d+))""")

        /** An object of texts and numbers: all this program is ever given, and no reason for a library. */
        fun flat(json: String): Map<String, String> = FIELD.findAll(json).associate { it.groupValues[1] to it.groupValues[2] + it.groupValues[3] }

        /** What may be told of a failure. The text of an unknown one might name something. */
        fun code(e: Throwable) = (e as? DillaError)?.code ?: "E_UNEXPECTED"
    }
}
