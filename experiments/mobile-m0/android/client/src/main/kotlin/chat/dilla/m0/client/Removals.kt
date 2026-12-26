// area: catching up, joining, repair and sending text
package chat.dilla.m0.client

import uniffi.m0_core_ffi.RemovalEntry

/**
 * What moderators removed from a group (protocol/09 § Community bot runtime, the feed under `/moderation/removals`). A phone that
 * was away heard of none of it, and still holds the texts, so this is read before the group is shown.
 */
internal class Removals(private val core: CoreDispatcher, private val connection: Connection, private val trust: Trust) {
    suspend fun read(group: Id) {
        var cursor = core.run { it.ingestRemovals(group.bytes, emptyList()) }
        val moderators = HashSet<Id>()
        repeat(MOST_PAGES) {
            val page = Cbor.decode(connection.ask("GET", "/v1/groups/${group.hex}/moderation/removals?after=$cursor&limit=$PAGE")).items(2)[0].items()
            if (page.size > PAGE) throw DillaError("E_DECODE")
            val entries = page.mapIndexed { i, row ->
                val (revision, proof, signature, accepted) = row.items(4)
                if (revision.uint() != cursor + 1u + i.toUInt()) throw DillaError("E_DECODE") // One is missing: the server hides it.
                RemovalEntry(revision.uint(), proof.bytes(), signature.bytes(64), accepted.uint())
            }
            // The proof is signed by a device, and the core believes the moderator's lists only.
            for (entry in entries) {
                val moderator = Id(Cbor.decode(entry.proof).items(8)[2].bytes(16))
                if (!moderators.add(moderator)) continue
                val version = core.run { it.removalActorHistoryVersion(group.bytes, entry) }
                val lists = trust.lists(moderator, version)
                core.run { it.refreshRemovalActorHistory(group.bytes, entry, lists.since(version), lists.newest) }
            }
            if (entries.isNotEmpty()) cursor = core.run { it.ingestRemovals(group.bytes, entries) }
            if (entries.size < PAGE) return
        }
        throw DillaError("E_REMOVALS_UNREAD")
    }

    private companion object {
        const val PAGE = 250
        const val MOST_PAGES = 8
    }
}
