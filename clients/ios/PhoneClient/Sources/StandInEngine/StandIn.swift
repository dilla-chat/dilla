import Foundation
import PhoneClient
import ScreenFixtures

/// An engine of the real one's shape (SURFACE.md), in memory, with the cast as its world: Midgard Crew with #general and #loot, and a
/// conversation with Mira, at the cast's instance. It signs in with the cast's password, code and recovery key, and keeps that this phone
/// was added in the key store it is given, as the real one keeps its keys there, so a new start finds the account. Mira answers what is
/// sent to her. For tests, and for the app in the simulator until the real engine is built in.
public final class StandIn: Engine, @unchecked Sendable {
  /// What a person types.
  public static let address = Cast.midgard.host
  /// What the engine keeps.
  public static let whole = "https://" + address
  /// Ids are 32 hex digits, as the engine's.
  static func id(_ n: Int) -> String { String(format: "%032x", n) }
  /// The one instance's id, for tests.
  public static let instanceId = id(1)
  static let serverId = id(2), general = id(3), loot = id(4), dm = id(5)
  /// The voice channel, there once a test asks for it (`hasVoice`).
  public static let lounge = id(6)
  static let me = PersonView(id: id(10), name: Cast.ada.name, handle: Cast.ada.handle)
  static let mira = PersonView(id: id(11), name: Cast.mira.name, handle: Cast.mira.handle)
  /// The key store's entry that says this phone is a device of the account.
  static let device = "device"

  let keys: any KeyStore
  let world: World
  fileprivate let lock = NSLock()
  private var added = false
  fileprivate var signingIn = false
  private var running: Client?

  /// `answerAfter`: how long Mira takes to answer; nil, she does not.
  public init(keys: any KeyStore, answerAfter: Duration? = .milliseconds(900), now: @escaping @Sendable () -> Date = { Date() }) {
    (self.keys, world) = (keys, World(answerAfter: answerAfter, now: now))
  }

  public func canonicalAddress(text: String, allowLoopback: Bool) throws -> String {
    // The engine's rule: a whole https:// address; plain http only to this computer, and only where that is allowed.
    let address = text.trimmingCharacters(in: .whitespaces).lowercased()
    guard let url = URL(string: address), let host = url.host(), !host.isEmpty, url.query == nil, url.fragment == nil, url.user == nil,
      url.scheme == "https" || (allowLoopback && url.scheme == "http" && (host == "127.0.0.1" || host == "localhost"))
    else { throw EngineError(EngineError.address) }
    return "\(url.scheme!)://" + (url.port.map { "\(host):\($0)" } ?? host)
  }

  public func instances() throws -> [InstanceRow] {
    let known = try keys.get(account: Self.device) != nil || lock.withLock { added }
    return known ? [InstanceRow(id: Self.instanceId, address: Self.whole, host: Self.address)] : []
  }

  public func signIn(address: String) throws -> any SignInFlow {
    guard try canonicalAddress(text: address, allowLoopback: false) == Self.whole else { throw EngineError(EngineError.network) }
    lock.withLock { (added, signingIn) = (true, true) }
    return Flow(self)
  }

  public func start(instanceId: String) throws -> any PhoneClient {
    guard instanceId == Self.instanceId else { throw EngineError("E_NO_INSTANCE") }
    return try lock.withLock {
      // As the engine: a sign-in holds its instance until its flow ends.
      if signingIn { throw EngineError(EngineError.running) }
      if let running, !running.isStopped { throw EngineError(EngineError.running) }
      let client = Client(self, hasAccount: try keys.get(account: Self.device) != nil)
      running = client
      return client
    }
  }

  /// Forgets that this phone was added: the next start is the first. For the walk's tests.
  public static func forget(in keys: any KeyStore) throws { try keys.delete(account: device) }

  /// The login of ada owes a passkey, not a code. For tests.
  public var owesPasskey: Bool {
    get { world.lock.withLock { world.owesPasskey } }
    set { world.lock.withLock { world.owesPasskey = newValue } }
  }

