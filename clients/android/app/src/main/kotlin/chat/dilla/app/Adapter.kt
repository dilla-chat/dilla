package chat.dilla.app

import chat.dilla.engine.KeyStoreException
import chat.dilla.engine.canonicalAddress as engineCanonicalAddress
import chat.dilla.engine.setRoots as engineSetRoots
import chat.dilla.engine.Engine as Generated
import chat.dilla.engine.EngineException as Refusal
import chat.dilla.engine.KeyStore as GeneratedKeyStore
import chat.dilla.engine.PhoneClient as GeneratedClient
import chat.dilla.engine.SignInFlow as GeneratedFlow

/**
 * The generated binding of clients/phone-engine (`chat.dilla.engine`) behind the app's own interfaces of Engine.kt: the one place that knows its
 * types. Every refusal becomes [EngineException] with its code; the generated records become the app's, field for field.
 */
internal inline fun <T> refusing(call: () -> T): T = try {
    call()
} catch (refusal: Refusal.Refused) {
    // The code alone: anything that comes after it ("E_STORE(…)") is no part of it, and is passed on nowhere.
    throw EngineException(refusal.code.substringBefore('('), refusal.seconds?.toLong())
}

object EngineCalls : EngineLibrary {
    override fun setRoots(roots: List<ByteArray>) = engineSetRoots(roots)
    override fun canonicalAddress(text: String, allowLoopback: Boolean): String = refusing { engineCanonicalAddress(text, allowLoopback) }
}

/** The engine over [root], with the phone's [keys]. [allowLoopback] only where the app can be debugged (the walk's test host is on the loopback). */
fun openEngine(root: String, keys: KeyStore, allowLoopback: Boolean): Engine = refusing { EngineOf(Generated.open(root, KeysOf(keys), allowLoopback)) }

/** The keystore, as the engine calls it from its own threads: any failure of the phone's is Unavailable, with nothing of it said. */
private class KeysOf(private val keys: KeyStore) : GeneratedKeyStore {
    private inline fun <T> kept(call: () -> T): T = try { call() } catch (failure: Exception) { throw KeyStoreException.Unavailable() }
    override fun get(account: String): ByteArray? = kept { keys.get(account) }
    override fun set(account: String, secret: ByteArray) = kept { keys.set(account, secret) }
    override fun delete(account: String) = kept { keys.delete(account) }
}

private class EngineOf(private val engine: Generated) : Engine {
    override fun instances() = refusing { engine.instances() }.map { InstanceRowView(it.id, it.address, it.host) }
    override fun signIn(address: String): SignInFlow = FlowOf(refusing { engine.signIn(address) })
    override fun start(instanceId: String): PhoneClient = ClientOf(refusing { engine.start(instanceId) })
}

private class FlowOf(private val flow: GeneratedFlow) : SignInFlow {
    override fun instanceId() = flow.instanceId()
    override fun address() = flow.address()
    override fun login(username: String, password: String) = owed(refusing { flow.login(username, password) })
    override fun code(code: String) = refusing { flow.code(code) }
    override fun addDevice(recoveryKey: String) = enrolled(refusing { flow.addDevice(recoveryKey) })
    override fun addDeviceWithBackupCode(backupCode: String, recoveryKey: String) = enrolled(refusing { flow.addDeviceWithBackupCode(backupCode, recoveryKey) })
    override fun end() = flow.end()
    override fun passkeyPage(): String = refusing { flow.passkeyPage() }
    override fun passkeyResult(): Owed = owed(refusing { flow.passkeyResult() })
    override fun cancelPasskey() = flow.cancelPasskey()
    private fun owed(owed: chat.dilla.engine.Owed): Owed = when (owed) {
        chat.dilla.engine.Owed.NOTHING -> Owed.Nothing
        chat.dilla.engine.Owed.CODE -> Owed.Code
        chat.dilla.engine.Owed.PASSKEY -> Owed.Passkey
    }
    private fun enrolled(enrolled: chat.dilla.engine.Enrolled): Enrolled = when (enrolled) {
        chat.dilla.engine.Enrolled.Ready -> Enrolled.Ready
        is chat.dilla.engine.Enrolled.FinishAtStart -> Enrolled.FinishAtStart(enrolled.code)
    }
}

