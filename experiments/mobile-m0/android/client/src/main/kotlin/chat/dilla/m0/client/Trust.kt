// area: trust: device lists and blocked sends
package chat.dilla.m0.client

/** A user's signed device lists, one version after another up to the newest, as the server showed them. The core judges them. */
internal class DeviceLists(private val rows: List<Cbor>, private val head: List<Cbor>) {
    val newest = head[1].bytes()

    /** What says whether the account is a person or a Bot. The core takes it before the lists. */
    val attestation = (head.getOrNull(4) as? Cbor.Bytes)?.value

    /** The history the core wants that holds `version` already. */
    fun since(version: ULong) = Cbor.Items(rows.filter { it.items(4)[0].uint() >= version }).encoded

    companion object {
        private const val MOST_VERSIONS = 1024uL
        private const val MOST_BYTES = 4 shl 20
        private const val PAGE = 64

        private fun stale() = DillaError("E_DEVICE_LIST_STALE")

        /** protocol/09 § Accounts and devices: head, pages, and the head once more. Another device may change it meanwhile: twice. */
        suspend fun read(http: Http, token: String, user: Id, from: ULong): DeviceLists {
            var bytes = 0
            suspend fun get(query: String) = http.call("GET", "/v1/users/${user.hex}/device-list$query", token = token).body
                .also { bytes += it.size; if (bytes > MOST_BYTES) throw stale() }.let(Cbor::decode)
            repeat(2) {
                val served = get("")
                val head = served.items(4)
                val newest = head[0].uint()
                if (newest < from || newest - from > MOST_VERSIONS) throw stale()
                val row = Cbor.Items(head.take(4))
                val rows = ArrayList<Cbor>()
                if (newest == from) rows.add(row)
                var after = if (newest == from) newest else from.coerceAtLeast(1u) - 1u
                while (after < newest) {
                    val page = get("?after=$after").items(1)
                    if (page.size > PAGE) throw stale()
                    for (next in page) if (after < newest) {
                        if (next.items(4).size != 4 || next.items()[0].uint() != after + 1u) throw stale()
                        rows.add(next)
                        after++
                    }
                }
                if (rows.last() == row && get("") == served) return DeviceLists(rows, head)
            }
            throw stale()
        }
    }
}

/**
 * Whom this phone may read and write to. A message by a device whose user's list the core does not know is held, and so is every
 * send to its group, until the list is read here (protocol/03 § Verification).
 */
internal class Trust(private val core: CoreDispatcher, private val http: Http, private val token: String) {
    /** A device's place in a group, and the version of its user's list the core holds. */
    private data class Leaf(val group: Id, val index: ULong, val user: Id, val version: ULong)

    /**
     * What the core was asked about already, whatever it said. The core names every device of every group each time, and a list
     * is a request. After a change of the members another device may be in the same place, so the group is asked about anew.
     */
    private val judged = HashSet<Leaf>()
    private var epochs = mapOf<Id, ULong>()

    /** Why a list could not be read the last time. Somebody has to ask again, or what waits for it waits forever. */
    var trouble: DillaError? = null
        private set

    /** The groups and people of the devices whose list may still come. */
    private val awaited = HashSet<Pair<Id, Id>>()

    /** Whether a member's list is not known only because there was no answer yet. */
    fun awaits(group: Id, user: Id) = (group to user) in awaited

    suspend fun lists(user: Id, from: ULong): DeviceLists {
        val lists = DeviceLists.read(http, token, user, from)
        val attestation = lists.attestation ?: return lists
        try {
            core.run { it.accountKindIngest(user.bytes, attestation) }
        } catch (e: DillaError) {
            if (e == CoreDispatcher.SHUT) throw e // Another refusal is as if it had not been sent.
        }
        return lists
    }

    /**
     * Reads the lists of the devices the core cannot judge yet, and lets go what it held for them. Everything else waits for
     * this, so when the network gives no answer to one, the others are not asked for: somebody tries again later. What is wrong
     * with one person's list costs that person only.
     */
    suspend fun judge(again: Boolean = false) {
        trouble = null
        awaited.clear()
        val now = core.run { it.groups() }.associate { Id(it.groupId) to it.epoch }
        judged.removeAll { again || now[it.group] != epochs[it.group] }
        epochs = now
        // [group, leaf, user, the version the core holds, why]
        val leaves = Cbor.decode(core.run { it.pendingLeaves() }).items().map { row ->
            val (group, index, user, version) = row.items(5)
            Leaf(Id(group.bytes(16)), index.uint(), Id(user.bytes(16)), version.uint())
        }.filter { it !in judged }
        val held = leaves.groupBy({ it.user }, { it.version }).mapValues { it.value.min() }.toMutableMap()
        val read = HashMap<Id, DeviceLists>()
        val broken = HashSet<Id>()
        for (leaf in leaves) {
            if (leaf.user in broken) continue
            val from = held.getValue(leaf.user)
            val lists = read[leaf.user] ?: try {
                lists(leaf.user, from).also { read[leaf.user] = it }
            } catch (e: DillaError) {
                if (e == CoreDispatcher.SHUT) throw e
                // The server's trouble passes, and so does the network's. A list that is no list, or contradicts itself, is as
                // good as refused, for all devices of the person.
                if (e.status == null && !e.passes) judged.addAll(leaves.filter { it.user == leaf.user }) else trouble = e
                if (e.passes) leaves.filter { it.user == leaf.user || e in DillaError.NO_ANSWER && it.user !in read }.mapTo(awaited) { it.group to it.user }
                if (e in DillaError.NO_ANSWER) return
                broken.add(leaf.user)
                continue
            }
            judged.add(leaf)
            val index = leaf.index.toUInt()
            try {
                val answer = core.run { it.deviceListIngest(leaf.group.bytes, index, leaf.user.bytes, lists.since(from), lists.newest, now()) }
                val version = Cbor.decode(answer).items(1)[0].uint()
                held[leaf.user] = version
                judged.add(leaf.copy(version = version))
                while (core.run { it.revalidatePending(leaf.group.bytes, index, 256u) } == 256u) Unit
            } catch (e: DillaError) {
                if (e == CoreDispatcher.SHUT) throw e
            }
        }
    }

    /** The devices a commit would add. The core leaves out the ones that fail, so only not knowing stops the commit. */
    suspend fun judgeAdds(group: Id, proposals: ByteArray) {
        for (candidate in Cbor.decode(core.run { it.proposedAdds(group.bytes, proposals) }).items()) {
            val (index, user, version) = candidate.items(3)
            val lists = lists(Id(user.bytes(16)), version.uint())
            try {
                core.run {
                    it.deviceListIngestAdd(group.bytes, proposals, index.uint(), user.bytes(), lists.since(version.uint()), lists.newest, now())
                }
            } catch (e: DillaError) {
                if (e !in VERDICTS && e != UMK_CHANGED) throw e
            }
        }
    }

    companion object {
        /** What the core says about a device, and not about the lack of a list. */
        val VERDICTS = listOf("E_DEVICE_UNLISTED", "E_DEVICE_REVOKED", "E_CREDENTIAL", "E_TIER_MISMATCH").map { DillaError(Origin.CORE, it) }.toSet()
        private val UMK_CHANGED = DillaError(Origin.CORE, "E_UMK_CHANGED")

        /** Seconds, as the core and the pages count. */
        fun now() = (System.currentTimeMillis() / 1000).toULong()
    }
}
