package chat.dilla.app

import chat.dilla.conversation.Content
import chat.dilla.conversation.ConversationAction
import chat.dilla.conversation.ConversationRow
import chat.dilla.conversation.ConversationState
import chat.dilla.conversation.Older
import chat.dilla.conversation.Outdated
import chat.dilla.conversation.WhyFailed
import chat.dilla.conversation.Place
import chat.dilla.conversation.WhyGap
import chat.dilla.design.Motion
import chat.dilla.design.initialsOf
import chat.dilla.home.DmPreview
import chat.dilla.home.DmRow
import chat.dilla.home.DmsAction
import chat.dilla.home.DmsState
import chat.dilla.home.CallLost
import chat.dilla.home.HomeAction
import chat.dilla.home.HomeRow
import chat.dilla.home.HomeRows
import chat.dilla.home.HomeState
import chat.dilla.home.HomeTab
import chat.dilla.home.ServerHead
import chat.dilla.home.TabMarks
import chat.dilla.model.CallBar
import chat.dilla.model.ConnectionLine
import chat.dilla.model.Emoji
import chat.dilla.model.Enclosed
import chat.dilla.model.Excerpt
import chat.dilla.model.FieldAction
import chat.dilla.model.FieldClosed
import chat.dilla.model.FieldPlace
import chat.dilla.model.FieldState
import chat.dilla.model.Host
import chat.dilla.model.Link
import chat.dilla.model.Item
import chat.dilla.model.OpenedParts
import chat.dilla.model.Opened
import chat.dilla.model.MessageAction
import chat.dilla.model.textOf
import chat.dilla.model.Block
import chat.dilla.model.Loadable
import chat.dilla.model.Mark
import chat.dilla.model.MessageActionKind
import chat.dilla.model.MessageBody
import chat.dilla.model.MessageMark
import chat.dilla.model.MessageRow
import chat.dilla.model.Person
import chat.dilla.model.Presence
import chat.dilla.model.Reaction
import chat.dilla.model.RemoteId
import chat.dilla.model.ReplyLine
import chat.dilla.model.Returned
import chat.dilla.model.Span
import chat.dilla.model.excerpt
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.delay
import java.time.Instant
import java.time.ZoneId
import kotlinx.coroutines.launch

/** Times and days as finished short text, in the phone's own way and offset. */
interface Texts {
    val utcOffsetMinutes: Int
    fun time(atMs: Long): String
    /** "Today", "Yesterday", or the date. */
    fun day(dayStartMs: Long): String
    /** When a DM's newest message came, by the engine's [day]: the time today, "Yesterday", the weekday this week, else the date. */
    fun lastAt(atMs: Long, day: DayHint): String
}

/**
 * A page that shows the client's state, read at once and anew with every change of the [session]. Each reading asks the client's status first: an
 * account that is not on this phone any more (revoked, or signed out) is forgotten and Start comes, and the page publishes nothing of that reading.
 */
abstract class Watching<S, A, T>(first: S, protected val session: Session, protected val nav: Navigator, scope: CoroutineScope, io: CoroutineDispatcher) :
    Model<S, A>(first, scope, io) {
    /** What the page shows, from the client; on [io]. */
    protected abstract fun fetch(status: StatusView): T
    protected abstract fun publish(seen: T)
    protected fun read() = ask({ session.client().status().let { status -> status to (if (status.phase.isGone) null else fetch(status)) } }) { result ->
        result.onSuccess { (status, seen) -> if (seen == null) { session.forget(status.failure); nav.reset(Page.Start) } else publish(seen) }
        // No client and no account to start: the account went before a page could read it.
        result.onFailure { if (session.instance == null) nav.reset(Page.Start) }
    }
    protected fun watch() { scope.launch { session.changes.collect { read() } } }
}

/** The account is not on this phone any more. */
internal val Phase.isGone: Boolean get() = this == Phase.Revoked || this == Phase.NoAccount

private val nowhere = checkNotNull(Host.of("unknown.invalid"))
internal fun hostOf(host: String?): Host = host?.let(Host::of) ?: nowhere
internal fun markOf(badge: Badge): Mark = if (badge.mentions > 0) Mark.Mention(badge.mentions) else if (badge.unread > 0) Mark.New(badge.unread) else Mark.None
private fun excerptOf(text: String): Excerpt = MessageBody.Text(listOf(Span.Plain(text))).excerpt() ?: Excerpt.Hidden
private val noMarks = TabMarks(Mark.None, Mark.None)
internal fun personOf(host: Host, person: PersonView) = Person(RemoteId(host, person.id), person.name, person.handle, initialsOf(person.name), null, person.isBot, Presence.Unknown)

