package chat.dilla.app

/**
 * The engine as clients/phone-engine/SURFACE.md (frozen 30 December 2026) has it, call for call and record for record. The generated binding
 * (`chat.dilla.engine`) is adapted to these interfaces in Adapter.kt, so that the view-models and their tests do not need the library.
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
    /** The instance's own page for a passkey, which the app opens in a Custom Tab over Sign In. */
    fun passkeyPage(): String
    /** Blocks until the page has a passkey (at most two minutes), then signs in with it. */
    fun passkeyResult(): Owed
    /** Ends the passkey's wait at once: its passkeyResult answers E_PASSKEY_CANCELLED. */
    fun cancelPasskey()
    /** Ends the flow; nothing of it is kept but the instance in the list. */
    fun end()
}

/** One running account. Dead after [stop]. */
interface PhoneClient {
    fun nextChange(waitMs: Long): Long?
    fun status(): StatusView
    fun home(): HomeView
    fun dms(utcOffsetMinutes: Int): DmsView
    fun open(conversationId: String)
    fun close(conversationId: String)
    fun conversation(conversationId: String, utcOffsetMinutes: Int): ConversationView?
    fun loadEarlier(conversationId: String)
    fun markRead(conversationId: String)
    /** What "Copy text" copies of the row [key], by the desktop's rule; [revealedSpoilers]: the numbers of the spoilers the person opened there. Null for a row the page does not hold. */
    fun copyText(conversationId: String, key: String, revealedSpoilers: List<Int>): String?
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
data class StatusView(val phase: Phase, val failure: String?, val connection: Connection, val userId: String?, val username: String, val restore: RestoreView = RestoreView()) {
    override fun toString() = "StatusView($phase, $failure, $connection, ${username.length}, $restore)"
}
/** The history restored from the account's archive after a sign-in: [done] of [total] parts, [gaps] of them could not be restored; [joining] conversations are still to join. */
data class RestoreView(val phase: RestorePhase = RestorePhase.None, val done: Int = 0, val total: Int = 0, val gaps: Int = 0, val joining: Int = 0)
/** NoArchive: the account has no history archive at all. */
enum class RestorePhase { None, Restoring, Joining, Done, NoArchive }

data class Badge(val unread: Int, val mentions: Int)
data class HomeView(val loaded: Boolean, val servers: List<ServerView>, val dmBadge: Badge, val voiceRows: List<VoiceRowView> = emptyList())
data class ServerView(val id: String, val name: String, val badge: Badge, val channels: List<ChannelView>) { override fun toString() = "ServerView(id=$id, ${name.length}, $badge, $channels)" }
enum class ChannelKind { Text, Voice, Category, Other }
data class ChannelView(val id: String, val name: String, val kind: ChannelKind, val parentId: String?, val position: Int, val isPrivate: Boolean, val badge: Badge) {
    override fun toString() = "ChannelView(id=$id, ${name.length}, $kind, $parentId, $position, $isPrivate, $badge)"
}

data class DmsView(val loaded: Boolean, val rows: List<DmRowView>)
data class DmRowView(val id: String, val isGroup: Boolean, val title: String, val people: List<PersonView>, val last: LastLine?, val badge: Badge) {
    override fun toString() = "DmRowView(id=$id, $isGroup, ${title.length}, $people, $last, $badge)"
}
enum class LineKind { Text, Picture, File, Other, Deleted, CannotRead, Blocked }
/** [day]: which day [atMs] was against today, in the phone's offset: the phone words it, the engine decides it. */
data class LastLine(val authorIsMe: Boolean, val author: String, val text: String, val atMs: Long, val kind: LineKind, val day: DayHint = DayHint.Today) {
    override fun toString() = "LastLine($authorIsMe, ${author.length}, ${text.length}, $kind, $day)"
}
enum class DayHint { Today, Yesterday, ThisWeek, Older }
data class PersonView(val id: String, val name: String, val handle: String, val isBot: Boolean) { override fun toString() = "PersonView(id=$id, ${name.length}, ${handle.length}, $isBot)" }

/** What the page shows besides its rows: one mapping for both phones, the engine's (SURFACE.md's ConversationState; named so here, as the screens have a ConversationState of their own). */
sealed interface PageState {
    data object Ready : PageState
    data object Joining : PageState
    data class NotAMember(val rejoin: Boolean) : PageState
    data object Unsupported : PageState
    data class Failed(val reason: FailReason, val code: String, val canRetry: Boolean) : PageState
}
enum class FailReason { FeedRefused, FeedInvalid, Open }
enum class Earlier { Idle, Loading, Failed, NoMore }
data class ConversationView(
    val id: String, val isDm: Boolean, val title: String, val serverId: String?, val serverName: String?, val people: List<PersonView>, val state: PageState,
    val earlier: Earlier, val joinedLater: Boolean, val rows: List<RowView>, val newFromKey: String?,
) {
    override fun toString() = "ConversationView(id=$id, $isDm, ${title.length}, $state, $earlier, $joinedLater, ${rows.size}, $newFromKey)"
}
sealed interface RowView {
    data class Day(val key: String, val dayStartMs: Long) : RowView
    data class Message(val message: MessageView) : RowView
    /** Earlier messages that were not shared with this device, or ([unchecked]) that could not be checked yet: one line, no message. */
    data class HistoryGap(val key: String, val unchecked: Boolean) : RowView
}
/** Where a message came from: live, this account's archive, or history another member shared ([by], where it is known). */
sealed interface Origin {
    data object Live : Origin
    data object Archive : Origin
    data class Shared(val by: PersonView?) : Origin
}
enum class MessageState { Sent, Sending, Failed, CannotRead, Deleted }
/** A message's text as the desktop's markdown reads it, in the body's order. What a person wrote prints as its length. */
sealed interface BlockView {
    data class Text(val spans: List<SpanView>) : BlockView
    data class Code(val text: String, val lang: String?) : BlockView { override fun toString() = "Code(${text.length}, ${lang?.length})" }
    data class Quote(val spans: List<SpanView>) : BlockView
    /** [level]: 1 to 3. */
    data class Heading(val level: Int, val spans: List<SpanView>) : BlockView
    data class ListBlock(val ordered: Boolean, val start: Int, val items: List<ListItemView>) : BlockView
    /** Each cell is its runs. */
    data class Table(val head: List<List<SpanView>>, val rows: List<List<List<SpanView>>>) : BlockView
}
data class ListItemView(val spans: List<SpanView>, val nested: NestedListView?)
/** One level, as the desktop: its items are their runs. */
data class NestedListView(val ordered: Boolean, val start: Int, val items: List<List<SpanView>>)
/** One run, one style. [shown]: a bare link as the phones show it; [link] the address it opens; [text] what is copied. [spoiler]: its number in the message. */
data class SpanView(
    val text: String, val strong: Boolean = false, val em: Boolean = false, val strike: Boolean = false, val code: Boolean = false, val muted: Boolean = false,
    val spoiler: Int? = null, val link: String? = null, val shown: String? = null, val mention: MentionView? = null, val emoji: EmojiView? = null,
) {
    override fun toString() = "SpanView(${text.length}, $strong, $em, $strike, $code, $muted, $spoiler, ${link?.length}, ${shown?.length}, $mention, $emoji)"
}
sealed interface MentionView {
    data class Person(val id: String, val me: Boolean) : MentionView
    data class Everyone(val me: Boolean) : MentionView
    data class Here(val me: Boolean) : MentionView
    data object Unknown : MentionView
    /** [id] null: "#unknown", a channel this person may not see. */
    data class Channel(val id: String?) : MentionView
}
data class EmojiView(val name: String, val id: String) { override fun toString() = "EmojiView(${name.length}, $id)" }
data class MessageView(
    val key: String, val id: String?, val seq: Long?, val author: PersonView?, val own: Boolean, val fromThisPhone: Boolean, val atMs: Long, val text: String,
    val body: List<BlockView>, val state: MessageState, val failure: String?, val edited: Boolean, val startsGroup: Boolean, val reply: ReplyView?, val reactions: List<ReactionView>,
    val mentionsMe: Boolean, val hasFiles: Boolean, val origin: Origin = Origin.Live,
    /** Removed, and this device could not check who removed it. */
    val removalUnchecked: Boolean = false,
    /** From somebody this person blocked: one line until it is shown. */
    val blocked: Boolean = false,
    /** "Shared by {name}" under this message: the last of a run, within one group, that one member shared. */
    val sharedBelow: PersonView? = null,
) {
    override fun toString() = "MessageView(key=$key, $author, $own, ${text.length}, $state, $failure, $edited, $startsGroup, $reply, $reactions, $origin, $removalUnchecked, $blocked, $sharedBelow)"
}
enum class ReplyState { There, Deleted, Missing }
/** [blocked]: a quote of somebody this person blocked, of whose words nothing shows. */
data class ReplyView(val id: String, val state: ReplyState, val author: PersonView?, val excerpt: String, val blocked: Boolean = false, val mine: Boolean = false) {
    override fun toString() = "ReplyView(id=$id, $state, $author, ${excerpt.length}, $blocked, $mine)"
}
data class ReactionView(val emoji: String, val count: Int, val mine: Boolean)
