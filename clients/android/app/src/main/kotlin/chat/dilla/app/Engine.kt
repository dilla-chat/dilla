package chat.dilla.app

/**
 * The engine as clients/phone-engine/SURFACE.md (frozen 30 December 2026) has it, call for call and record for record. The generated binding
 * (`chat.dilla.engine`, T3) is adapted to these interfaces in one file, so that the view-models and their tests do not need the library.
 * Everything here is synchronous and may block: it is called on a background thread only. Errors are [EngineException], with the code only.
 */

/** The top-level calls. [setRoots] is Android's: the system's certificates, DER, before the first sign-in or start; each call replaces the last. */
interface EngineLibrary {
    fun setRoots(roots: List<ByteArray>)
    fun canonicalAddress(text: String, allowLoopback: Boolean): String
}

/** One per app, over its folder. */
interface Engine {
    fun instances(): List<InstanceRowView>
    fun signIn(address: String): SignInFlow
    /** Fails at once with E_RUNNING while another client runs. */
    fun start(instanceId: String): PhoneClient
}

/** Adding this phone to an account. The secrets cross as text and are wiped on the engine's side. */
interface SignInFlow {
    fun instanceId(): String
    fun address(): String
    fun login(username: String, password: String): Owed
    fun code(code: String)
    fun addDevice(recoveryKey: String): Enrolled
    fun addDeviceWithBackupCode(backupCode: String, recoveryKey: String): Enrolled
    fun close()
}

/** One running account. Dead after [stop]. */
interface PhoneClient {
    fun nextChange(waitMs: Long): Long?
    fun status(): StatusView
    fun home(): HomeView
    fun dms(): DmsView
    fun open(conversationId: String)
    fun close(conversationId: String)
    fun conversation(conversationId: String, utcOffsetMinutes: Int): ConversationView?
    fun loadEarlier(conversationId: String)
    fun markRead(conversationId: String)
    fun send(conversationId: String, text: String, replyTo: String?): String
    fun takeBack(conversationId: String): String?
    fun react(conversationId: String, messageId: String, emoji: String, on: Boolean)
    fun reconnect()
    fun stop()
}

/** EngineError.Refused: [seconds] only for E_RATE_LIMITED. */
class EngineException(val code: String, val seconds: Long? = null) : Exception(code)

enum class Owed { Nothing, Code, Passkey }
sealed interface Enrolled {
    data object Ready : Enrolled
    data class FinishAtStart(val code: String) : Enrolled
}

// The records. Each prints ids, kinds, counts and lengths only: never a name, a handle or what somebody wrote.

data class InstanceRowView(val id: String, val address: String, val host: String) { override fun toString() = "InstanceRowView(id=$id, ${host.length})" }

enum class Phase { Loading, Ready, NoAccount, Revoked, Failed, TooOld, InstanceTooOld, FactorSetup }
enum class Connection { Offline, Connecting, Online }
data class StatusView(val phase: Phase, val failure: String?, val connection: Connection, val userId: String?, val username: String) {
    override fun toString() = "StatusView($phase, $failure, $connection, ${username.length})"
}

data class Badge(val unread: Int, val mentions: Int)
data class HomeView(val loaded: Boolean, val servers: List<ServerView>, val dmBadge: Badge)
data class ServerView(val id: String, val name: String, val badge: Badge, val channels: List<ChannelView>) { override fun toString() = "ServerView(id=$id, ${name.length}, $badge, $channels)" }
enum class ChannelKind { Text, Voice, Category, Other }
data class ChannelView(val id: String, val name: String, val kind: ChannelKind, val parentId: String?, val position: Int, val isPrivate: Boolean, val badge: Badge) {
    override fun toString() = "ChannelView(id=$id, ${name.length}, $kind, $parentId, $position, $isPrivate, $badge)"
}

data class DmsView(val loaded: Boolean, val rows: List<DmRowView>)
data class DmRowView(val id: String, val isGroup: Boolean, val title: String, val people: List<PersonView>, val last: LastLine?, val badge: Badge) {
    override fun toString() = "DmRowView(id=$id, $isGroup, ${title.length}, $people, $last, $badge)"
}
enum class LineKind { Text, Picture, File, Other, Deleted, CannotRead }
data class LastLine(val authorIsMe: Boolean, val author: String, val text: String, val atMs: Long, val kind: LineKind) {
    override fun toString() = "LastLine($authorIsMe, ${author.length}, ${text.length}, $kind)"
}
data class PersonView(val id: String, val name: String, val handle: String, val isBot: Boolean) { override fun toString() = "PersonView(id=$id, ${name.length}, ${handle.length}, $isBot)" }

enum class GroupState { Ready, Joining, NotMember, Unsupported, Failed }
data class ConversationView(
    val id: String, val isDm: Boolean, val title: String, val serverId: String?, val serverName: String?, val people: List<PersonView>, val group: GroupState,
    val hasEarlier: Boolean, val rows: List<RowView>, val newFromKey: String?,
) {
    override fun toString() = "ConversationView(id=$id, $isDm, ${title.length}, $group, $hasEarlier, ${rows.size}, $newFromKey)"
}
sealed interface RowView {
    data class Day(val key: String, val dayStartMs: Long) : RowView
    data class Message(val message: MessageView) : RowView
}
enum class MessageState { Sent, Sending, Failed, CannotRead, Deleted }
data class MessageView(
    val key: String, val id: String?, val seq: Long?, val author: PersonView?, val own: Boolean, val fromThisPhone: Boolean, val atMs: Long, val text: String,
    val state: MessageState, val failure: String?, val edited: Boolean, val startsGroup: Boolean, val reply: ReplyView?, val reactions: List<ReactionView>,
    val mentionsMe: Boolean, val hasFiles: Boolean,
) {
    override fun toString() = "MessageView(key=$key, $author, $own, ${text.length}, $state, $failure, $edited, $startsGroup, $reply, $reactions)"
}
enum class ReplyState { There, Deleted, Missing }
data class ReplyView(val id: String, val state: ReplyState, val author: PersonView?, val excerpt: String) { override fun toString() = "ReplyView(id=$id, $state, $author, ${excerpt.length})" }
data class ReactionView(val emoji: String, val count: Int, val mine: Boolean)

/** No engine library yet (T3): no instance, and a sign-in that reaches nothing. */
object EmptyEngine : Engine, EngineLibrary {
    override fun setRoots(roots: List<ByteArray>) = Unit
    override fun canonicalAddress(text: String, allowLoopback: Boolean): String = throw EngineException("E_ADDRESS")
    override fun instances() = emptyList<InstanceRowView>()
    override fun signIn(address: String): SignInFlow = throw EngineException("E_NETWORK")
    override fun start(instanceId: String): PhoneClient = throw EngineException("E_NO_INSTANCE")
}