/**
 * Home: one server and its channels, the first of them until another is chosen. Before the list was read there is no number; nothing invented stands
 * in for what is not known. An account that is not on this phone any more leads back to Start.
 */
class HomeModel(session: Session, nav: Navigator, scope: CoroutineScope, io: CoroutineDispatcher, private val calling: Calling? = null) :
    Watching<HomeState, HomeAction, HomeSeen>(HomeState(null, null, HomeRows.Loading, null, noMarks, null), session, nav, scope, io) {
    private var server: String? = null
    private var folded = emptySet<String>()
    private var expiry: Job? = null
    private var last: HomeSeen? = null
    private var room: RoomView? = null
    init {
        watch()
        calling?.let { calling -> scope.launch { calling.call.changes.collect { read() } } }
    }

    override fun fetch(status: StatusView) = HomeSeen(hostOf(session.host), status, session.client().home(), calling?.read(session.voices()))
    override fun publish(seen: HomeSeen) {
        last = seen
        room = seen.room?.let { calling?.seen(it) }
        show()
    }

    private fun show() {
        val (host, status, home) = last ?: return
        val history = session.history(status.restore)
        // A finished restore goes after a while: the page reads again then, once.
        expiry?.cancel()
        expiry = history.endsIn?.let { left -> scope.launch { delay(left); read() } }
        val bar = room?.let { calling?.bar(it) }
        val lost = calling?.desk?.lost?.takeIf { bar == null }
        now.value = homeState(host, status, home, server, folded).copy(
            restored = history.progress, hasGaps = history.hasGaps, noArchive = history.noArchive, callBar = bar,
            callLost = lost?.let { CallLost(it.room, dropped = true) },
        )
    }

    override fun send(action: HomeAction) {
        when (action) {
            is HomeAction.OpenChannel -> nav.go(Page.Conversation(action.id.id))
            is HomeAction.ToggleCategory -> { folded = if (action.id.id in folded) folded - action.id.id else folded + action.id.id; show() }
            is HomeAction.OpenServer -> { server = action.id.id; show() }
            is HomeAction.MarkRead -> ask({ session.client().markRead(action.id.id) }) {}
            is HomeAction.Tab -> if (action.tab == HomeTab.Messages) nav.reset(Page.Dms)
            HomeAction.CloseHistory -> { last?.status?.restore?.let(session::closeHistory); show() }
            is HomeAction.OpenVoice -> openVoice(action.id.id)
            is HomeAction.OnCall -> calling?.let { it.desk.onBar(action.action, it.call, nav, it::dock); read() }
            HomeAction.Rejoin -> calling?.let { calling -> calling.desk.lost?.let { calling.desk.join(calling.call, it.channelId) { read() } } }
            else -> Unit
        }
    }

    /** The room of the call in it opens; else the channel before joining it, which sends nothing. */
    private fun openVoice(channelId: String) {
        val calling = calling ?: return
        val from = nav.top
        if (calling.call.isLive && calling.desk.last?.let { it.channelId == channelId && it.end == null } == true) return nav.go(Page.VoiceRoom(channelId))
        ask({ hostOf(session.host) to session.voices().voicePreview(channelId) }) { result ->
            result.onSuccess { (host, preview) -> if (nav.top == from) nav.go(Page.VoicePreview(channelId, previewOf(host, preview))) }
        }
    }
}

/** What Home reads. */
data class HomeSeen(val host: Host, val status: StatusView, val home: HomeView, val room: RoomSeen? = null)

internal fun connectionOf(connection: Connection): ConnectionLine? = when (connection) {
    Connection.Offline -> ConnectionLine.Offline
    // As the iPhone: while it connects again, the page catches up with what it missed.
    Connection.Connecting -> ConnectionLine.CatchingUp
    Connection.Online -> null
}

