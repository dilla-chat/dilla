// What happened to the person while they were away.

/// The latest first: `fresh` until they have read it where it was written, and then `earlier`. A row is in one of the two. Nobody who is
/// blocked is in it.
public struct ActivityState: Equatable, Sendable {
  public var fresh: Loadable<[ActivityRow]>
  public var earlier: [ActivityRow]
  public var older: Older
  public var connection: ConnectionLine?
  public var callBar: CallBar?
  public var tabs: TabMarks

  public init(fresh: Loadable<[ActivityRow]>, earlier: [ActivityRow] = [], older: Older = .none, connection: ConnectionLine? = nil, callBar: CallBar? = nil, tabs: TabMarks = TabMarks()) {
    (self.fresh, self.earlier, self.older) = (fresh, earlier, older)
    (self.connection, self.callBar, self.tabs) = (connection, callBar, tabs)
  }

  /// Whether there is more to show below.
  public enum Older: Equatable, Sendable { case none, offered, loading }

  /// Nothing at all, and none to ask for.
  public var isEmpty: Bool { fresh == .ready([]) && earlier.isEmpty && older == .none }
}

public enum ActivityRow: Equatable, Identifiable, Sendable, Discreet {
  case entry(ActivityEntry)
  /// In a channel that the person can no longer see: neither who nor what is said. It leads nowhere and can be taken away. No `channel`
  /// where this phone never knew its name.
  case gone(id: RemoteId, channel: String?)

  /// Of the row itself.
  public var id: RemoteId {
    switch self {
    case .entry(let entry): entry.id
    case .gone(let id, _): id
    }
  }
}

public struct ActivityEntry: Equatable, Identifiable, Sendable, Discreet {
  public let id: RemoteId
  /// Nil where this phone never knew who it was.
  public let person: Person?
  public let place: ActivityPlace
  public let time: String
  public let what: What

  public init(id: RemoteId, person: Person?, place: ActivityPlace, time: String, what: What) {
    (self.id, self.person, self.place) = (id, person, place)
    (self.time, self.what) = (time, what)
  }

  public enum What: Equatable, Sendable {
    case mentioned(Excerpt, how: Addressed)
    /// The last message of a conversation that is not read.
    case wrote(Excerpt)
    case missedCall
    /// The message is not there any more. The row leads to its time in the conversation.
    case deleted
  }
}

public enum ActivityPlace: Equatable, Sendable, Discreet {
  case channel(name: String, server: String)
  /// With one person.
  case direct
  case group(name: String)
}

/// `unknown`: only that it was for them.
public enum Addressed: Equatable, Sendable, CaseIterable { case byName, reply, everyone, unknown }

public enum ActivityAction: Equatable, Sendable {
  /// To what a row is about.
  case open(id: RemoteId)
  case callBack(id: RemoteId)
  /// Takes away a row whose channel is gone.
  case dismiss(id: RemoteId)
  case showOlder
  case tryAgain
  case tab(HomeTab)
  case openCall
  case toggleMute
  case leaveCall
}