private class ClientOf(private val client: GeneratedClient) : PhoneClient, VoiceCalls {
    override fun nextChange(waitMs: Long) = refusing { client.nextChange(waitMs.toULong()) }?.toLong()
    override fun status() = refusing { client.status() }.mine()
    override fun home() = refusing { client.home() }.mine()
    override fun dms(utcOffsetMinutes: Int) = refusing { client.dms(utcOffsetMinutes) }.mine()
    override fun open(conversationId: String) = refusing { client.open(conversationId) }
    override fun close(conversationId: String) = refusing { client.close(conversationId) }
    override fun conversation(conversationId: String, utcOffsetMinutes: Int) = refusing { client.conversation(conversationId, utcOffsetMinutes) }?.mine()
    override fun loadEarlier(conversationId: String) = refusing { client.loadEarlier(conversationId) }
    override fun markRead(conversationId: String) = refusing { client.markRead(conversationId) }
    override fun copyText(conversationId: String, key: String, revealedSpoilers: List<Int>) = refusing { client.copyText(conversationId, key, revealedSpoilers.map { it.toUInt() }) }
    override fun send(conversationId: String, text: String, replyTo: String?) = refusing { client.send(conversationId, text, replyTo) }
    override fun takeBack(conversationId: String) = refusing { client.takeBack(conversationId) }
    override fun react(conversationId: String, messageId: String, emoji: String, on: Boolean) = refusing { client.react(conversationId, messageId, emoji, on) }
    override fun reconnect() = refusing { client.reconnect() }
    override fun stop() = refusing { client.stop() }
    override fun voiceJoin(channelId: String, micAllowed: Boolean) = refusing { client.voiceJoin(channelId, micAllowed) }
    override fun voiceLeave() = refusing { client.voiceLeave() }
    override fun voiceMute(on: Boolean) = refusing { client.voiceMute(on) }
    override fun voiceDeafen(on: Boolean) = refusing { client.voiceDeafen(on) }
    override fun voiceInterrupted(on: Boolean) = refusing { client.voiceInterrupted(on) }
    override fun voiceRouteChanged() = refusing { client.voiceRouteChanged() }
    override fun callView() = refusing { client.voiceRoom() }?.let { room ->
        val mic = systemMic(DockView(room.dock.mic.mine(), room.dock.deafened, room.dock.deafenedByModerator))
        CallView(room.phase.mine(), room.connected, mic, ended = room.end != null, paused = room.paused)
    }
    override fun voicePreview(channelId: String) = refusing { client.voicePreview(channelId) }.mine()
    override fun voiceRoom() = refusing { client.voiceRoom() }?.mine()
    override fun voicePersonVolume(personId: String, percent: Int) = refusing { client.voicePersonVolume(personId, percent.toUInt()) }
    override fun voiceMuteForMe(personId: String, on: Boolean) = refusing { client.voiceMuteForMe(personId, on) }
}

private fun chat.dilla.engine.VoicePersonView.mine() = VoicePersonView(person.mine(), isYou, speaking, muted, deafened, mutedByModerator, idle)

private fun chat.dilla.engine.VoiceRowView.mine() = VoiceRowView(channelId, serverId, name, people.map { it.mine() }, count.toInt(), isAfk)

private fun chat.dilla.engine.TrustStop.mine(): VoiceStop = when (this) {
    is chat.dilla.engine.TrustStop.PersonChanged -> VoiceStop.PersonChanged(name)
    chat.dilla.engine.TrustStop.UnknownDevice -> VoiceStop.UnknownDevice
    chat.dilla.engine.TrustStop.OtherIdentity -> VoiceStop.OtherIdentity
    chat.dilla.engine.TrustStop.NothingToCompare -> VoiceStop.NothingToCompare
    chat.dilla.engine.TrustStop.LeafFailed -> VoiceStop.LeafFailed
}

