package chat.dilla.app

import java.util.concurrent.CopyOnWriteArrayList

/** A record the session's threads write while a test reads it: every read that iterates sees a snapshot. */
private fun recorded(): MutableList<String> = CopyOnWriteArrayList()

/** An engine of invented answers, which keeps what it was asked so that a test can see it. */
class FakeEngine : Engine, EngineLibrary {
    var known = listOf(InstanceRowView("0123456789abcdef0123456789abcdef", "https://chat.example.org", "chat.example.org"))
    var flow = FakeFlow()
    var signInFails: String? = null
    var startFails: String? = null
    val client = FakeClient()
    val calls: MutableList<String> = recorded()

    override fun setRoots(roots: List<ByteArray>) { calls += "roots ${roots.size}" }
    override fun canonicalAddress(text: String, allowLoopback: Boolean) = text
    var instancesRead = 0
    override fun instances() = known.also { instancesRead += 1 }
    override fun signIn(address: String): SignInFlow {
        calls += "signIn $address"
        signInFails?.let { throw EngineException(it) }
        // As the engine: an instance is held by its running client until it has stopped.
        if (!client.stopped) throw EngineException("E_RUNNING")
        flow.open = true
        return flow
    }
    override fun start(instanceId: String): PhoneClient {
        calls += "start"
        startFails?.let { throw EngineException(it) }
        // ... and by an open sign-in until its end().
        if (flow.open) throw EngineException("E_RUNNING")
        client.stopped = false
        return client
    }
    val instance get() = known.first().id
}

/** A sign-in that answers as it is told, and keeps what it got. */
class FakeFlow : SignInFlow {
    var loginAnswer: () -> Owed = { Owed.Code }
    var codeAnswer: () -> Unit = {}
    var addAnswer: () -> Enrolled = { Enrolled.Ready }
    val got: MutableList<String> = recorded()
    override fun instanceId() = "0123456789abcdef0123456789abcdef"
    override fun address() = "https://chat.example.org/"
    override fun login(username: String, password: String): Owed { got += "login $username $password"; return loginAnswer() }
    override fun code(code: String) { got += "code $code"; codeAnswer() }
    override fun addDevice(recoveryKey: String): Enrolled { got += "add $recoveryKey"; return addAnswer() }
    override fun addDeviceWithBackupCode(backupCode: String, recoveryKey: String): Enrolled { got += "add $backupCode $recoveryKey"; return addAnswer() }
    var page: () -> String = { "https://chat.example.org/desktop-auth/0123abcd" }
    /** What the page answers: blocks, as the engine's does, until it is given an answer or the passkey is cancelled. */
    val answer = java.util.concurrent.LinkedBlockingQueue<() -> Owed>()
    @Volatile var cancelled = false
    override fun passkeyPage(): String { got += "passkeyPage"; return page() }
    override fun passkeyResult(): Owed {
        got += "passkeyResult"
        while (true) {
            if (cancelled) throw EngineException("E_PASSKEY_CANCELLED")
            answer.poll(10, java.util.concurrent.TimeUnit.MILLISECONDS)?.let { return it() }
        }
    }
    override fun cancelPasskey() { got += "cancelPasskey"; cancelled = true }
    /** Holds the instance, as the engine's sign-in does, until end(). */
    @Volatile var open = false
    override fun end() { got += "end"; open = false }
}

class FakeClient : PhoneClient {
    @Volatile var stopped = true
    @Volatile var status = StatusView(Phase.Ready, null, Connection.Online, "u1", "ada")
    var homeView = HomeView(loaded = false, emptyList(), Badge(0, 0))
    var dmsView = DmsView(loaded = false, emptyList())
    val conversations = mutableMapOf<String, ConversationView>()
    var sendFails: String? = null
    var takenBack: String? = null
    var earlierFails: String? = null
    val sent: MutableList<String> = recorded()
    val calls: MutableList<String> = recorded()

