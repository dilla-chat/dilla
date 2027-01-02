// The channels of one server, and the bar with the four tabs.

/// The four places of the app. (SwiftUI has a `Tab` of its own.)
public enum HomeTab: Equatable, Hashable, Sendable, CaseIterable { case home, messages, activity, you }

/// What waits behind the other tabs. The kind of mark is its colour; it is always said as new.
public struct TabMarks: Equatable, Sendable {
  public var messages: Mark
  public var activity: Mark

  public init(messages: Mark = .none, activity: Mark = .none) {
    self.messages = messages
    self.activity = activity
  }
}

/// The bar alone, as the gallery shows it.
public struct TabsState: Equatable, Sendable {
  public var active: HomeTab
  public var marks: TabMarks

  public init(active: HomeTab, marks: TabMarks) {
    self.active = active
    self.marks = marks
  }
}

public struct ServerHead: Equatable, Sendable, Discreet {
  /// Which server it is: two can have the same name.
  public let id: RemoteId
  public let name: String
  public let online: Int
  public let inVoice: Int
  public let mentionsElsewhere: Int
  /// The handle, for five seconds once the channels of a server of another account are shown. Then the view-model takes it away.
  public let writesAs: String?

  public init(id: RemoteId, name: String, online: Int, inVoice: Int, mentionsElsewhere: Int = 0, writesAs: String? = nil) {
    self.id = id
    self.name = name.plain
    self.online = online
    self.inVoice = inVoice
    self.mentionsElsewhere = mentionsElsewhere
    self.writesAs = writesAs?.plain
  }
}

/// `author` is nil where the text says itself who did what.
public struct LastMessage: Equatable, Sendable, Discreet {
  public let author: String?
  public let excerpt: Excerpt

  public init(author: String?, _ excerpt: Excerpt) {
    self.author = author?.plain
    self.excerpt = excerpt
  }
}

public struct ChannelRow: Equatable, Identifiable, Sendable, Discreet {
  public let id: RemoteId
  public let name: String
  /// For the line below the name, where something is new.
  public let last: LastMessage?
  public let mark: Mark
  public let isPrivate: Bool
  public let isSlow: Bool
  public let muted: Bool
  /// The server has not said yet what is new here, so nothing is claimed.
  public let checking: Bool

  public init(id: RemoteId, name: String, last: LastMessage? = nil, mark: Mark = .none, isPrivate: Bool = false, isSlow: Bool = false, muted: Bool = false, checking: Bool = false) {
    self.id = id
    self.name = name.plain
    self.last = last
    self.mark = mark
    self.isPrivate = isPrivate
    self.isSlow = isSlow
    self.muted = muted
    self.checking = checking
  }
}

public struct VoiceRow: Equatable, Identifiable, Sendable, Discreet {
  public let id: RemoteId
  public let name: String
  public let people: [VoicePerson]
  /// How many are there. It can be known before the people are, who then are none.
  public let count: Int
  /// Where people go who have been still for a while.
  public let isAfk: Bool

  public init(id: RemoteId, name: String, people: [VoicePerson] = [], count: Int? = nil, isAfk: Bool = false) {
    self.id = id
    self.name = name.plain
    self.people = people
    self.count = count ?? people.count
    self.isAfk = isAfk
  }
}

public struct CategoryRow: Equatable, Identifiable, Sendable, Discreet {
  public let id: RemoteId
  public let name: String
  public let folded: Bool
  public let shown: Int
  public let total: Int

  public init(id: RemoteId, name: String, folded: Bool = false, shown: Int, total: Int) {
    self.id = id
    self.name = name.plain
    self.folded = folded
    self.shown = shown
    self.total = total
  }
}

public enum HomeRow: Equatable, Identifiable, Sendable {
  case channel(ChannelRow)
  case voice(VoiceRow)
  case category(CategoryRow)

  public var id: String {
    switch self {
    // Each kind counts its ids by itself.
    case .channel(let row): "channel \(row.id.key)"
    case .voice(let row): "voice \(row.id.key)"
    case .category(let row): "category \(row.id.key)"
    }
  }
}

public enum HomeRows: Equatable, Sendable, Discreet {
  case loading
  case failed
  case ready([HomeRow])
  /// The account is in no server yet.
  case noServer(instance: Host, handle: String)
}

public enum HomeNotice: Equatable, Sendable, Discreet {
  /// The instance wants a newer app.
  case appTooOld
  /// The app wants a newer instance.
  case instanceTooOld
}

/// What a person asked for by holding something, over Home.
public enum HomeSheet: Equatable, Sendable, Discreet {
  /// `notify` is nil where the channel does as its server.
  case channel(id: RemoteId, name: String, server: String, isUnread: Bool, muted: Bool, notify: NotifyChoice? = nil)
  /// An owner is told that they cannot leave it. While its instance is not reachable, nobody can.
  case server(id: RemoteId, name: String, isUnread: Bool, muted: Bool, isOwner: Bool = false, reachable: Bool = true)
  /// The state is what holds. `failed`: the last choice could not be kept, with this code.
  case notify(id: RemoteId, NotifyChoiceState, failed: String? = nil)
  case leave(id: RemoteId, server: String, LeaveState)
  /// Whether this phone shall delete all that it holds for an instance. The instance is told nothing.
  case removeInstance(Host, RemoveState)
}