  /// The page's address the flow answers, in place of the instance's own. For tests.
  public var passkeyPageAddress: String? {
    get { world.lock.withLock { world.passkeyPageAddress } }
    set { world.lock.withLock { world.passkeyPageAddress = newValue } }
  }

  /// The ceremony was cancelled. For tests.
  public var passkeyCancelled: Bool { world.lock.withLock { world.passkeyCancelled } }

  /// What the instance's passkey page answers: what is still owed, or a refusal. For tests; until then the wait goes on.
  public func answerPasskey(_ owed: Owed?, refused: EngineError? = nil) {
    world.lock.withLock {
      world.passkey = refused.map { .failure($0) } ?? owed.map { .success($0) }
      world.lock.broadcast()
    }
  }

  /// The history restore the status says. For tests.
  public var restore: RestoreView {
    get { world.lock.withLock { world.restore } }
    set { world.lock.withLock { world.restore = newValue } }
  }

  /// The day the DM's last line was written, against today. For tests.
  public var lastDay: DayHint {
    get { world.lock.withLock { world.lastDay } }
    set { world.lock.withLock { world.lastDay = newValue } }
  }

  /// The engine refuses the next mute, as when the connection is gone: the microphone stays as it was. For tests.
  public var refusesMute: Bool {
    get { world.lock.withLock { world.refusesMute } }
    set { world.lock.withLock { world.refusesMute = newValue } }
  }

  /// Every send is refused, as when the connection is gone, and nothing is kept to take back. For tests.
  public var refusesSends: Bool {
    get { world.lock.withLock { world.refusesSends } }
    set { world.lock.withLock { world.refusesSends = newValue } }
  }

  /// The author of the message of this id is blocked by this person, as the engine says. For tests.
  public func block(_ id: String) {
    world.lock.withLock {
      for (conversation, said) in world.said { world.said[conversation] = said.map { var message = $0; if message.id == id { message.blocked = true }; return message } }
      world.changed()
    }
  }

  /// The message of this id says something else now, as after an edit. For tests.
  public func edit(_ id: String, to text: String) {
    world.lock.withLock {
      for (conversation, said) in world.said { world.said[conversation] = said.map { var message = $0; if message.id == id { message.text = text }; return message } }
      world.changed()
    }
  }

  /// A text cut at its spoilers, "||" to "||" on one line, as the engine reads it.
  static func cut(_ text: String) -> [(text: String, spoiler: Bool)] {
    var parts: [(text: String, spoiler: Bool)] = [], rest = Substring(text)
    func plain(_ part: Substring) {
      guard !part.isEmpty else { return }
      if let last = parts.last, !last.spoiler { parts[parts.count - 1].text += part } else { parts.append((String(part), false)) }
    }
    while let open = rest.range(of: "||") {
      let after = rest[open.upperBound...]
      if let close = after.range(of: "||"), close.lowerBound > after.startIndex, !after[..<close.lowerBound].contains("\n") {
        plain(rest[..<open.lowerBound])
        parts.append((String(after[..<close.lowerBound]), true))
        rest = after[close.upperBound...]
      } else {
        plain(rest[..<open.upperBound])
        rest = after
      }
    }
    plain(rest)
    return parts
  }

  /// A text as a body: one block, a run each, the spoilers numbered from 1.
  static func body(_ text: String) -> [Block] {
    guard !text.isEmpty else { return [] }
    var number = 0
    return [.text(cut(text).map { part in
      guard part.spoiler else { return Run(part.text) }
      number += 1
      return Run(part.text, spoiler: number)
    })]
  }

  /// Every conversation is still being joined, with nothing to show yet. For tests.
  public var stillJoining: Bool {
    get { world.lock.withLock { world.stillJoining } }
    set { world.lock.withLock { world.stillJoining = newValue } }
  }

