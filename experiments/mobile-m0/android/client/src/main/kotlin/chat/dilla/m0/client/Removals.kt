// area: catching up, joining, repair and sending text
package chat.dilla.m0.client

import uniffi.m0_core_ffi.GroupRow
import uniffi.m0_core_ffi.RemovalEntry
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong

/** Only a community has moderators. A direct message has no feed, and waits for none. */
internal val GroupRow.hasFeed get() = kind == 0uL && communityId != null

/**
 * The groups that may hold what was removed since. They are not shown, with a connection or without one, until the feed of what
 * moderators removed was read to its end, and until the store took every deletion the server told of. It says each once, and no
 * catch-up says it again.
 *
 * It is kept for as long as the client is, and not in the store: after a new start and before the first connection the phone
 * shows what the store has, a text that was removed meanwhile too. A deletion the store had not taken by then is forgotten.
 */
internal class Unread {
    private val count = AtomicLong()

    /** For each group the last reason to read its feed, and the last one that was followed. */
    private val asked = ConcurrentHashMap<Id, Long>()
    private val done = ConcurrentHashMap<Id, Long>()

    private data class Deletion(val group: Id, val seq: ULong)
    private val told = ConcurrentHashMap.newKeySet<Deletion>()

    /** How many the store did not take yet. */
    val deletions get() = told.size

    /** The server deleted a message. */
    fun delete(group: Id, seq: ULong) {
        again(group)
        told.add(Deletion(group, seq))
    }

    fun deleted(group: Id): List<ULong> = told.filter { it.group == group }.map { it.seq }
    fun deletedIn(): Set<Id> = told.map { it.group }.toSet()
    fun taken(group: Id, seq: ULong) = told.remove(Deletion(group, seq))

    fun mark(group: Id) {
        asked[group] = count.incrementAndGet()
    }

    /** Something was said about a group. One without a feed was never marked. */
    fun again(group: Id) {
        if (asked.containsKey(group)) mark(group)
    }

    fun all() = asked.keys.forEach(::mark)
    operator fun contains(group: Id) = asked[group] != done[group] || told.any { it.group == group }

    /** Runs `read`, and what was asked for while it ran is still to be read. */
    suspend fun reading(group: Id, read: suspend () -> Unit) {
        val reason = asked[group]
        if (reason == done[group]) return
        read()
        if (reason != null) done[group] = reason
    }

    /** There is nothing of it to be shown, or no feed. */
    fun forget(group: Id) {
        asked.remove(group)
        done.remove(group)
    }

    fun clear() {
        asked.clear()
        done.clear()
        told.clear()
    }

    /** What `rows` finds in the store, unless there was a reason to read the feed before or while it looked. */
    suspend fun <T> show(group: Id, rows: suspend () -> T): T {
        val before = asked[group]
        if (group in this) throw DillaError("E_REMOVALS_UNREAD")
        return rows().also { if (group in this || asked[group] != before) throw DillaError("E_REMOVALS_UNREAD") }
    }
}

/**
 * What moderators removed from a group (protocol/09 § Community bot runtime, the feed under `/moderation/removals`). A phone that
 * was away heard of none of it, and still holds the texts, so this is read before the group is shown.
 */
internal class Removals(private val core: CoreDispatcher, private val connection: Connection, private val trust: Trust) {
    suspend fun read(group: Id, patient: Boolean) {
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
            for ((moderator, theirs) in entries.groupBy { Id(Cbor.decode(it.proof).items(8)[2].bytes(16)) }) {
                if (moderators.add(moderator)) look(group, moderator, theirs, patient)
            }
            if (entries.isNotEmpty()) cursor = core.run { it.ingestRemovals(group.bytes, entries) }
            if (entries.size < PAGE) return
        }
        throw DillaError("E_REMOVALS_UNREAD")
    }

    /**
     * Has the core know the moderator's newest list. What it cannot check it hides, and no more, and it never looks at an entry
     * again. So this throws while the list may still come, and only as long as the group is `patient`. Everything else the core
     * judges by what it has: no removal closes a channel for good.
     */
    private suspend fun look(group: Id, moderator: Id, entries: List<RemovalEntry>, patient: Boolean) {
        val (entry, version) = entries.firstNotNullOfOrNull { entry -> version(group, entry)?.let { entry to it } } ?: run {
            // It has none to go on from of somebody who came and went while the phone was away. A member's was not read yet.
            if (patient && trust.awaits(group, moderator)) throw DillaError("E_REMOVALS_UNREAD")
            return
        }
        try {
            val lists = trust.lists(moderator, version)
            core.run { it.refreshRemovalActorHistory(group.bytes, entry, lists.since(version), lists.newest) }
        } catch (e: DillaError) {
            if (e in STORE || patient && e.passes) throw e
        }
    }

    /** Of the moderator's list the core has. Null: it has none, or the entry has a fault of its own. */
    private suspend fun version(group: Id, entry: RemovalEntry): ULong? = try {
        core.run { it.removalActorHistoryVersion(group.bytes, entry) }
    } catch (e: DillaError) {
        if (e != UNKNOWN) throw e
        null
    }

    private companion object {
        val UNKNOWN = DillaError(Origin.CORE, "E_CORE_INPUT")

        /** The store's trouble, which is no word about a list. */
        val STORE = listOf("E_CORE_STORAGE", "E_CORE_RELOAD", "E_CORE_SHUT").map { DillaError(Origin.CORE, it) }.toSet()
        const val PAGE = 250
        const val MOST_PAGES = 8
    }
}
