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
  public let name: String
  public let online: Int
  public let inVoice: Int
  public let mentionsElsewhere: Int

  public init(name: String, online: Int, inVoice: Int, mentionsElsewhere: Int = 0) {
    self.name = name.plain
    self.online = online
    self.inVoice = inVoice
    self.mentionsElsewhere = mentionsElsewhere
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
  public let id: String
  public let name: String
  /// For the line below the name, where something is new.
  public let last: LastMessage?
  public let mark: Mark
  public let isPrivate: Bool
  public let isSlow: Bool
  public let muted: Bool
  /// The server has not said yet what is new here, so nothing is claimed.
  public let checking: Bool

  public init(id: String, name: String, last: LastMessage? = nil, mark: Mark = .none, isPrivate: Bool = false, isSlow: Bool = false, muted: Bool = false, checking: Bool = false) {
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
  public let id: String
  public let name: String
  public let people: [VoicePerson]
  /// How many are there. It can be known before the people are, who then are none.
  public let count: Int
  /// Where people go who have been still for a while.
  public let isAfk: Bool

  public init(id: String, name: String, people: [VoicePerson] = [], count: Int? = nil, isAfk: Bool = false) {
    self.id = id
    self.name = name.plain
    self.people = people
    self.count = count ?? people.count
    self.isAfk = isAfk
  }
}

public struct CategoryRow: Equatable, Identifiable, Sendable, Discreet {
  public let id: String
  public let name: String
  public let folded: Bool
  public let shown: Int
  public let total: Int

  public init(id: String, name: String, folded: Bool = false, shown: Int, total: Int) {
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
    case .channel(let row): "channel \(row.id)"
    case .voice(let row): "voice \(row.id)"
    case .category(let row): "category \(row.id)"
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
  /// A link led to a channel that this person may not see any more.
  case channelGone(String)
  /// For a moment after switching to a server of another account.
  case signedInAs(handle: String)
}

public struct HomeState: Equatable, Sendable {
  public var server: ServerHead?
  public var connection: ConnectionLine?
  public var rows: HomeRows
  public var callBar: CallBar?
  public var tabs: TabMarks
  public var notice: HomeNotice?
  /// How much of the history is there. Once all of it is, the view-model takes this away after a moment.
  public var restored: Progress?
  /// Parts of the history could not be restored. Said until the person closes it.
  public var hasGaps: Bool

  public init(server: ServerHead?, connection: ConnectionLine? = nil, rows: HomeRows, callBar: CallBar? = nil, tabs: TabMarks = TabMarks(), notice: HomeNotice? = nil, restored: Progress? = nil, hasGaps: Bool = false) {
    self.server = server
    self.connection = connection
    self.rows = rows
    self.callBar = callBar
    self.tabs = tabs
    self.notice = notice
    self.restored = restored
    self.hasGaps = hasGaps
  }
}

public enum HomeAction: Equatable, Sendable {
  case openChannel(id: String)
  case openVoice(id: String)
  case toggleCategory(id: String)
  case channelActions(id: String)
  case markRead(id: String)
  case openServers
  case search
  case tryAgain
  case openCall
  case toggleMute
  case leaveCall
  case tab(HomeTab)
  case joinServer
  case closeHistory
}

public enum TabsAction: Equatable, Sendable { case tab(HomeTab) }
