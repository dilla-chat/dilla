import Foundation
import PhoneEngine

// The engine of clients/phone-engine behind the surface the session is written against: a call each, and the records copied field by
// field. This file imports the generated module alone, so its bare names are the engine's; the session's are the Surface ones.

/// The engine's refusals as the session reads them. Any other error (the generated code's own) stands as it is.
private func call<Value>(_ body: () throws -> Value) throws -> Value {
  do { return try body() } catch let EngineError.Refused(code, seconds) { throw SurfaceError(code, seconds: seconds) }
}

final class RealEngine: Surface, @unchecked Sendable {
  private let engine: Engine
  private let allowLoopback: Bool

  /// `allowLoopback`: plain http to this computer, for test builds only.
  init(root: URL, keys: any SurfaceKeys, allowLoopback: Bool) throws {
    self.allowLoopback = allowLoopback
    engine = try call { try Engine.open(root: root.path, keys: Keys(keys), allowLoopback: allowLoopback) }
  }

  func canonicalAddress(text: String, allowLoopback: Bool) throws -> String {
    try call { try PhoneEngine.canonicalAddress(text: text, allowLoopback: allowLoopback && self.allowLoopback) }
  }

  func instances() throws -> [SurfaceInstance] {
    try call { try engine.instances() }.map { SurfaceInstance(id: $0.id, address: $0.address, host: $0.host) }
  }

  func signIn(address: String) throws -> any SurfaceFlow { Flow(try call { try engine.signIn(address: address) }) }

  func start(instanceId: String) throws -> any SurfaceClient { Client(try call { try engine.start(instanceId: instanceId) }) }
}

/// The Keychain, as the engine calls it. Its failures are the engine's one keystore error.
private final class Keys: KeyStore, @unchecked Sendable {
  private let keys: any SurfaceKeys
  init(_ keys: any SurfaceKeys) { self.keys = keys }
  func get(account: String) throws -> Data? {
    do { return try keys.get(account: account) } catch { throw KeyStoreError.Unavailable }
  }
  func set(account: String, secret: Data) throws {
    do { try keys.set(account: account, secret: secret) } catch { throw KeyStoreError.Unavailable }
  }
  func delete(account: String) throws {
    do { try keys.delete(account: account) } catch { throw KeyStoreError.Unavailable }
  }
}

private final class Flow: SurfaceFlow, @unchecked Sendable {
  private let flow: SignInFlow
  init(_ flow: SignInFlow) { self.flow = flow }
  func instanceId() -> String { flow.instanceId() }
  func address() -> String { flow.address() }
  func login(username: String, password: String) throws -> SurfaceOwed {
    switch try call({ try flow.login(username: username, password: password) }) {
    case .nothing: .nothing
    case .code: .code
    case .passkey: .passkey
    }
  }
  func code(code: String) throws { try call { try flow.code(code: code) } }
  func passkeyPage() throws -> String { try call { try flow.passkeyPage() } }
  func passkeyResult() throws -> SurfaceOwed {
    switch try call({ try flow.passkeyResult() }) {
    case .nothing: .nothing
    case .code: .code
    case .passkey: .passkey
    }
  }
  func cancelPasskey() { flow.cancelPasskey() }
  func addDevice(recoveryKey: String) throws -> SurfaceEnrolled { enrolled(try call { try flow.addDevice(recoveryKey: recoveryKey) }) }
  func addDeviceWithBackupCode(backupCode: String, recoveryKey: String) throws -> SurfaceEnrolled {
    enrolled(try call { try flow.addDeviceWithBackupCode(backupCode: backupCode, recoveryKey: recoveryKey) })
  }
  func end() { flow.end() }
  private func enrolled(_ enrolled: Enrolled) -> SurfaceEnrolled {
    switch enrolled {
    case .ready: .ready
    case .finishAtStart(let code): .finishAtStart(code: code)
    }
  }
}

private final class Client: SurfaceClient, SurfaceVoice, @unchecked Sendable {
  private let client: PhoneClient
  init(_ client: PhoneClient) { self.client = client }

