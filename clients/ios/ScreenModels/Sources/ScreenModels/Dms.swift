// The conversations with people and groups, and whom to write to.

/// The conversations at the instance whose server is open, the latest first. Without a connection they stay as they were. The one with a
/// person who is blocked is not among them; a group with them in it stays.
public struct DmsState: Equatable, Sendable {
  public var rows: Loadable<[DmRow]>
  /// How many people are there now, and not idle, of the conversations with one person. Nobody of a group is counted.
  public var online: Int
  public var connection: ConnectionLine?
  public var callBar: CallBar?
  public var tabs: TabMarks
  public var sheet: DmSheet?

  public init(rows: Loadable<[DmRow]>, online: Int, connection: ConnectionLine? = nil, callBar: CallBar? = nil, tabs: TabMarks = TabMarks(), sheet: DmSheet? = nil) {
    (self.rows, self.online, self.connection) = (rows, online, connection)
    (self.callBar, self.tabs, self.sheet) = (callBar, tabs, sheet)
  }
}

/// What a person asked for by holding a conversation.
public enum DmSheet: Equatable, Sendable, Discreet {
  /// No `notify`: the conversation does as the phone's own setting says.
  case actions(id: RemoteId, title: String, isUnread: Bool, muted: Bool, notify: NotifyChoice? = nil)
  /// `failed`: the last choice could not be kept, with this code. The state is what holds.
  case notify(id: RemoteId, NotifyChoiceState, failed: String? = nil)
}

public enum DmsAction: Equatable, Sendable {
  case open(id: RemoteId)
  /// The sheet of a conversation.
  case actions(id: RemoteId)
  case markRead(id: RemoteId)
  case mute(id: RemoteId, on: Bool)
  /// The sheet for how much notifies.
  case askNotify(id: RemoteId)
  /// Nil: as the phone's own setting says.
  case notify(id: RemoteId, NotifyChoice?)
  case closeSheet
  /// To choose whom to write to.
  case new
  case search
  case tryAgain
  case tab(HomeTab)
  case openCall
  case toggleMute
  case leaveCall
}

// MARK: Whom to write to

public struct Pickable: Equatable, Identifiable, Sendable {
  public let person: Person
  public var picked: Bool
  public var id: RemoteId { person.id }

  public init(person: Person, picked: Bool = false) { (self.person, self.picked) = (person, picked) }
}

/// Why no conversation is open. Nothing says more than these.
public enum NewDmFailure: Equatable, Sendable, Discreet {
  /// The answer was lost, or the list did not come after it. With one person it is the same conversation again. A group may have been made,
  /// and another try makes a second.
  case noAnswer
  /// One of them has no account that takes messages. The instance does not say who.
  case cannotReceive
  /// More people than this instance allows.
  case tooMany
  case failed(code: String)
}

public enum NewDmButton: Equatable, Sendable { case off, message, startGroup }

/// Of the open server: everybody but the person, the bots, and those that they have blocked.
public struct NewDmState: Equatable, Sendable, Discreet {
  public var query: String
  /// Those that `query` finds, all of them without one. The two change together: a new text never stands over what an older one found.
  public var people: Loadable<[Pickable]>
  /// How many are ticked, also of those that the search does not show now. Whoever leaves the server is no longer counted: there is no row
  /// to take the tick from.
  public var chosen: Int
  /// The conversation is being opened.
  public var opening: Bool
  /// Until somebody else is picked, or the conversation is being opened once more: the same failure is then a new one.
  public var failure: NewDmFailure?
  /// Whether the person is in a server at all.
  public var hasServer: Bool
  /// A group has room for so many, the person counted, and is fixed once it is made.
  public var most: Int

  public init(query: String = "", people: Loadable<[Pickable]>, chosen: Int = 0, opening: Bool = false, failure: NewDmFailure? = nil, hasServer: Bool = true, most: Int = 10) {
    (self.query, self.people, self.chosen, self.opening) = (query, people, chosen, opening)
    (self.failure, self.hasServer, self.most) = (failure, hasServer, most)
  }

  public var isFull: Bool { chosen >= most - 1 }
  public var button: NewDmButton { chosen == 0 ? .off : chosen == 1 ? .message : .startGroup }
  /// Not while there is nobody, nor where the same people would only be refused again.
  public var canStart: Bool { chosen > 0 && failure != .cannotReceive && failure != .tooMany }
  /// Some of them are out of sight, by the search.
  public var hidesChosen: Bool { if case .ready(let people) = people { people.eachOnce().count(where: \.picked) < chosen } else { false } }
  /// Nobody is in the server but this person, so there is nobody to look for either.
  public var isAlone: Bool { people == .ready([]) && query.isEmpty && chosen == 0 }

  /// Whether the action means anything now: see `StartState`.
  public func takes(_ action: NewDmAction) -> Bool {
    switch action {
    case .back, .tryAgain: true
    case .search: !opening
    case .pick(_, let on): !opening && (!on || !isFull)
    case .start: !opening && canStart
    }
  }
}

public enum NewDmAction: Equatable, Sendable, Discreet {
  case back
  case search(String)
  case pick(id: RemoteId, on: Bool)
  case start
  case tryAgain
}