/// How much notifies.
public enum NotifyChoiceState: Equatable, Sendable, Discreet {
  /// No choice: as the server, which is set to `serverChoice`.
  case channel(name: String, server: String, choice: NotifyChoice?, serverChoice: NotifyChoice)
  case server(name: String, choice: NotifyChoice)
  /// No choice: as the phone's own setting, which is `phoneChoice`.
  case conversation(title: String, choice: NotifyChoice?, phoneChoice: NotifyChoice)

  public var choice: NotifyChoice? {
    switch self {
    case .channel(_, _, let choice, _): choice
    case .server(_, let choice): choice
    case .conversation(_, let choice, _): choice
    }
  }
}

public enum LeaveState: Equatable, Sendable, Discreet {
  case asked
  /// There is no way back. It always ends: by the answer, or as `noAnswer` once the engine has waited long enough.
  case leaving
  case failed(code: String)
  /// The person may be out already. To ask again does no harm, and the list says what is true once the instance answers.
  case noAnswer
  /// The owner cannot leave. Also where the person has become the owner meanwhile.
  case owner
}

public enum RemoveState: Equatable, Sendable, CaseIterable {
  case asked, removing
  /// The phone's store of keys refused, and nothing was deleted.
  case keyKept
  /// The key is gone, and the rest could not be deleted yet. The instance stays in the list, so that it can be removed again.
  case unfinished
}

extension HomeSheet {
  /// What was asked for is under way and cannot be taken back, so nothing closes the sheet.
  public var isBusy: Bool {
    switch self {
    case .leave(_, _, .leaving), .removeInstance(_, .removing): true
    default: false
    }
  }
}

public struct HomeState: Equatable, Sendable, Discreet {
  public var server: ServerHead?
  public var connection: ConnectionLine?
  public var rows: HomeRows
  public var callBar: CallBar?
  /// The call of a voice channel ended while the person was elsewhere: in the bar's place until Rejoin or another call.
  public var callLost: CallLost?
  public var tabs: TabMarks
  public var notice: HomeNotice?
  /// How much of the history is there. Once all of it is, the view-model takes this away after a moment.
  public var restored: Progress?
  /// Parts of the history could not be restored. Said until the person closes it.
  public var hasGaps: Bool
  /// No history backup was found: the phone has the messages from now on. Said once, until the person closes it.
  public var noArchive: Bool
  /// A server that this account was taken out of, until the person closes that.
  public var removedFrom: String?
  /// The list under the header, while it is open.
  public var servers: ServersState?
  /// Over all of it, also over that list.
  public var sheet: HomeSheet?

  public init(
    server: ServerHead?, connection: ConnectionLine? = nil, rows: HomeRows, callBar: CallBar? = nil, callLost: CallLost? = nil, tabs: TabMarks = TabMarks(), notice: HomeNotice? = nil, restored: Progress? = nil, hasGaps: Bool = false,
    noArchive: Bool = false, removedFrom: String? = nil, servers: ServersState? = nil, sheet: HomeSheet? = nil
  ) {
    self.server = server
    self.connection = connection
    self.rows = rows
    self.callBar = callBar
    self.callLost = callLost
    self.tabs = tabs
    self.notice = notice
    self.restored = restored
    self.hasGaps = hasGaps
    self.noArchive = noArchive
    (self.removedFrom, self.servers, self.sheet) = (removedFrom, servers, sheet)
  }
}

public enum HomeAction: Equatable, Sendable {
  case openChannel(id: RemoteId)
  case openVoice(id: RemoteId)
  case toggleCategory(id: RemoteId)
  /// The sheet of a channel, text or voice.
  case channelActions(id: RemoteId)
  /// A channel, or all of a server.
  case markRead(id: RemoteId)
  case openServers
  case closeServers
  case openServer(id: RemoteId)
  /// The sheet of a server.
  case serverActions(id: RemoteId)
  /// To sign in at one more.
  case addInstance
  case closeRemoved
  /// The sheet that is open goes, and nothing is done.
  case closeSheet
  case mute(id: RemoteId, on: Bool)
  /// The sheet for how much notifies, of a channel or a server. It opens once that is known.
  case askNotify(id: RemoteId)
  /// Nil: a channel does as its server.
  case notify(id: RemoteId, NotifyChoice?)
  case openPins(id: RemoteId)
  case copyLink(id: RemoteId)
  /// The question first.
  case askLeave(id: RemoteId)
  case leave(id: RemoteId)
  /// The question first.
  case askRemoveInstance(Host)
  case removeInstance(Host)
  case search
  case tryAgain
  case openCall
  case toggleMute
  case leaveCall
  /// The lost call's way back.
  case rejoin
  case tab(HomeTab)
  /// By an invite.
  case joinServer
  case closeHistory
}

public enum TabsAction: Equatable, Sendable { case tab(HomeTab) }

/// A voice channel's call that ended while the person was elsewhere. `dropped`: the connection was lost, the one end that offers Rejoin;
/// any other is said neutrally.
public struct CallLost: Equatable, Sendable, Discreet {
  public let room: String
  public let dropped: Bool
  public init(room: String, dropped: Bool) { (self.room, self.dropped) = (room.plain, dropped) }
}