/** Without a category first, then each category with its channels, all by their position. A folded category shows those with something unread. */
internal fun homeState(host: Host, status: StatusView, home: HomeView, chosen: String?, folded: Set<String>): HomeState {
    val tabs = TabMarks(markOf(home.dmBadge), Mark.None)
    val connection = connectionOf(status.connection)
    if (!home.loaded) return HomeState(null, connection, HomeRows.Loading, null, tabs, null)
    val server = home.servers.firstOrNull { it.id == chosen } ?: home.servers.firstOrNull()
        ?: return HomeState(null, connection, HomeRows.NoServer(host, status.username), null, tabs, null)
    val elsewhere = home.servers.filter { it !== server }.sumOf { it.badge.mentions }
    val voice = home.voiceRows.filter { it.serverId == server.id }.associateBy { it.channelId }
    fun row(channel: ChannelView): HomeRow? = when (channel.kind) {
        ChannelKind.Text -> HomeRow.Channel(RemoteId(host, channel.id), channel.name, null, markOf(channel.badge), isPrivate = channel.isPrivate)
        ChannelKind.Voice -> voice[channel.id].let { there ->
            HomeRow.Voice(RemoteId(host, channel.id), channel.name, there?.people?.map { voicePersonOf(host, it) }.orEmpty(), there?.isAfk == true, there?.count ?: 0)
        }
        else -> null
    }
    val byPosition = server.channels.sortedBy { it.position }
    val categories = byPosition.filter { it.kind == ChannelKind.Category }
    val rows = buildList {
        byPosition.filter { it.kind != ChannelKind.Category && (it.parentId == null || categories.none { c -> c.id == it.parentId }) }.mapNotNullTo(this, ::row)
        for (category in categories) {
            val inside = byPosition.filter { it.parentId == category.id }.mapNotNull { channel -> row(channel)?.let { channel to it } }
            val isFolded = category.id in folded
            val shown = if (isFolded) inside.filter { (channel, _) -> channel.badge.unread > 0 || channel.badge.mentions > 0 } else inside
            add(HomeRow.Category(RemoteId(host, category.id), category.name, isFolded, shown.size, inside.size))
            shown.mapTo(this) { it.second }
        }
    }
    return HomeState(ServerHead(RemoteId(host, server.id), server.name, online = 0, inVoice = voice.values.sumOf { it.count }, mentionsElsewhere = elsewhere), connection, HomeRows.Ready(rows), null, tabs, null)
}

/** The direct messages, the newest first. Writing to somebody new comes later. */
class DmsModel(
    session: Session, private val texts: Texts, nav: Navigator, scope: CoroutineScope, io: CoroutineDispatcher, private val clock: () -> Long = System::currentTimeMillis,
    private val calling: Calling? = null,
) :
    Watching<DmsState, DmsAction, Pair<DmsState, RoomSeen?>>(DmsState(Loadable.Loading, online = 0, connection = null, callBar = null, noMarks), session, nav, scope, io) {
    init {
        watch()
        calling?.let { calling -> scope.launch { calling.call.changes.collect { read() } } }
        // A row's time says "Yesterday" or the weekday by the day it is: when the day turns, the list is read again.
        scope.launch { while (true) { delay(untilTomorrow(clock())); read() } }
    }
    override fun fetch(status: StatusView) =
        dmsState(hostOf(session.host), session.client().dms(texts.utcOffsetMinutes), session.client().home(), texts) to calling?.read(session.voices())
    override fun publish(seen: Pair<DmsState, RoomSeen?>) { now.value = seen.first.copy(callBar = seen.second?.let { calling?.seen(it) }?.let { calling?.bar(it) }) }
    override fun send(action: DmsAction) {
        when (action) {
            is DmsAction.Open -> nav.go(Page.Conversation(action.id.id))
            is DmsAction.MarkRead -> ask({ session.client().markRead(action.id.id) }) {}
            is DmsAction.OnCall -> calling?.let { it.desk.onBar(action.action, it.call, nav, it::dock); read() }
            is DmsAction.Tab -> if (action.tab == HomeTab.Home) nav.reset(Page.Home)
            else -> Unit
        }
    }
}

/** From [now] to a second after the next midnight, in the phone's own zone. */
internal fun untilTomorrow(now: Long, zone: ZoneId = ZoneId.systemDefault()): Long {
    val tomorrow = Instant.ofEpochMilli(now).atZone(zone).toLocalDate().plusDays(1).atStartOfDay(zone).toInstant().toEpochMilli()
    return tomorrow - now + 1_000
}

