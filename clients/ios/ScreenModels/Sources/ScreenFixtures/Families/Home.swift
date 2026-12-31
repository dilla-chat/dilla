import ScreenModels

// Home, with the list of servers and the sheets over it.
extension Fixtures {
  /// Of the families that are begun, what is still to come. It has to be exactly that: a page that is built leaves this list.
  public static let toCome: Set<String> = [
    // Pins, threads, the viewer, the design's third answers and the gaps: (c2), (g), (h), (i).
    "Open2-1.2", "Open3-A1-threads", "Open3-A2-pins-loading", "Open3-A2-pins-none", "Open3-A2-pins-not-loaded", "Open3-A3-thread-first-missing",
    "Open3-A3-thread-first-removed", "Open3-A3-thread-no-replies", "Open3-A4-unread-at-message", "Open3-A4-unread-in-thread",
    "Open3-A5-removed-in-pins", "Open3-A5-removed-in-thread", "Open3-A6-header-largest-text", "Open3-B1-reaction-added-or-removed",
    "Open3-B2-edit-copied", "Open3-B2-edit-copy-the-text", "Open3-C1-same-name-one", "Open3-C1-same-name-two", "States-41-4:old=app",
    "States-C-2:lost=channel", "States-D-5:media=playing", "States-D-5:viewer=failed",
    "DM:start=actions", "DM:start=replying", "DM:start=photo", "41-3.2", "41-4.3", "44-2.2", "48-1.1", "D-3.2", "D-4.1", "D-4.2", "D-4.3", "D-5.1", "D-5.2", "D-5.3", "D-6.2",
    "E-1.1", "E-1.2", "E-3.2", "F-1.1", "F-1.2", "I-3.1",
    "Open-2.6", "Open-3.3", "Open-3.7", "Open-3.8", "Open-3.9", "Open-3.10", "Open2-1.1", "Open2-1.3", "Open2-1.4", "Open2-1.5", "Open2-1.6", "Open2-1.7", "Open2-1.8", "Open2-1.9", "Open2-1.10",
  ]

  static let home: [Fixture] = [
    here("Servers", open()),
    here("41-3.1", catchingUp),
    here("R5-4-restoring", { var state = atHome; state.restored = Progress(done: 3, total: 10); return state }()),
    here("R5-4-restored", { var state = atHome; state.restored = Progress(done: 10, total: 10); return state }()),
    here("R5-4-some-could-not-be-restored", { var state = atHome; state.hasGaps = true; return state }()),
    here("R5-4-no-archive", { var state = atHome; state.noArchive = true; return state }()),
    here("C-2.1", removed),
    Fixture("C-2.2", folding(folded)(with(rows: folded), .toggleCategory(id: raids.id)), next: onHome(folded)),
    here("C-3.1", asking(.channel(id: idOf(Cast.Channels.loot), name: Cast.Channels.loot, server: Cast.midgard.name, isUnread: true, muted: false))),
    here("C-3.2", asking(.notify(id: idOf(Cast.Channels.loot), .channel(name: Cast.Channels.loot, server: Cast.midgard.name, choice: .all, serverChoice: .mentions)))),
    here("C-4.1", asking(.leave(id: Cast.midgard.at, server: Cast.midgard.name, .asked))),
    here("C-4.2", asking(.leave(id: Cast.midgard.at, server: Cast.midgard.name, .owner))),
    here("C-5.1", open(lost("19:40"))),
    here("C-5.2", asking(.removeInstance(Cast.bridgeWatch.at.instance, .asked))),
    here("States-C-4:state=actions", asking(.server(id: Cast.vanaheim.at, name: Cast.vanaheim.name, isUnread: true, muted: false), over: servers)),
    here("States-C-4:state=owner", asking(.server(id: Cast.midgard.at, name: Cast.midgard.name, isUnread: false, muted: false, isOwner: true), over: servers)),
    here("States-C-4:state=noanswer", asking(.leave(id: Cast.midgard.at, server: Cast.midgard.name, .noAnswer))),
    here("States-C-5:state=never", open(lost(nil))),
    here("States-C-5:state=failed", asking(.removeInstance(Cast.bridgeWatch.at.instance, .keyKept))),
    here("States-C-5:state=unfinished", asking(.removeInstance(Cast.bridgeWatch.at.instance, .unfinished))),
  ]