  func nextChange(waitMs: UInt64) throws -> UInt64? { try call { try client.nextChange(waitMs: waitMs) } }
  func status() throws -> SurfaceStatus { Self.status(client.status()) }
  func home() throws -> SurfaceHome { Self.home(client.home()) }
  func dms(utcOffsetMinutes: Int32) throws -> SurfaceDms { Self.dms(client.dms(utcOffsetMinutes: utcOffsetMinutes)) }
  func open(conversationId: String) throws { try call { try client.open(conversationId: conversationId) } }
  func close(conversationId: String) throws { try call { try client.close(conversationId: conversationId) } }
  func conversation(conversationId: String, utcOffsetMinutes: Int32) throws -> SurfaceConversation? {
    try call { try client.conversation(conversationId: conversationId, utcOffsetMinutes: utcOffsetMinutes) }.map(Self.conversation)
  }
  func copyText(conversationId: String, key: String, revealedSpoilers: [UInt32]) throws -> String? {
    try call { try client.copyText(conversationId: conversationId, key: key, revealedSpoilers: revealedSpoilers) }
  }
  func loadEarlier(conversationId: String) throws { try call { try client.loadEarlier(conversationId: conversationId) } }
  func markRead(conversationId: String) throws { try call { try client.markRead(conversationId: conversationId) } }
  func send(conversationId: String, text: String, replyTo: String?) throws -> String {
    try call { try client.send(conversationId: conversationId, text: text, replyTo: replyTo) }
  }
  func takeBack(conversationId: String) throws -> String? { try call { try client.takeBack(conversationId: conversationId) } }
  func react(conversationId: String, messageId: String, emoji: String, on: Bool) throws {
    try call { try client.react(conversationId: conversationId, messageId: messageId, emoji: emoji, on: on) }
  }
  func reconnect() throws { try call { try client.reconnect() } }
  func stop() throws { try call { try client.stop() } }

  // MARK: Voice (the platform's side: App/Dilla/Voice)

  func voiceJoin(channelId: String, micAllowed: Bool) throws {
    try call { try client.voiceJoin(channelId: channelId, micAllowed: micAllowed) }
  }
  func voiceLeave() throws { try call { try client.voiceLeave() } }
  func voiceMute(on: Bool) throws { try call { try client.voiceMute(on: on) } }
  func voiceInterrupted(on: Bool) throws { try call { try client.voiceInterrupted(on: on) } }
  func voiceRouteChanged() throws { try call { try client.voiceRouteChanged() } }
  func voiceDeafen(on: Bool) throws { try call { try client.voiceDeafen(on: on) } }
  func voicePreview(channelId: String) throws -> SurfaceVoicePreview { Self.preview(try call { try client.voicePreview(channelId: channelId) }) }
  func voiceRoom() -> SurfaceRoom? { client.voiceRoom().map(Self.room) }
  func voicePersonVolume(personId: String, percent: UInt32) throws { try call { try client.voicePersonVolume(personId: personId, percent: percent) } }
  func voiceMuteForMe(personId: String, on: Bool) throws { try call { try client.voiceMuteForMe(personId: personId, on: on) } }

  // MARK: The records

  static func status(_ v: StatusView) -> SurfaceStatus {
    let phase: SurfacePhase = switch v.phase {
    case .loading: .loading
    case .ready: .ready
    case .noAccount: .noAccount
    case .revoked: .revoked
    case .failed: .failed
    case .tooOld: .tooOld
    case .instanceTooOld: .instanceTooOld
    case .factorSetup: .factorSetup
    }
    let connection: SurfaceConnection = switch v.connection {
    case .offline: .offline
    case .connecting: .connecting
    case .online: .online
    }
    let restore: SurfaceRestorePhase = switch v.restore.phase {
    case .none: .none
    case .restoring: .restoring
    case .joining: .joining
    case .done: .done
    case .noArchive: .noArchive
    }
    return SurfaceStatus(
      phase: phase, failure: v.failure, connection: connection, userId: v.userId, username: v.username,
      restore: SurfaceRestore(phase: restore, done: v.restore.done, total: v.restore.total, joining: v.restore.joining, gaps: v.restore.gaps))
  }

  static func badge(_ v: Badge) -> SurfaceBadge { SurfaceBadge(unread: v.unread, mentions: v.mentions) }

  static func person(_ v: PersonView) -> SurfacePerson { SurfacePerson(id: v.id, name: v.name, handle: v.handle, isBot: v.isBot) }

  static func home(_ v: HomeView) -> SurfaceHome {
    SurfaceHome(loaded: v.loaded, servers: v.servers.map(server), dmBadge: badge(v.dmBadge), voiceRows: v.voiceRows.map(voiceRow))
  }

  static func voicePerson(_ v: VoicePersonView) -> SurfaceVoicePerson {
    SurfaceVoicePerson(person: person(v.person), isYou: v.isYou, speaking: v.speaking, muted: v.muted, deafened: v.deafened, mutedByModerator: v.mutedByModerator, idle: v.idle)
  }