internal fun dmsState(host: Host, dms: DmsView, home: HomeView, texts: Texts): DmsState {
    val tabs = TabMarks(markOf(home.dmBadge), Mark.None)
    if (!dms.loaded) return DmsState(Loadable.Loading, 0, null, null, tabs)
    val rows = dms.rows.map { row ->
        val last = row.last
        val excerpt = when (last?.kind) {
            null, LineKind.Deleted -> null
            LineKind.Text -> excerptOf(last.text)
            LineKind.Picture -> Excerpt.Holds(Enclosed.Picture)
            LineKind.File -> Excerpt.Holds(Enclosed.File)
            LineKind.Other -> Excerpt.Holds(Enclosed.Other)
            LineKind.CannotRead -> Excerpt.Hidden
            LineKind.Blocked -> Excerpt.Blocked
        }
        val preview = when {
            last == null || excerpt == null -> DmPreview.NoMessages
            // Of a blocked person no name either.
            last.kind == LineKind.Blocked -> DmPreview.FromThem(Excerpt.Blocked)
            last.authorIsMe -> DmPreview.FromYou(excerpt)
            row.isGroup -> DmPreview.FromMember(last.author, excerpt)
            else -> DmPreview.FromThem(excerpt)
        }
        DmRow(RemoteId(host, row.id), row.people.map { personOf(host, it) }, row.title, preview, last?.let { texts.lastAt(it.atMs, it.day) } ?: "", markOf(row.badge), muted = false, callTime = null)
    }
    return DmsState(Loadable.Ready(rows), 0, null, null, tabs)
}

/**
 * A conversation: history, older pages, sending, and what comes. A row keeps its key from the outbox to sent. A send that is refused gives its
 * words back to the field. Typing, news, pins, threads, edits, files and mentions come later.
 */
