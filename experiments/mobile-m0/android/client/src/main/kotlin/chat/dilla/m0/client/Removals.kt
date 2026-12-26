// area: catching up, joining, repair and sending text
package chat.dilla.m0.client

import uniffi.m0_core_ffi.GroupRow
import uniffi.m0_core_ffi.RemovalEntry
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong

/** Only a community has moderators. A direct message has no feed, and waits for none. */
internal val GroupRow.hasFeed get() = kind == 0uL && communityId != null

/**
 * The groups that may hold what a moderator removed since. They are not shown, with a connection or without one, until the feed
 * was read to its end. It is kept for as long as the client is, and not in the store: after a new start and before the first
 * connection the phone shows what the store has, a text that was removed meanwhile too.
 */
internal class Unread {
    private val count = AtomicLong()

    /** For each group the last reason to read its feed, and the last one that was followed. */
    private val asked = ConcurrentHashMap<Id, Long>()
    private val done = ConcurrentHashMap<Id, Long>()

    fun mark(group: Id) {
        asked[group] = count.incrementAndGet()
    }

    /** Something was said about a group. One without a feed was never marked. */
    fun again(group: Id) {
        if (asked.containsKey(group)) mark(group)
    }

    fun all() = asked.keys.forEach(::mark)
    operator fun contains(group: Id) = asked[group] != done[group]

    /** Runs `read`, which answers whether it got to the end. What was asked for while it ran is still to be read. */
    suspend fun reading(group: Id, read: suspend () -> Boolean) {
        val reason = asked[group]
        if (read() && reason != null) done[group] = reason
    }

    /** There is nothing of it to be shown, or no feed. */
    fun forget(group: Id) {
        asked.remove(group)
        done.remove(group)
    }

    fun clear() {
        asked.clear()
        done.clear()
    }

    /** What `rows` finds in the store, unless there was a reason to read the feed before or while it looked. */
    suspend fun <T> show(group: Id, rows: suspend () -> T): T {
        val before = asked[group]
        if (group in this) throw DillaError("E_REMOVALS_UNREAD")
        return rows().also { if (asked[group] != before) throw DillaError("E_REMOVALS_UNREAD") }
    }
}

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