  private static func here(_ id: String, _ state: HomeState) -> Fixture {
    switch state.sheet {
    // The finger that moves the page may begin on a button, and the question would be another one after it.
    case .leave, .removeInstance: return Fixture(id, state, sends: HomeAction.self)
    default: break
    }
    // Nor does a pull close a sheet here: the sweep would go on behind it.
    return state.sheet == nil ? Fixture(id, state, next: onHome(channels)) : Fixture(id, state) { state, action in action == .closeSheet ? state : onHome(channels)(state, action) }
  }

  // MARK: The servers

  public static let servers = ServersState(groups: [
    group(Cast.midgard, row(Cast.midgard, ServerCount(online: 4, inVoice: 3), isOpen: true), row(Cast.vanaheim, ServerCount(online: 2, inVoice: 0), .mention(2))),
    group(Cast.bridgeWatch, row(Cast.bridgeWatch, ServerCount(online: 1, inVoice: 3), .new(5))),
  ])

  private static func lost(_ lastSeen: String?) -> ServersState {
    ServersState(groups: [
      group(Cast.midgard, row(Cast.midgard, ServerCount(online: 4, inVoice: 3), isOpen: true), row(Cast.vanaheim, ServerCount(online: 2, inVoice: 0))),
      InstanceGroup(instance: Cast.bridgeWatch.at.instance, handle: Cast.bridgeWatch.handle, reachable: false, lastSeen: lastSeen, servers: [row(Cast.bridgeWatch, nil)]),
    ])
  }

  private static func group(_ of: CastServer, _ servers: ServerRow...) -> InstanceGroup { InstanceGroup(instance: of.at.instance, handle: of.handle, servers: servers) }
  private static func row(_ server: CastServer, _ count: ServerCount?, _ mark: Mark = .none, isOpen: Bool = false) -> ServerRow {
    ServerRow(id: server.at, name: server.name, initials: AvatarRule.initials(of: server.name), count: count, mark: mark, isOpen: isOpen)
  }
  private static func named(_ id: RemoteId) -> String { Cast.servers.first { $0.at == id }?.name ?? "" }

  // MARK: What Home shows

  private static func with(rows: [HomeRow]) -> HomeState {
    var next = atHome
    next.rows = .ready(rows)
    return next
  }
  private static func open(_ list: ServersState = servers) -> HomeState {
    var next = atHome
    next.servers = list
    return next
  }
  private static func asking(_ sheet: HomeSheet, over list: ServersState? = nil) -> HomeState {
    var next = atHome
    (next.servers, next.sheet) = (list, sheet)
    return next
  }

  private static let raids = CategoryRow(id: idOf("raids"), name: Cast.Categories.raids, shown: 6, total: 6)
  private static func channel(_ name: String, by author: String? = nil, _ last: String? = nil, _ mark: Mark = .none, isPrivate: Bool = false, isSlow: Bool = false, checking: Bool = false) -> HomeRow {
    .channel(ChannelRow(id: idOf(name), name: name, last: last.map { LastMessage(author: author, quote($0)) }, mark: mark, isPrivate: isPrivate, isSlow: isSlow, checking: checking))
  }
  /// As the boards of the states draw it: without the people.
  private static let counted = HomeRow.voice(VoiceRow(id: idOf("lounge"), name: Cast.Rooms.lounge, count: 3))

  private static let folded: [HomeRow] = [
    counted, channel(Cast.Channels.general), channel(Cast.Channels.announcements, isSlow: true), .category(raids),
    channel(Cast.Channels.loot, by: Cast.lin.name, "@\(Cast.ada.name) \(Cast.Messages.whichChest)", .mention(1)), channel(Cast.Channels.planning, by: Cast.bjorn.name, Cast.Messages.thursdayThen, .new(4)),
    channel(Cast.Channels.longName), channel(Cast.Channels.patchNotes), channel(Cast.Channels.random), channel(Cast.Channels.market),
    .category(CategoryRow(id: idOf("officers-category"), name: Cast.Categories.officers, shown: 1, total: 1)), channel(Cast.Channels.officers, isPrivate: true),
    .voice(VoiceRow(id: idOf("afk"), name: Cast.Rooms.afk, isAfk: true)),
  ]