class ConversationModel(
    session: Session, private val id: String, private val texts: Texts, nav: Navigator, scope: CoroutineScope, io: CoroutineDispatcher,
    private val clock: () -> Long = System::currentTimeMillis,
    /** Where a copied text goes: the phone's clipboard, marked sensitive (copyToClipboard). */
    private val clipboard: (String) -> Unit = {},
    private val calling: Calling? = null,
) : Watching<ConversationState, ConversationAction, Triple<Host, ConversationView?, RoomSeen?>>(
    ConversationState(RemoteId(nowhere, id), Place.Channel("", "", null), Content.Loading(slow = false), FieldState.Open("", FieldPlace.Channel(""))), session, nav, scope, io,
) {
    private var returned = emptyList<Returned>()
    private var last: Pair<Host, ConversationView?>? = null
    /**
     * What the person opened here, until they leave; and by message its text when something in it was opened. It stays open while the
     * message reads the same, also when a reading between had no rows (the page loading again, or failed) and the edit came then.
     */
    private var opened = OpenedParts()
    private var openedOver = emptyMap<String, String>()
    /** Whether the list stands at the newest message, as the screen last said; and the newest that was marked read there, once each (as the iPhone). */
    private var atNewest = false
    private var readUpTo: String? = null
    init {
        ask({ session.client().open(id) }) { read() }
        watch()
        calling?.let { calling -> scope.launch { calling.call.changes.collect { read() } } }
    }

    private var bar: CallBar? = null
    override fun fetch(status: StatusView) =
        Triple(hostOf(session.host), session.client().conversation(id, texts.utcOffsetMinutes), calling?.read(session.voices()))
    override fun publish(seen: Triple<Host, ConversationView?, RoomSeen?>) {
        last = seen.first to seen.second
        bar = seen.third?.let { calling?.seen(it) }?.let { calling?.bar(it) }
        show()
    }
    /** Since when the page has been joining with nothing to show: after Motion.slowConnectionAfter it says it takes longer. */
    private var joiningSince: Long? = null
    private fun show() {
        val (host, view) = last ?: return
        val waits = view == null || view.state == PageState.Joining && view.rows.isEmpty()
        val since = if (waits) joiningSince ?: clock().also { joiningSince = it } else null.also { joiningSince = null }
        val slow = since != null && clock() - since >= SLOW_MS
        if (since != null && !slow) scope.launch { delay(SLOW_MS - (clock() - since)); show() }
        val messages = view?.rows.orEmpty().mapNotNull { (it as? RowView.Message)?.message }
        // An edited message has other places in its text: what was open there closes again (the ruling, as the iPhone).
        for (message in messages) if (openedOver[message.key]?.let { it != message.text } == true) {
            opened = opened.edited(message.key)
            openedOver = openedOver + (message.key to message.text)
        }
        now.value = conversationState(host, id, view, returned, slow, texts, opened).copy(callBar = bar)
        // The screen says "at the newest" only when that changes: what comes meanwhile is read here.
        if (atNewest) markRead(messages.lastOrNull()?.key)
    }

    /** Marks the conversation read for [newest], once; [again]: the screen came to the newest, which is read each time it does. */
    private fun markRead(newest: String?, again: Boolean = false) {
        if (!again && newest == readUpTo) return
        readUpTo = newest
        ask({ session.client().markRead(id) }) {}
    }

    override fun leave() { CoroutineScope(io).launch { runCatching { session.client().close(id) } } }

    override fun send(action: ConversationAction) {
        when (action) {
            ConversationAction.Back -> nav.back()
            is ConversationAction.OnCall -> calling?.let { it.desk.onBar(action.action, it.call, nav, it::dock); read() }
            // The engine keeps the older messages' state, and says when it changes.
            ConversationAction.LoadOlder -> if (last?.second?.earlier != Earlier.Loading) ask({ session.client().loadEarlier(id) }) {}
            ConversationAction.OpenAgain -> ask({ session.client().open(id) }) { read() }
            is ConversationAction.Act -> {
                copy(action)
                // A spoiler, a blocked author's words, the reactions: open until the page is left.
                opened.after(action.id, action.action).takeIf { it != opened }?.let { now ->
                    opened = now
                    last?.second?.rows?.firstNotNullOfOrNull { (it as? RowView.Message)?.message?.takeIf { message -> message.key == action.id } }?.let { openedOver = openedOver + (it.key to it.text) }
                    show()
                }
            }
            is ConversationAction.AtNewest -> {
                atNewest = action.isThere
                if (action.isThere) markRead(last?.second?.rows?.lastOrNull { it is RowView.Message }?.let { (it as RowView.Message).message.key }, again = true)
            }
            is ConversationAction.Field -> (action.action as? FieldAction.Send)?.written?.text?.takeIf { it.isNotBlank() }?.let { text ->
                ask({ session.client().send(id, text, null) }) { result ->
                    result.onFailure {
                        // What could not be sent comes back to the field, which puts it before its own words.
                        ask({ runCatching { session.client().takeBack(id) }.getOrNull() ?: text }) { back ->
                            returned = returned + Returned((returned.maxOfOrNull { it.number } ?: 0) + 1, back.getOrDefault(text))
                            show()
                        }
                    }
                }
            }
            else -> Unit
        }
    }

    /**
     * The text a copy asks for: "Copy text" the message's text, "copy" of a code block its code as the engine gives it, which is what is
     * drawn. Nothing of a message that shows no text (removed, unreadable, of somebody this person blocked) or that is gone.
     */
    /**
     * "Copy text": what the engine copies by the desktop's rule (copyText), with the numbers of the spoilers the person opened in
     * that message; the rest it copies as hidden. "copy" of a code block: its code alone. Of a blocked message nothing.
     */
    private fun copy(action: ConversationAction.Act) {
        val (host, view) = last ?: return
        val message = view?.rows.orEmpty().firstNotNullOfOrNull { (it as? RowView.Message)?.message?.takeIf { message -> message.key == action.id } } ?: return
        if (message.blocked || message.state == MessageState.Deleted || message.state == MessageState.CannotRead) return
        when (val asked = action.action) {
            is MessageAction.Do -> if (asked.kind == MessageActionKind.CopyText) {
                val spans = bodyOf(host, message.body).spans
                val revealed = opened[message.key].hidden.mapNotNull { (spans.getOrNull(it) as? Span.Spoiler)?.secret }.distinct().sorted()
                ask({ session.client().copyText(id, message.key, revealed) }) { result -> result.getOrNull()?.let(clipboard) }
            }
            is MessageAction.CopyCode -> (message.body.getOrNull(asked.at) as? BlockView.Code)?.text?.let(clipboard)
            else -> {}
        }
    }
}

