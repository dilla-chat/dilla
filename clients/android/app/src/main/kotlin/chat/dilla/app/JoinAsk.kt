package chat.dilla.app

/** The Join that waits for the person's answer: its channel and what it tells. Kept by the holder, which outlives the activity that asked. */
class WaitingJoin {
    var join: Pair<String, (String?) -> Unit>? = null
}

/**
 * Join, asking first for what is [missing] of the permissions. The system answers to whichever activity there is then (a turn of the phone makes
 * a new one), and that one takes up the waiting Join: [answered]. Of two pressed meanwhile the last wins.
 */
class JoinAsk(
    private val waiting: WaitingJoin, private val missing: () -> List<String>, private val ask: (List<String>) -> Unit,
    private val go: (String, (String?) -> Unit) -> Unit,
) {
    fun join(channelId: String, answer: (String?) -> Unit) {
        val asked = missing()
        if (asked.isEmpty()) return go(channelId, answer)
        waiting.join = channelId to answer
        ask(asked)
    }

    fun answered() {
        val (channelId, answer) = waiting.join ?: return
        waiting.join = null
        go(channelId, answer)
    }
}