  private static let ofVanaheim: [HomeRow] = [
    channel(Cast.Channels.market), channel(Cast.Channels.trades, by: Cast.kari.name, Cast.Messages.twoTorches, .new(1)), .voice(VoiceRow(id: idOf("hall"), name: Cast.Rooms.hall)),
  ]
  private static let removed: HomeState = {
    var next = with(rows: ofVanaheim)
    (next.server, next.removedFrom) = (ServerHead(id: Cast.vanaheim.at, name: Cast.vanaheim.name, online: 2, inVoice: 0), Cast.midgard.name)
    return next
  }()

  private static let catchingUp: HomeState = {
    var next = with(rows: [
      counted, channels[1], channels[2], channel(Cast.Channels.loot, by: Cast.lin.name, Cast.Messages.whichChest, checking: true), channel(Cast.Channels.longName, checking: true),
      .voice(VoiceRow(id: idOf("harbour"), name: Cast.Rooms.harbour)),
    ])
    next.connection = .catchingUp
    return next
  }()

  // MARK: What a touch does

  /// As far as this one screen shows it. `whole`: every row, for a category that is opened again.
  static func onHome(_ whole: [HomeRow]) -> @Sendable (HomeState, HomeAction) -> HomeState {
    { state, action in
      var next = state
      func change(_ id: RemoteId, _ row: (ChannelRow) -> ChannelRow) {
        guard case .ready(let rows) = state.rows else { return }
        next.rows = .ready(rows.map { if case .channel(let channel) = $0, channel.id == id { .channel(row(channel)) } else { $0 } })
      }
      switch action {
      case .toggleCategory: return folding(whole)(state, action)
      case .openServers: if state.server != nil { next.servers = servers }
      case .closeServers: next.servers = nil
      case .openServer(let id):
        if id == Cast.midgard.at { return atHome }
        next = with(rows: ofVanaheim)
        next.server = id == Cast.vanaheim.at ? removed.server : ServerHead(id: Cast.bridgeWatch.at, name: Cast.bridgeWatch.name, online: 1, inVoice: 3, mentionsElsewhere: 2, writesAs: Cast.bridgeWatch.handle)
      case .serverActions(let id):
        let group = state.servers?.groups.first { $0.instance == id.instance }, isOurs = id == Cast.midgard.at
        next.sheet = .server(id: id, name: named(id), isUnread: group?.servers.first { $0.id == id }?.mark != Mark.none, muted: false, isOwner: isOurs, reachable: group?.reachable != false)
      case .channelActions(let id):
        guard case .ready(let rows) = state.rows, let server = state.server else { break }
        for case .channel(let row) in rows where row.id == id { next.sheet = .channel(id: id, name: row.name, server: server.name, isUnread: row.mark != .none, muted: row.muted) }
      case .markRead(let id):
        next.sheet = nil
        change(id) { ChannelRow(id: $0.id, name: $0.name, last: $0.last, isPrivate: $0.isPrivate, isSlow: $0.isSlow, muted: $0.muted, checking: $0.checking) }
      case .mute(let id, let on):
        next.sheet = nil
        change(id) { ChannelRow(id: $0.id, name: $0.name, last: $0.last, mark: $0.mark, isPrivate: $0.isPrivate, isSlow: $0.isSlow, muted: on, checking: $0.checking) }
      case .askNotify(let id):
        if case .channel(_, let name, let server, _, _, let notify) = state.sheet { next.sheet = .notify(id: id, .channel(name: name, server: server, choice: notify, serverChoice: .mentions)) }
        else { next.sheet = .notify(id: id, .server(name: named(id), choice: .mentions)) }
      case .notify(let id, let choice):
        switch state.sheet {
        case .notify(_, .channel(let name, let server, _, let ofServer), _): next.sheet = .notify(id: id, .channel(name: name, server: server, choice: choice, serverChoice: ofServer))
        case .notify(_, .server(let name, let before), _): next.sheet = .notify(id: id, .server(name: name, choice: choice ?? before))
        default: break
        }
      case .askLeave(let id): next.sheet = .leave(id: id, server: named(id), id == Cast.midgard.at ? .owner : .asked)
      case .leave(let id): next.sheet = .leave(id: id, server: named(id), .leaving)
      case .askRemoveInstance(let instance): next.sheet = .removeInstance(instance, .asked)
      case .removeInstance(let instance): next.sheet = .removeInstance(instance, .removing)
      case .openPins, .copyLink, .closeSheet: next.sheet = nil
      case .closeRemoved: next.removedFrom = nil
      case .closeHistory: (next.hasGaps, next.noArchive) = (false, false)
      default: break
      }
      return next
    }
  }
}