  /// Opening a conversation fails, and its page says it could not be loaded, as the engine's does. For tests.
  public var refusesOpens: Bool {
    get { world.lock.withLock { world.refusesOpens } }
    set { world.lock.withLock { world.refusesOpens = newValue } }
  }

  /// The client that runs now, for tests.
  public var client: Client? { lock.withLock { running.flatMap { $0.isStopped ? nil : $0 } } }

  final class Flow: SignInFlow, @unchecked Sendable {
    private let engine: StandIn
    private let lock = NSLock()
    private var step = 0
    init(_ engine: StandIn) { self.engine = engine }

    func instanceId() -> String { StandIn.instanceId }
    func address() -> String { StandIn.whole }

    func login(username: String, password: String) throws -> Owed {
      guard username == Cast.ada.handle, password == Cast.Secrets.password else { throw EngineError(EngineError.unauthenticated) }
      lock.withLock { step = 1 }
      return engine.owesPasskey ? .passkey : .code
    }

    func passkeyPage() throws -> String {
      engine.world.lock.withLock {
        (engine.world.passkey, engine.world.passkeyCancelled) = (nil, false)
        return engine.world.passkeyPageAddress ?? StandIn.whole + "/desktop-auth/" + String(repeating: "A", count: 43)
      }
    }

    func passkeyResult() throws -> Owed {
      let world = engine.world
      world.lock.lock()
      defer { world.lock.unlock() }
      while world.passkey == nil && !world.passkeyCancelled { world.lock.wait() }
      if world.passkeyCancelled { world.passkeyCancelled = false; throw EngineError(EngineError.passkeyCancelled) }
      let answer = world.passkey!
      world.passkey = nil
      let owed = try answer.get()
      lock.withLock { step = owed == .code ? 1 : 2 }
      return owed
    }

    func cancelPasskey() {
      engine.world.lock.withLock {
        engine.world.passkeyCancelled = true
        engine.world.lock.broadcast()
      }
    }

    func code(code: String) throws {
      guard lock.withLock({ step }) >= 1 else { throw EngineError(EngineError.noAssertion) }
      guard code == Cast.Secrets.signInCode else { throw EngineError(EngineError.unauthenticated) }
      lock.withLock { step = 2 }
    }

    func addDevice(recoveryKey: String) throws -> Enrolled {
      guard lock.withLock({ step }) >= 2 else { throw EngineError(EngineError.signInExpired) }
      let key = recoveryKey.uppercased().filter { $0 != " " && $0 != "-" }
      guard key.count == Cast.Secrets.recoveryKey.count else { throw EngineError(EngineError.keyLength) }
      guard key == Cast.Secrets.recoveryKey else { throw EngineError(EngineError.recoveryKey) }
      try engine.keys.set(account: StandIn.device, secret: Data(UUID().uuidString.utf8))
      return .ready
    }

    func addDeviceWithBackupCode(backupCode: String, recoveryKey: String) throws -> Enrolled {
      guard Cast.backupCodes.contains(backupCode) else { throw EngineError(EngineError.unauthenticated) }
      return try addDevice(recoveryKey: recoveryKey)
    }

    func end() { engine.lock.withLock { engine.signingIn = false } }
  }

  /// What is said where, shared by the clients of one engine, as a server would.
  final class World: @unchecked Sendable {
    struct Said { let id: String; let who: PersonView; let atMs: Int64; var text: String; var blocked = false }
    let lock = NSCondition()
    let answerAfter: Duration?
    let now: @Sendable () -> Date
    var version: UInt64 = 1
    var said: [String: [Said]]
    var unread: [String: UInt32]
    var number = 100
    var refusesSends = false
    var refusesMute = false
    var refusesOpens = false
    var stillJoining = false
    var restore = RestoreView()
    var lastDay = DayHint.today
    var owesPasskey = false
    /// The page's answer, until a wait takes it.
    var passkey: Result<Owed, EngineError>?
    var passkeyCancelled = false
    var passkeyPageAddress: String?
    var voice = Voice()

