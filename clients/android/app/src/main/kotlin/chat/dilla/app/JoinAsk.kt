package chat.dilla.app

/** The Join that waits for the person's answer: its channel and what it tells. Kept by the holder, which outlives the activity that asked. */
class WaitingJoin {
    var join: Pair<String, (String?) -> Unit>? = null
}

/** The permissions the person refused when a Join asked, kept on the phone. */
interface Refusals {
    var refused: Set<String>
}

/**
 * Join, asking first for what is [wanted] and neither [granted] nor refused before: each is asked once. A refusal stands until the person allows
 * it in the system's settings, where the room's banner leads. The system answers to whichever activity there is then (a turn of the phone makes a
 * new one), and that one takes up the waiting Join: [answered]. Of two pressed meanwhile the last wins.
 */
class JoinAsk(
    private val waiting: WaitingJoin, private val wanted: List<String>, private val granted: (String) -> Boolean, private val refusals: Refusals,
    private val ask: (List<String>) -> Unit, private val go: (String, (String?) -> Unit) -> Unit,
) {
    fun join(channelId: String, answer: (String?) -> Unit) {
        // Allowed since (in the settings, or for one time): the system may be asked again once that is gone.
        refusals.refused -= wanted.filter(granted).toSet()
        val asked = wanted.filter { !granted(it) && it !in refusals.refused }
        if (asked.isEmpty()) return go(channelId, answer)
        waiting.join = channelId to answer
        ask(asked)
    }

    /** [result]: what the system answered, by permission. */
    fun answered(result: Map<String, Boolean>) {
        // Kept first: the answer can reach a new process, where no Join waits any more.
        refusals.refused += result.filterValues { !it }.keys
        val (channelId, answer) = waiting.join ?: return
        waiting.join = null
        go(channelId, answer)
    }
}