internal fun chat.dilla.engine.VoicePreviewView.mine() = VoicePreviewView(
    channelId, room, server, people?.map { it.mine() },
    when (val now = door) {
        is chat.dilla.engine.Door.Open -> VoiceDoor.Open(now.leaves, now.failed)
        chat.dilla.engine.Door.Joining -> VoiceDoor.Joining
        is chat.dilla.engine.Door.Full -> VoiceDoor.Full(now.here.toInt(), now.max.toInt())
        is chat.dilla.engine.Door.HeldBack -> VoiceDoor.HeldBack(now.stop.mine())
        is chat.dilla.engine.Door.NetworkBlocks -> VoiceDoor.NetworkBlocks(now.instance)
        chat.dilla.engine.Door.Gone -> VoiceDoor.Gone
    },
)

internal fun chat.dilla.engine.RoomView.mine() = RoomView(
    channelId, room, server, phase.mine(), connected, people.map { it.mine() }, ping?.toInt(), DockView(dock.mic.mine(), dock.deafened, dock.deafenedByModerator),
    when (val now = banner) {
        null -> null
        is chat.dilla.engine.RoomBanner.Weak -> VoiceBanner.Weak(now.ping.toInt())
        chat.dilla.engine.RoomBanner.Rejoining -> VoiceBanner.Rejoining
        is chat.dilla.engine.RoomBanner.Moved -> VoiceBanner.Moved(now.back)
        chat.dilla.engine.RoomBanner.MutedByModerator -> VoiceBanner.MutedByModerator
        chat.dilla.engine.RoomBanner.NoMicrophone -> VoiceBanner.NoMicrophone
        chat.dilla.engine.RoomBanner.MicrophoneBlocked -> VoiceBanner.MicrophoneBlocked
        is chat.dilla.engine.RoomBanner.PausedSafetyNumber -> VoiceBanner.PausedSafetyNumber(now.name)
        chat.dilla.engine.RoomBanner.PausedUncheckedDevice -> VoiceBanner.PausedUncheckedDevice
        chat.dilla.engine.RoomBanner.OnHoldForPhoneCall -> VoiceBanner.OnHoldForPhoneCall
    },
    when (val now = end) {
        null -> null
        chat.dilla.engine.RoomEnd.Lost -> VoiceEnd.Lost
        chat.dilla.engine.RoomEnd.Over -> VoiceEnd.Over
        chat.dilla.engine.RoomEnd.Closed -> VoiceEnd.Closed
        is chat.dilla.engine.RoomEnd.TakenOver -> VoiceEnd.TakenOver(now.device)
        chat.dilla.engine.RoomEnd.Disconnected -> VoiceEnd.Disconnected
        chat.dilla.engine.RoomEnd.Removed -> VoiceEnd.Removed
    },
    paused,
)

internal fun chat.dilla.engine.StatusView.mine() = StatusView(
    when (phase) {
        chat.dilla.engine.Phase.LOADING -> Phase.Loading
        chat.dilla.engine.Phase.READY -> Phase.Ready
        chat.dilla.engine.Phase.NO_ACCOUNT -> Phase.NoAccount
        chat.dilla.engine.Phase.REVOKED -> Phase.Revoked
        chat.dilla.engine.Phase.FAILED -> Phase.Failed
        chat.dilla.engine.Phase.TOO_OLD -> Phase.TooOld
        chat.dilla.engine.Phase.INSTANCE_TOO_OLD -> Phase.InstanceTooOld
        chat.dilla.engine.Phase.FACTOR_SETUP -> Phase.FactorSetup
    },
    failure,
    when (connection) {
        chat.dilla.engine.Connection.OFFLINE -> Connection.Offline
        chat.dilla.engine.Connection.CONNECTING -> Connection.Connecting
        chat.dilla.engine.Connection.ONLINE -> Connection.Online
    },
    userId, username,
    RestoreView(
        when (restore.phase) {
            chat.dilla.engine.RestorePhase.NONE -> RestorePhase.None
            chat.dilla.engine.RestorePhase.RESTORING -> RestorePhase.Restoring
            chat.dilla.engine.RestorePhase.JOINING -> RestorePhase.Joining
            chat.dilla.engine.RestorePhase.DONE -> RestorePhase.Done
            chat.dilla.engine.RestorePhase.NO_ARCHIVE -> RestorePhase.NoArchive
        },
        restore.done.toInt(), restore.total.toInt(), restore.gaps.toInt(), restore.joining.toInt(),
    ),
)