  static func voiceRow(_ v: VoiceRowView) -> SurfaceVoiceRow {
    SurfaceVoiceRow(channelId: v.channelId, serverId: v.serverId, name: v.name, people: v.people.map(voicePerson), count: v.count, isAfk: v.isAfk)
  }

  static func preview(_ v: VoicePreviewView) -> SurfaceVoicePreview {
    let door: SurfaceDoor = switch v.door {
    case .open(let leaves, let failed): .open(leaves: leaves, failed: failed)
    case .joining: .joining
    case .full(let here, let max): .full(here: here, max: max)
    case .heldBack(let stop): .heldBack(stop: trustStop(stop))
    case .networkBlocks(let instance): .networkBlocks(instance: instance)
    case .gone: .gone
    }
    return SurfaceVoicePreview(channelId: v.channelId, room: v.room, server: v.server, people: v.people?.map(voicePerson), door: door)
  }

  static func trustStop(_ v: TrustStop) -> SurfaceTrustStop {
    switch v {
    case .personChanged(let name): .personChanged(name: name)
    case .unknownDevice: .unknownDevice
    case .otherIdentity: .otherIdentity
    case .nothingToCompare: .nothingToCompare
    case .leafFailed: .leafFailed
    }
  }

  static func room(_ v: RoomView) -> SurfaceRoom {
    let phase: SurfaceCallPhase = switch v.phase {
    case .joining: .joining
    case .live: .live
    case .rejoining: .rejoining
    case .ended: .ended
    }
    let mic: SurfaceMic = switch v.dock.mic {
    case .on: .on
    case .muted: .muted
    case .off: .off
    case .mutedByModerator: .mutedByModerator
    }
    let banner: SurfaceBanner? = v.banner.map {
      switch $0 {
      case .weak(let ping): .weak(ping: ping)
      case .rejoining: .rejoining
      case .moved(let back): .moved(back: back)
      case .mutedByModerator: .mutedByModerator
      case .noMicrophone: .noMicrophone
      case .microphoneBlocked: .microphoneBlocked
      case .pausedSafetyNumber(let name): .pausedSafetyNumber(name: name)
      case .pausedUncheckedDevice: .pausedUncheckedDevice
      case .onHoldForPhoneCall: .onHoldForPhoneCall
      }
    }
    let end: SurfaceEnd? = v.end.map {
      switch $0 {
      case .lost: .lost
      case .over: .over
      case .closed: .closed
      case .takenOver(let device): .takenOver(device: device)
      case .disconnected: .disconnected
      case .removed: .removed
      }
    }
    return SurfaceRoom(
      channelId: v.channelId, room: v.room, server: v.server, phase: phase, connected: v.connected, people: v.people.map(voicePerson), ping: v.ping,
      dock: SurfaceDock(mic: mic, deafened: v.dock.deafened, deafenedByModerator: v.dock.deafenedByModerator), banner: banner, end: end, paused: v.paused)
  }

  static func server(_ v: ServerView) -> SurfaceServer {
    SurfaceServer(id: v.id, name: v.name, badge: badge(v.badge), channels: v.channels.map(channel))
  }

  static func channel(_ v: ChannelView) -> SurfaceChannel {
    let kind: SurfaceChannelKind = switch v.kind {
    case .text: .text
    case .voice: .voice
    case .category: .category
    case .other: .other
    }
    return SurfaceChannel(id: v.id, name: v.name, kind: kind, parentId: v.parentId, position: v.position, isPrivate: v.isPrivate, badge: badge(v.badge))
  }

  static func dms(_ v: DmsView) -> SurfaceDms { SurfaceDms(loaded: v.loaded, rows: v.rows.map(dm)) }

  static func dm(_ v: DmRowView) -> SurfaceDmRow {
    SurfaceDmRow(id: v.id, isGroup: v.isGroup, title: v.title, people: v.people.map(person), last: v.last.map(line), badge: badge(v.badge))
  }

  static func line(_ v: LastLine) -> SurfaceLine {
    let kind: SurfaceLineKind = switch v.kind {
    case .text: .text
    case .picture: .picture
    case .file: .file
    case .other: .other
    case .deleted: .deleted
    case .cannotRead: .cannotRead
    case .blocked: .blocked
    }
    let day: SurfaceDay = switch v.day {
    case .today: .today
    case .yesterday: .yesterday
    case .thisWeek: .thisWeek
    case .older: .older
    }
    return SurfaceLine(authorIsMe: v.authorIsMe, author: v.author, text: v.text, atMs: v.atMs, kind: kind, day: day)
  }