    /// The voice channel and the call in it, as a server and the media would have them.
    struct Voice {
      var isThere = false
      var inCall = false
      var mic = MicView.on, deafened = false, mutedByModerator = false
      var miraSpeaks = false
      var end: VoiceEnd?
      var micAllowed = true
      /// The person's mutes and deafens, in the order the engine took them.
      var sent: [VoiceSent] = []
    }

    init(answerAfter: Duration?, now: @escaping @Sendable () -> Date) {
      (self.answerAfter, self.now) = (answerAfter, now)
      let earlier = Int64(now().timeIntervalSince1970 * 1000) - 3_600_000
      said = [
        StandIn.general: [Said(id: StandIn.id(20), who: StandIn.mira, atMs: earlier, text: Cast.Messages.raidTonight)],
        StandIn.loot: [],
        StandIn.dm: [Said(id: StandIn.id(21), who: StandIn.mira, atMs: earlier + 60_000, text: Cast.Messages.theMap)],
      ]
      unread = [StandIn.general: 1, StandIn.dm: 1]
    }

    var nowMs: Int64 { Int64(now().timeIntervalSince1970 * 1000) }

    func changed() { version += 1; lock.broadcast() }
  }

  public final class Client: PhoneClient, @unchecked Sendable {
    private let engine: StandIn
    private var world: World { engine.world }
    private let hasAccount: Bool
    private var stopped = false
    private var revoked = false
    private var seen: UInt64 = 0
    private var opened: String?
    private var newFrom: [String: String] = [:]
    /// What was asked of it, for tests.
    public private(set) var asked: [String] = []

    init(_ engine: StandIn, hasAccount: Bool) { (self.engine, self.hasAccount) = (engine, hasAccount) }

    var isStopped: Bool { world.lock.withLock { stopped } }

    private func live<Value>(_ call: String, _ body: () throws -> Value) throws -> Value {
      try world.lock.withLock {
        asked.append(call)
        guard !stopped else { throw EngineError(EngineError.stopped) }
        return try body()
      }
    }

    public func nextChange(waitMs: UInt64) throws -> UInt64? {
      try world.lock.withLock {
        let until = Date(timeIntervalSinceNow: Double(waitMs) / 1000)
        while world.version == seen, !stopped, world.lock.wait(until: until) {}
        if stopped { throw EngineError(EngineError.stopped) }
        guard world.version != seen else { return nil }
        seen = world.version
        return seen
      }
    }

    /// The account took this phone off, as a test asks.
    public func revoke() {
      world.lock.withLock { revoked = true; world.changed() }
    }

    public func status() throws -> StatusView {
      try live("status") {
        StatusView(phase: revoked ? .revoked : hasAccount ? .ready : .noAccount, connection: .online, userId: hasAccount ? StandIn.me.id : nil, username: hasAccount ? StandIn.me.handle : "",
          restore: world.restore)
      }
    }

    public func home() throws -> HomeView {
      try live("home") {
        let channels = [(StandIn.general, Cast.Channels.general), (StandIn.loot, Cast.Channels.loot)].enumerated().map { place, channel in
          ChannelView(id: channel.0, name: channel.1, position: UInt32(place), badge: Badge(unread: world.unread[channel.0] ?? 0))
        }
        let voice = world.voice
        guard voice.isThere else {
          return HomeView(loaded: true, servers: [ServerView(id: StandIn.serverId, name: Cast.midgard.name, channels: channels)], dmBadge: Badge(unread: world.unread[StandIn.dm] ?? 0))
        }
        let lounge = ChannelView(id: StandIn.lounge, name: Cast.Rooms.lounge, kind: .voice, position: UInt32(channels.count))
        return HomeView(
          loaded: true, servers: [ServerView(id: StandIn.serverId, name: Cast.midgard.name, channels: channels + [lounge])], dmBadge: Badge(unread: world.unread[StandIn.dm] ?? 0),
          voiceRows: [VoiceRowView(channelId: StandIn.lounge, serverId: StandIn.serverId, name: Cast.Rooms.lounge, people: inLounge)])
      }
    }