    private fun alive() { if (stopped) throw EngineException("E_STOPPED") }
    /** The next wait answers that something changed. */
    @Volatile var changed = false
    override fun nextChange(waitMs: Long): Long? { alive(); Thread.sleep(waitMs); alive(); return if (changed) 1L.also { changed = false } else null }
    /** How often a page has read the status: each reading of a page begins with it (Watching.read). */
    val statusReads = java.util.concurrent.atomic.AtomicInteger()
    /** Past it a page that reads without end is stopped: its reading fails, so a test ends in seconds and can say so. */
    var statusReadLimit = 200
    override fun status() = status.also {
        alive()
        check(statusReads.incrementAndGet() <= statusReadLimit) { "the page read the status more than $statusReadLimit times" }
    }
    override fun home() = homeView.also { alive() }
    var dmsOffset: Int? = null
    @Volatile var dmsReads = 0
    override fun dms(utcOffsetMinutes: Int) = dmsView.also { alive(); dmsOffset = utcOffsetMinutes; dmsReads += 1 }
    override fun open(conversationId: String) { calls += "open $conversationId" }
    override fun close(conversationId: String) { calls += "close $conversationId" }
    override fun conversation(conversationId: String, utcOffsetMinutes: Int) = conversations[conversationId]
    override fun loadEarlier(conversationId: String) {
        calls += "loadEarlier $conversationId"
        // As the engine: the page's earlier says how it went.
        conversations[conversationId]?.let { conversations[conversationId] = it.copy(earlier = if (earlierFails == null) Earlier.Idle else Earlier.Failed) }
        earlierFails?.let { throw EngineException(it) }
    }
    override fun markRead(conversationId: String) { calls += "markRead $conversationId" }
    override fun send(conversationId: String, text: String, replyTo: String?): String {
        sendFails?.let { takenBack = text; throw EngineException(it) }
        sent += "$conversationId $text"
        return "m${sent.size}"
    }
    override fun takeBack(conversationId: String): String? = takenBack.also { takenBack = null }
    /** The engine's rule, as far as these tests need it: one block a line, a spoiler not opened as ||spoiler||, an opened one with its markers. */
    override fun copyText(conversationId: String, key: String, revealedSpoilers: List<Int>): String? {
        calls += "copyText $conversationId $key $revealedSpoilers"
        val message = conversations[conversationId]?.rows?.firstNotNullOfOrNull { (it as? RowView.Message)?.message?.takeIf { m -> m.key == key } } ?: return null
        return message.body.joinToString("\n") { block ->
            when (block) {
                is BlockView.Text -> block.spans.joinToString("") { run -> run.spoiler?.let { if (it in revealedSpoilers) "||${run.text}||" else "||spoiler||" } ?: run.text }
                is BlockView.Code -> block.text
                else -> ""
            }
        }
    }
    override fun react(conversationId: String, messageId: String, emoji: String, on: Boolean) { calls += "react $emoji $on" }
    override fun reconnect() { calls += "reconnect" }
    override fun stop() { calls += "stop"; stopped = true }
}

class Memory(override var instance: String? = null, override var gapsTold: String? = null, override var noArchiveTold: String? = null) : Remembered

object FakeTexts : Texts {
    override val utcOffsetMinutes = 60
    override fun time(atMs: Long) = "t$atMs"
    override fun lastAt(atMs: Long, day: DayHint) = "$day $atMs"
    override fun day(dayStartMs: Long) = "d$dayStartMs"
}

/** Until [what] is so, five seconds at most: for what the session's own threads do. */
fun waitFor(what: () -> Boolean) {
    val until = System.currentTimeMillis() + 5000
    while (!what() && System.currentTimeMillis() < until) Thread.sleep(2)
    check(what()) { "not so after 5 s" }
}

/** A session whose client runs. */
fun started(engine: FakeEngine): Session = Session(engine, engine, { listOf(byteArrayOf(1)) }, Memory(engine.instance), waitMs = 2).also { session ->
    session.start()
    waitFor { runCatching { session.client() }.isSuccess && session.changes.value > 0 }
}