  static func conversation(_ v: ConversationView) -> SurfaceConversation {
    let state: SurfacePageState = switch v.state {
    case .ready: .ready
    case .joining: .joining
    case .notAMember(let rejoin): .notAMember(rejoin: rejoin)
    case .unsupported: .unsupported
    case .failed(let reason, let code, let canRetry): .failed(reason: Self.reason(reason), code: code, canRetry: canRetry)
    }
    let earlier: SurfaceEarlier = switch v.earlier {
    case .idle: .idle
    case .loading: .loading
    case .failed: .failed
    case .noMore: .noMore
    }
    return SurfaceConversation(
      id: v.id, isDm: v.isDm, title: v.title, serverId: v.serverId, serverName: v.serverName, people: v.people.map(person), state: state, earlier: earlier,
      joinedLater: v.joinedLater, rows: v.rows.map(row), newFromKey: v.newFromKey)
  }

  static func reason(_ v: FailReason) -> SurfaceFailReason {
    switch v {
    case .feedRefused: .feedRefused
    case .feedInvalid: .feedInvalid
    case .open: .open
    }
  }

  static func row(_ v: RowView) -> SurfaceRow {
    switch v {
    case .day(let key, let start): .day(key: key, dayStartMs: start)
    case .message(let message): .message(Self.message(message))
    case .historyGap(let key, let unchecked): .historyGap(key: key, unchecked: unchecked)
    }
  }

  static func message(_ v: MessageView) -> SurfaceMessage {
    let state: SurfaceMessageState = switch v.state {
    case .sent: .sent
    case .sending: .sending
    case .failed: .failed
    case .cannotRead: .cannotRead
    case .deleted: .deleted
    }
    let origin: SurfaceOrigin = switch v.origin {
    case .live: .live
    case .archive: .archive
    case .shared(let by): .shared(by: by.map(person))
    }
    return SurfaceMessage(
      key: v.key, id: v.id, seq: v.seq, author: v.author.map(person), own: v.own, fromThisPhone: v.fromThisPhone, atMs: v.atMs, text: v.text,
      body: v.body.map(block), state: state, failure: v.failure, edited: v.edited, startsGroup: v.startsGroup, reply: v.reply.map(reply),
      reactions: v.reactions.map { SurfaceReaction(emoji: $0.emoji, count: $0.count, mine: $0.mine) }, mentionsMe: v.mentionsMe, hasFiles: v.hasFiles,
      origin: origin, removalUnchecked: v.removalUnchecked, blocked: v.blocked, sharedBelow: v.sharedBelow.map(person))
  }

  static func block(_ v: BlockView) -> SurfaceBlock {
    switch v {
    case .text(let spans): .text(spans.map(run))
    case .code(let text, let lang): .code(text: text, lang: lang)
    case .quote(let spans): .quote(spans.map(run))
    case .heading(let level, let spans): .heading(level: Int(level), spans.map(run))
    case .listBlock(let ordered, let start, let items):
      .list(ordered: ordered, start: Int(start), items: items.map { item in
        SurfaceBlock.ListItem(item.spans.map(run), nested: item.nested.map { SurfaceBlock.NestedList(ordered: $0.ordered, start: Int($0.start), items: $0.items.map { $0.spans.map(run) }) })
      })
    case .table(let head, let rows): .table(head: head.map { $0.spans.map(run) }, rows: rows.map { $0.cells.map { $0.spans.map(run) } })
    }
  }

  static func run(_ v: SpanView) -> SurfaceRun {
    let mention: SurfaceRun.Mention? = switch v.mention {
    case nil: nil
    case .person(let id, let me): .person(id: id, me: me)
    case .everyone(let me): .everyone(me: me)
    case .here(let me): .here(me: me)
    case .unknown: .unknown
    case .channel(let id): .channel(id: id)
    }
    return SurfaceRun(
      v.text, strong: v.strong, em: v.em, strike: v.strike, code: v.code, muted: v.muted, spoiler: v.spoiler.map(Int.init), link: v.link, shown: v.shown, mention: mention,
      emoji: v.emoji?.name)
  }


  static func reply(_ v: ReplyView) -> SurfaceReply {
    let state: SurfaceReplyState = switch v.state {
    case .there: .there
    case .deleted: .deleted
    case .missing: .missing
    }
    return SurfaceReply(id: v.id, state: state, author: v.author.map(person), excerpt: v.excerpt, blocked: v.blocked, mine: v.mine)
  }
}