private val SLOW_MS = Motion.slowConnectionAfter.ms.toLong()

/** The engine's page as the screens draw it. [slow]: it has been joining with nothing to show for a while. */
internal fun conversationState(host: Host, id: String, view: ConversationView?, returned: List<Returned>, slow: Boolean, texts: Texts, opened: OpenedParts = OpenedParts()): ConversationState {
    val field = FieldState.Open("", FieldPlace.Channel(""), returned = returned)
    if (view == null) return ConversationState(RemoteId(host, id), Place.Channel("", "", null), Content.Loading(slow), field)
    val rows = buildList {
        for (row in view.rows) when (row) {
            is RowView.Day -> add(ConversationRow.Day(row.key, texts.day(row.dayStartMs)))
            is RowView.HistoryGap -> add(ConversationRow.Gap(row.key, if (row.unchecked) WhyGap.Unchecked else WhyGap.NotShared))
            is RowView.Message -> {
                if (row.message.key == view.newFromKey) add(ConversationRow.New)
                add(ConversationRow.Message(messageRow(host, row.message, texts, opened[row.message.key])))
                // Under the run of messages that one member shared, once (round 5): the engine says where it ends.
                row.message.sharedBelow?.let { add(ConversationRow.SharedBy("shared-${row.message.key}", it.name)) }
            }
        }
    }
    val place = when {
        view.isDm && view.people.size == 1 -> view.people.single().let { peer -> Place.Dm(personOf(host, peer), "@${peer.handle}") }
        view.isDm -> Place.Group(view.title, view.people.size + 1)
        else -> Place.Channel(view.title, view.serverName ?: "", null)
    }
    val fieldPlace = if (view.isDm) FieldPlace.Person(view.title) else FieldPlace.Channel(view.title)
    val fieldState = when (view.state) {
        is PageState.NotAMember -> FieldState.Closed(FieldClosed.WaitsToBeLetIn)
        PageState.Unsupported -> FieldState.Closed(FieldClosed.WaitsForUpdate)
        else -> field.copy(place = fieldPlace)
    }
    val older = when (view.earlier) {
        Earlier.Idle -> Older.Offered
        Earlier.Loading -> Older.Loading
        Earlier.Failed -> Older.Failed
        Earlier.NoMore -> Older.None
    }
    val content = when (val state = view.state) {
        // A failure is said as one, never as an empty page or a wait.
        is PageState.Failed -> Content.Failed(
            when (state.reason) {
                FailReason.FeedRefused -> WhyFailed.FeedRefused
                FailReason.FeedInvalid -> WhyFailed.FeedInvalid
                FailReason.Open -> WhyFailed.Open(state.code)
            },
            state.canRetry,
        )
        PageState.Unsupported -> Content.WaitsForUpdate(host.shown, Outdated.App)
        PageState.Joining -> if (rows.isEmpty()) Content.Loading(slow) else Content.Rows(rows, older, joinedLater = view.joinedLater)
        else -> Content.Rows(rows, older, joinedLater = view.joinedLater)
    }
    return ConversationState(RemoteId(host, view.id), place, content, fieldState)
}