private fun chat.dilla.engine.Badge.mine() = Badge(unread.toInt(), mentions.toInt())
private fun chat.dilla.engine.PersonView.mine() = PersonView(id, name, handle, isBot)

internal fun chat.dilla.engine.HomeView.mine() = HomeView(loaded, servers.map { server ->
    ServerView(server.id, server.name, server.badge.mine(), server.channels.map { channel ->
        val kind = when (channel.kind) {
            chat.dilla.engine.ChannelKind.TEXT -> ChannelKind.Text
            chat.dilla.engine.ChannelKind.VOICE -> ChannelKind.Voice
            chat.dilla.engine.ChannelKind.CATEGORY -> ChannelKind.Category
            chat.dilla.engine.ChannelKind.OTHER -> ChannelKind.Other
        }
        ChannelView(channel.id, channel.name, kind, channel.parentId, channel.position.toInt(), channel.isPrivate, channel.badge.mine())
    })
}, dmBadge.mine(), voiceRows.map { it.mine() })

internal fun chat.dilla.engine.DmsView.mine() = DmsView(loaded, rows.map { row ->
    val last = row.last?.let { line ->
        val kind = when (line.kind) {
            chat.dilla.engine.LineKind.TEXT -> LineKind.Text
            chat.dilla.engine.LineKind.PICTURE -> LineKind.Picture
            chat.dilla.engine.LineKind.FILE -> LineKind.File
            chat.dilla.engine.LineKind.OTHER -> LineKind.Other
            chat.dilla.engine.LineKind.DELETED -> LineKind.Deleted
            chat.dilla.engine.LineKind.CANNOT_READ -> LineKind.CannotRead
            chat.dilla.engine.LineKind.BLOCKED -> LineKind.Blocked
        }
        val day = when (line.day) {
            chat.dilla.engine.DayHint.TODAY -> DayHint.Today
            chat.dilla.engine.DayHint.YESTERDAY -> DayHint.Yesterday
            chat.dilla.engine.DayHint.THIS_WEEK -> DayHint.ThisWeek
            chat.dilla.engine.DayHint.OLDER -> DayHint.Older
        }
        LastLine(line.authorIsMe, line.author, line.text, line.atMs, kind, day)
    }
    DmRowView(row.id, row.isGroup, row.title, row.people.map { it.mine() }, last, row.badge.mine())
})

internal fun chat.dilla.engine.ConversationView.mine() = ConversationView(
    id, isDm, title, serverId, serverName, people.map { it.mine() },
    when (val now = state) {
        chat.dilla.engine.ConversationState.Ready -> PageState.Ready
        chat.dilla.engine.ConversationState.Joining -> PageState.Joining
        is chat.dilla.engine.ConversationState.NotAMember -> PageState.NotAMember(now.rejoin)
        chat.dilla.engine.ConversationState.Unsupported -> PageState.Unsupported
        is chat.dilla.engine.ConversationState.Failed -> PageState.Failed(
            when (now.reason) {
                chat.dilla.engine.FailReason.FEED_REFUSED -> FailReason.FeedRefused
                chat.dilla.engine.FailReason.FEED_INVALID -> FailReason.FeedInvalid
                chat.dilla.engine.FailReason.OPEN -> FailReason.Open
            },
            now.code.substringBefore('('), now.canRetry,
        )
    },
    when (earlier) {
        chat.dilla.engine.Earlier.IDLE -> Earlier.Idle
        chat.dilla.engine.Earlier.LOADING -> Earlier.Loading
        chat.dilla.engine.Earlier.FAILED -> Earlier.Failed
        chat.dilla.engine.Earlier.NO_MORE -> Earlier.NoMore
    },
    joinedLater,
    rows.map { row ->
        when (row) {
            is chat.dilla.engine.RowView.Day -> RowView.Day(row.key, row.dayStartMs)
            is chat.dilla.engine.RowView.Message -> RowView.Message(row.message.mine())
            is chat.dilla.engine.RowView.HistoryGap -> RowView.HistoryGap(row.key, row.unchecked)
        }
    },
    newFromKey,
)