    public func dms(utcOffsetMinutes: Int32) throws -> DmsView {
      try live("dms") {
        let last = world.said[StandIn.dm]?.last.map { LastLine(authorIsMe: $0.who == StandIn.me, author: $0.who.name, text: $0.text, atMs: $0.atMs, day: world.lastDay) }
        return DmsView(loaded: true, rows: [DmRowView(id: StandIn.dm, title: StandIn.mira.name, people: [StandIn.mira], last: last, badge: Badge(unread: world.unread[StandIn.dm] ?? 0))])
      }
    }

    public func open(conversationId: String) throws {
      try live("open") {
        guard world.said[conversationId] != nil else { throw EngineError("E_NOT_MEMBER") }
        guard !world.refusesOpens else { throw EngineError("E_TIMEOUT") }
        opened = conversationId
        if (world.unread[conversationId] ?? 0) > 0, let said = world.said[conversationId] { newFrom[conversationId] = said[said.count - Int(world.unread[conversationId]!)].id }
      }
    }

    /// The engine's rule, as far as the stand-in's texts go: a spoiler not opened copies as "||spoiler||", an opened one as its text.
    public func copyText(conversationId: String, key: String, revealedSpoilers: [UInt32]) throws -> String? {
      try live("copyText") { () -> String? in
        guard opened == conversationId, let message = world.said[conversationId]?.first(where: { $0.id == key }) else { return nil }
        var number: UInt32 = 0
        return StandIn.cut(message.text).map { part in
          guard part.spoiler else { return part.text }
          number += 1
          return revealedSpoilers.contains(number) ? part.text : "||spoiler||"
        }.joined()
      }
    }

    public func close(conversationId: String) throws { try live("close") { if opened == conversationId { opened = nil } } }

    public func conversation(conversationId: String, utcOffsetMinutes: Int32) throws -> ConversationView? {
      try live("conversation") { () -> ConversationView? in
        if world.refusesOpens, opened != conversationId, world.said[conversationId] != nil {
          return ConversationView(
            id: conversationId, isDm: conversationId == StandIn.dm, title: StandIn.mira.name, serverId: nil, serverName: nil, people: [StandIn.mira],
            state: .failed(reason: .open, code: "E_TIMEOUT", canRetry: true), rows: [])
        }
        guard opened == conversationId, let said = world.said[conversationId] else { return nil }
        if world.stillJoining {
          return ConversationView(
            id: conversationId, isDm: conversationId == StandIn.dm, title: StandIn.mira.name, serverId: nil, serverName: nil, people: [StandIn.mira], state: .joining, rows: [])
        }
        let isDm = conversationId == StandIn.dm
        var rows: [RowView] = []
        var last: World.Said?
        let day: (Int64) -> Int64 = { ms in let offset = Int64(utcOffsetMinutes) * 60_000; return (ms + offset) / 86_400_000 * 86_400_000 - offset }
        for message in said {
          if last.map({ day($0.atMs) }) != day(message.atMs) { rows.append(.day(key: "day-\(day(message.atMs))", dayStartMs: day(message.atMs))) }
          let starts = last?.who != message.who || message.atMs - (last?.atMs ?? 0) > 7 * 60_000 || newFrom[conversationId] == message.id
          rows.append(.message(MessageView(key: message.id, id: message.id, author: message.who, own: message.who == StandIn.me, atMs: message.atMs, text: message.text, body: StandIn.body(message.text), startsGroup: starts, blocked: message.blocked)))
          last = message
        }
        let title = isDm ? StandIn.mira.name : conversationId == StandIn.general ? Cast.Channels.general : Cast.Channels.loot
        return ConversationView(
          id: conversationId, isDm: isDm, title: title, serverId: isDm ? nil : StandIn.serverId, serverName: isDm ? nil : Cast.midgard.name, people: isDm ? [StandIn.mira] : [], earlier: .noMore,
          rows: rows, newFromKey: newFrom[conversationId])
      }
    }