private fun messageRow(host: Host, message: MessageView, texts: Texts, opened: Opened): MessageRow {
    // Of somebody this person blocked the row carries no name: the engine keeps it for when they ask to see the message.
    val author = message.author?.takeUnless { message.blocked }?.let { personOf(host, it) }
        ?: Person(RemoteId(host, message.author?.id ?: "unknown"), "", "", "", null, isBot = false, Presence.Unknown)
    val body = when (message.state) {
        MessageState.Deleted -> MessageBody.Deleted(isChecked = !message.removalUnchecked)
        MessageState.CannotRead -> MessageBody.Unreadable
        // Of somebody this person blocked nothing shows before they ask for it; showing it comes later.
        // Of somebody this person blocked nothing shows before they ask for it; then the words, still without the name.
        else -> if (message.blocked) MessageBody.Blocked(shown = bodyOf(host, message.body).takeIf { opened.blocked }) else bodyOf(host, message.body)
    }
    val marks = buildSet {
        if (message.state == MessageState.Sending) add(MessageMark.Sending)
        if (message.state == MessageState.Failed) add(MessageMark.NotSent)
        if (message.edited) add(MessageMark.Edited)
        when (val origin = message.origin) {
            Origin.Live -> Unit
            Origin.Archive -> add(MessageMark.FromArchive)
            is Origin.Shared -> origin.by?.let { add(MessageMark.SharedBy(it.name)) }
        }
    }
    val reply = message.reply?.let { reply ->
        when (reply.state) {
            ReplyState.There -> if (reply.blocked) ReplyLine.To("", Excerpt.Blocked) else ReplyLine.To(reply.author?.name ?: "", excerptOf(reply.excerpt), mine = reply.mine)
            ReplyState.Deleted -> ReplyLine.Deleted
            ReplyState.Missing -> ReplyLine.Missing
        }
    }
    val reactions = message.reactions.map { Reaction(Emoji.Sign(it.emoji, it.emoji), it.count, it.mine) }
    val actions = if (body is MessageBody.Text) listOf(MessageActionKind.CopyText) else emptyList()
    return MessageRow(message.key, author, message.own, texts.time(message.atMs), message.startsGroup, body, reply, reactions = reactions, marks = marks, actions = actions, opened = opened)
}

/**
 * The engine's body as the screens draw it: its blocks, and all their words in a row for an excerpt and the spoilers' numbers. A spoiler of
 * several runs is one hidden piece. A link shows the engine's short text and opens the whole address; people and channels lead by their ids;
 * "@everyone", "@here", one nobody knows, a channel this person may not see and a server's emoji stand as their text.
 */
internal fun bodyOf(host: Host, body: List<BlockView>): MessageBody.Text {
    fun spans(runs: List<SpanView>): List<Span> = buildList {
        var at = 0
        while (at < runs.size) {
            val run = runs[at]
            val hidden = run.spoiler
            if (hidden != null) {
                var end = at
                while (end < runs.size && runs[end].spoiler == hidden) end++
                add(Span.Spoiler(runs.subList(at, end).joinToString("") { it.text }, secret = hidden))
                at = end
                continue
            }
            val link = run.link?.let { Link.of(it) }
            add(
                // A link first: a run that is also a mention is drawn as the link, as the desktop draws a named link's words (and the iPhone).
                if (link != null) Span.Link(link, run.shown ?: run.text) else when (val to = run.mention) {
                    is MentionView.Person -> Span.Mention(RemoteId(host, to.id), run.text.removePrefix("@"), you = to.me)
                    is MentionView.Channel -> to.id?.let { Span.ChannelLink(RemoteId(host, it), run.text.removePrefix("#")) } ?: Span.Plain(run.text)
                    // "@everyone" and "@here" lead nowhere: as a mention of you where they mean you, else strong (as the iPhone).
                    is MentionView.Everyone -> if (to.me) Span.Mention(RemoteId(host, ""), run.text.removePrefix("@"), you = true) else Span.Styled(run.text, strong = true)
                    is MentionView.Here -> if (to.me) Span.Mention(RemoteId(host, ""), run.text.removePrefix("@"), you = true) else Span.Styled(run.text, strong = true)
                    MentionView.Unknown -> Span.Plain(run.text)
                    null -> when {
                        run.code -> Span.Code(run.text)
                        run.muted -> Span.Muted(run.text)
                        run.strong || run.em || run.strike -> Span.Styled(run.text, run.strong, run.em, run.strike)
                        else -> Span.Plain(run.text)
                    }
                },
            )
            at++
        }
    }
    fun items(list: List<List<SpanView>>, ordered: Boolean, start: Int) = Block.Items(ordered, start, list.map { Item(spans(it)) })
    val blocks = body.map { block ->
        when (block) {
            is BlockView.Text -> Block.Paragraph(spans(block.spans))
            is BlockView.Code -> Block.Code(block.text, block.lang)
            is BlockView.Quote -> Block.Quote(spans(block.spans))
            is BlockView.Heading -> Block.Heading(block.level, spans(block.spans))
            is BlockView.ListBlock -> Block.Items(block.ordered, block.start, block.items.map { item -> Item(spans(item.spans), item.nested?.let { items(it.items, it.ordered, it.start) }) })
            is BlockView.Table -> Block.Table(block.head.map(::spans), block.rows.map { row -> row.map(::spans) })
        }
    }
    return textOf(blocks)
}