private fun chat.dilla.engine.BlockView.mine(): BlockView = when (this) {
    is chat.dilla.engine.BlockView.Text -> BlockView.Text(spans.mine())
    is chat.dilla.engine.BlockView.Code -> BlockView.Code(text, lang)
    is chat.dilla.engine.BlockView.Quote -> BlockView.Quote(spans.mine())
    is chat.dilla.engine.BlockView.Heading -> BlockView.Heading(level.toInt(), spans.mine())
    is chat.dilla.engine.BlockView.ListBlock -> BlockView.ListBlock(ordered, start.toInt(), items.map { item ->
        ListItemView(item.spans.mine(), item.nested?.let { nested -> NestedListView(nested.ordered, nested.start.toInt(), nested.items.map { it.spans.mine() }) })
    })
    is chat.dilla.engine.BlockView.Table -> BlockView.Table(head.map { it.spans.mine() }, rows.map { row -> row.cells.map { it.spans.mine() } })
}
private fun List<chat.dilla.engine.SpanView>.mine() = map { run ->
    val mention = when (val to = run.mention) {
        null -> null
        is chat.dilla.engine.MentionView.Person -> MentionView.Person(to.id, to.me)
        is chat.dilla.engine.MentionView.Everyone -> MentionView.Everyone(to.me)
        is chat.dilla.engine.MentionView.Here -> MentionView.Here(to.me)
        chat.dilla.engine.MentionView.Unknown -> MentionView.Unknown
        is chat.dilla.engine.MentionView.Channel -> MentionView.Channel(to.id)
    }
    SpanView(run.text, run.strong, run.em, run.strike, run.code, run.muted, run.spoiler?.toInt(), run.link, run.shown, mention, run.emoji?.let { EmojiView(it.name, it.id) })
}

private fun chat.dilla.engine.MessageView.mine() = MessageView(
    key, id, seq?.toLong(), author?.mine(), own, fromThisPhone, atMs, text,
    body.map { it.mine() },
    when (state) {
        chat.dilla.engine.MessageState.SENT -> MessageState.Sent
        chat.dilla.engine.MessageState.SENDING -> MessageState.Sending
        chat.dilla.engine.MessageState.FAILED -> MessageState.Failed
        chat.dilla.engine.MessageState.CANNOT_READ -> MessageState.CannotRead
        chat.dilla.engine.MessageState.DELETED -> MessageState.Deleted
    },
    failure, edited, startsGroup,
    reply?.let { reply ->
        val state = when (reply.state) {
            chat.dilla.engine.ReplyState.THERE -> ReplyState.There
            chat.dilla.engine.ReplyState.DELETED -> ReplyState.Deleted
            chat.dilla.engine.ReplyState.MISSING -> ReplyState.Missing
        }
        ReplyView(reply.id, state, reply.author?.mine(), reply.excerpt, reply.blocked, reply.mine)
    },
    reactions.map { ReactionView(it.emoji, it.count.toInt(), it.mine) },
    mentionsMe, hasFiles,
    when (val from = origin) {
        chat.dilla.engine.Origin.Live -> Origin.Live
        chat.dilla.engine.Origin.Archive -> Origin.Archive
        is chat.dilla.engine.Origin.Shared -> Origin.Shared(from.by?.mine())
    },
    removalUnchecked, blocked, sharedBelow?.mine(),
)

private fun chat.dilla.engine.CallPhaseView.mine() = when (this) {
    chat.dilla.engine.CallPhaseView.JOINING -> CallPhase.Joining
    chat.dilla.engine.CallPhaseView.LIVE -> CallPhase.Live
    chat.dilla.engine.CallPhaseView.REJOINING -> CallPhase.Rejoining
    chat.dilla.engine.CallPhaseView.ENDED -> CallPhase.Ended
}

private fun chat.dilla.engine.MicView.mine() = when (this) {
    chat.dilla.engine.MicView.ON -> MicView.On
    chat.dilla.engine.MicView.MUTED -> MicView.Muted
    chat.dilla.engine.MicView.OFF -> MicView.Off
    chat.dilla.engine.MicView.MUTED_BY_MODERATOR -> MicView.MutedByModerator
}