    public func loadEarlier(conversationId: String) throws { try live("loadEarlier") {} }

    public func markRead(conversationId: String) throws {
      try live("markRead") {
        world.unread[conversationId] = 0
        world.changed()
      }
    }

    public func send(conversationId: String, text: String, replyTo: String?) throws -> String {
      let id = try live("send") { () -> String in
        guard world.said[conversationId] != nil else { throw EngineError("E_NOT_MEMBER") }
        guard !world.refusesSends else { throw EngineError("E_NETWORK") }
        world.number += 1
        let id = StandIn.id(world.number)
        world.said[conversationId]?.append(World.Said(id: id, who: StandIn.me, atMs: world.nowMs, text: text))
        world.changed()
        return id
      }
      if conversationId == StandIn.dm, let after = world.answerAfter {
        let world = world
        Task.detached {
          try? await Task.sleep(for: after)
          world.lock.withLock {
            world.number += 1
            world.said[StandIn.dm]?.append(World.Said(id: StandIn.id(world.number), who: StandIn.mira, atMs: world.nowMs, text: Cast.Messages.shields))
            world.unread[StandIn.dm, default: 0] += 1
            world.changed()
          }
        }
      }
      return id
    }

    public func takeBack(conversationId: String) throws -> String? { try live("takeBack") { nil } }
    public func react(conversationId: String, messageId: String, emoji: String, on: Bool) throws { try live("react") {} }
    public func reconnect() throws { try live("reconnect") {} }

    public func stop() throws {
      world.lock.withLock {
        asked.append("stop")
        stopped = true
        world.lock.broadcast()
      }
    }
  }
}

/// A key store in memory, for tests.
public final class KeysInMemory: KeyStore, @unchecked Sendable {
  fileprivate let lock = NSLock()
  private var values: [String: Data] = [:]
  public init() {}
  public func get(account: String) throws -> Data? { lock.withLock { values[account] } }
  public func set(account: String, secret: Data) throws { lock.withLock { values[account] = secret } }
  public func delete(account: String) throws { lock.withLock { values[account] = nil } }
}

/// What a session remembers, in memory, for tests.
public final class RememberedInMemory: Remembers, @unchecked Sendable {
  fileprivate let lock = NSLock()
  private var values: [String: Bool] = [:]
  public init() {}
  public var keys: [String] { lock.withLock { values.keys.sorted() } }
  public func bool(forKey key: String) -> Bool { lock.withLock { values[key] ?? false } }
  public func set(_ value: Bool, forKey key: String) { lock.withLock { values[key] = value } }
}

// MARK: Voice

extension StandIn {
  /// A voice channel on Home, Lounge, with Mira in it.
  public var hasVoice: Bool {
    get { world.lock.withLock { world.voice.isThere } }
    set { world.lock.withLock { world.voice.isThere = newValue; world.changed() } }
  }
  /// Mira speaks, or stops.
  public func miraSpeaks(_ on: Bool) { world.lock.withLock { world.voice.miraSpeaks = on; world.changed() } }
  /// A moderator mutes this person, or lifts it.
  public func moderatorMutes(_ on: Bool) { world.lock.withLock { world.voice.mutedByModerator = on; world.changed() } }
  /// The call ends for this phone, as the engine says why.
  public func callEnds(_ end: VoiceEnd) { world.lock.withLock { world.voice.end = end; world.changed() } }
  /// The person's mutes and deafens, in the order the engine took them. For tests.
  public var voiceSent: [VoiceSent] { world.lock.withLock { world.voice.sent } }

  /// In the call, as the engine has it: its microphone and deafen.
  public var dock: DockView? {
    world.lock.withLock { world.voice.inCall ? DockView(mic: Client.mic(world.voice), deafened: world.voice.deafened) : nil }
  }
}

extension StandIn.Client: VoiceCalls {
  /// A deafened person is muted too, as the engine says it (self_mute || self_deaf).
  static func mic(_ voice: StandIn.World.Voice) -> MicView {
    voice.mutedByModerator ? .mutedByModerator : !voice.micAllowed ? .off : voice.deafened ? .muted : voice.mic
  }

  fileprivate var inLounge: [VoicePersonView] {
    let voice = world.voice
    let mira = VoicePersonView(person: StandIn.mira, speaking: voice.miraSpeaks)
    guard voice.inCall, voice.end == nil else { return [mira] }
    let mic = Self.mic(voice)
    return [mira, VoicePersonView(person: StandIn.me, isYou: true, muted: mic != .on, deafened: voice.deafened, mutedByModerator: voice.mutedByModerator)]
  }

  public func voicePreview(channelId: String) throws -> VoicePreviewView {
    try live("voicePreview") {
      guard world.voice.isThere, channelId == StandIn.lounge else { throw EngineError("E_UNKNOWN_CHANNEL") }
      return VoicePreviewView(channelId: channelId, room: Cast.Rooms.lounge, server: Cast.midgard.name, people: inLounge, door: .open(leaves: nil, failed: false))
    }
  }

  public func voiceJoin(channelId: String, micAllowed: Bool) throws {
    try live("voiceJoin") {
      guard world.voice.isThere, channelId == StandIn.lounge else { throw EngineError("E_UNKNOWN_CHANNEL") }
      (world.voice.inCall, world.voice.end, world.voice.micAllowed, world.voice.mic, world.voice.deafened) = (true, nil, micAllowed, .on, false)
      world.changed()
    }
  }

  public func voiceLeave() throws {
    try live("voiceLeave") {
      (world.voice.inCall, world.voice.end) = (false, nil)
      world.changed()
    }
  }

  public func voiceMute(on: Bool) throws {
    if world.lock.withLock({ world.refusesMute ? { world.refusesMute = false; return true }() : false }) { throw EngineError("E_NETWORK") }
    try live("voiceMute") {
      world.voice.sent.append(.mute(on))
      guard world.voice.inCall, !world.voice.mutedByModerator || on else { return }
      world.voice.mic = on ? .muted : .on
      // Unmuting undeafens too, as the engine's does.
      if !on { world.voice.deafened = false }
      world.changed()
    }
  }

  public func voiceDeafen(on: Bool) throws {
    try live("voiceDeafen") {
      world.voice.sent.append(.deafen(on))
      guard world.voice.inCall else { return }
      world.voice.deafened = on
      world.changed()
    }
  }

  public func voiceRoom() -> RoomView? {
    world.lock.withLock {
      let voice = world.voice
      guard voice.inCall else { return nil }
      let mic = Self.mic(voice)
      let banner: VoiceBanner? = voice.mutedByModerator ? .mutedByModerator : mic == .off ? .microphoneBlocked : nil
      return RoomView(
        channelId: StandIn.lounge, room: Cast.Rooms.lounge, server: Cast.midgard.name, phase: voice.end == nil ? .live : .ended, people: inLounge, ping: 24,
        dock: DockView(mic: mic, deafened: voice.deafened), banner: banner, end: voice.end)
    }
  }

  public func voiceInterrupted(on: Bool) throws { try live("voiceInterrupted") {} }
  public func voiceRouteChanged() throws { try live("voiceRouteChanged") {} }
  public func voicePersonVolume(personId: String, percent: UInt32) throws { try live("voicePersonVolume") {} }
  public func voiceMuteForMe(personId: String, on: Bool) throws { try live("voiceMuteForMe") {} }
}

/// A mute or a deafen, as the stand-in's engine took it (StandIn.voiceSent).
public enum VoiceSent: Equatable, Sendable {
  case mute(Bool)
  case deafen(Bool)
}
