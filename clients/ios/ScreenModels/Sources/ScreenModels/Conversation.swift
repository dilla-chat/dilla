/// A channel, a conversation with people, or a thread.
public struct ConversationState: Equatable, Identifiable, Sendable {
  /// Which one. With another the page begins anew, and nothing of the one before stays on it: two can have the same name.
  public var id: RemoteId
  public var place: ConversationPlace
  public var content: ConversationContent
  public var field: FieldState
  public var connection: ConnectionLine?
  public var callBar: CallBar?
  public var typing: Typing?
  public var news: News?
  /// It stands in the state, so a turned phone still has it.
  public var sheet: ConversationSheet?

  public init(
    id: RemoteId, place: ConversationPlace, content: ConversationContent, field: FieldState, connection: ConnectionLine? = nil, callBar: CallBar? = nil, typing: Typing? = nil, news: News? = nil,
    sheet: ConversationSheet? = nil
  ) {
    (self.id, self.place, self.content, self.field) = (id, place, content, field)
    (self.connection, self.callBar, self.typing, self.news, self.sheet) = (connection, callBar, typing, news, sheet)
  }

  /// Without a connection nobody can be seen typing.
  public var seenTyping: Typing? { connection == nil ? typing : nil }
}

/// What lies over the conversation.
public enum ConversationSheet: Equatable, Sendable, Discreet {
  /// Not `cameraIsOpen`: the person has refused it.
  case attach(cameraIsOpen: Bool = true)
  /// The upload `file` is over what a message takes. `size` and `smaller`, how large a smaller version would be, are finished short text;
  /// `smaller` is nil where none can be made.
  case tooLarge(file: String, name: String, size: String, smaller: String?)
  /// Every emoji, for a reaction to the message `id`.
  case pickEmoji(id: String, EmojiState)

  /// Another kind is another sheet: it comes anew.
  public var kind: Int {
    switch self {
    case .attach: 1
    case .tooLarge: 2
    case .pickEmoji: 3
    }
  }
}

/// Where the files come from.
public enum AttachFrom: Equatable, Sendable, CaseIterable {
  case photos, camera, files
}

/// What stands in the header.
public enum ConversationPlace: Equatable, Sendable, Discreet {
  /// `members` is nil until the instance has said it.
  case channel(name: String, server: String, members: Int?)
  /// `about`: how they are, as finished short text.
  case dm(Person, about: String)
  /// `people`: how many they are, this person among them.
  case group(title: String, people: Int)
}

public enum ConversationContent: Equatable, Sendable {
  /// Nothing of it is on this phone yet. `slow`: for more than `Motion.slowConnectionAfter`.
  case loading(slow: Bool)
  /// Nothing of it is on this phone, and there is no connection.
  case waitsForConnection
  /// It could not be shown, and nothing of it stands: never empty, never loading.
  case failed(ConversationFailure)
  /// Nothing of a channel shows before the instance is asked, and `instance` and this app do not understand each other.
  /// `old`: which of the two has to be updated.
  case waitsForUpdate(instance: String, old: Outdated)
  case rows(ConversationRows)
}

/// Of an instance and this app, which is too old for the other.
public enum Outdated: Equatable, Sendable, Discreet { case app, instance }

/// Why a conversation could not be shown (round 5's four states, with waiting to be let back in).
public enum ConversationFailure: Equatable, Sendable {
  /// The instance refused its messages: trying again does not change that, and nothing can be written.
  case refused
  /// What came did not pass Dilla's check, so nothing of it is shown and nothing can be written. Only the host can mend it.
  case didNotPass
  /// The messages could not be loaded; the field stays. `canTryAgain`: opening it once more may help.
  case couldNotLoad(canTryAgain: Bool)
}

public struct ConversationRows: Equatable, Sendable {
  /// From the oldest to the newest. None: nothing was ever written there, or, with `joinedLater`, not since this device came.
  public var rows: [ConversationRow]
  /// What is before them.
  public var older: Older
  /// Where the page opens. It counts only then.
  public var startAt: StartAt
  /// True until it is known that nothing was there before. Without rows and with this false, nobody has written there yet.
  public var joinedLater: Bool

  public init(_ rows: [ConversationRow], older: Older = .none, startAt: StartAt = .newest, joinedLater: Bool = true) {
    (self.rows, self.older, self.startAt, self.joinedLater) = (rows, older, startAt, joinedLater)
  }

  public enum Older: Equatable, Sendable {
    case none
    /// The page asks for them by itself when the oldest rows are near.
    case offered
    case loading
    /// The last try did not bring them. The page says so and offers to ask again.
    case failed
  }

  public enum StartAt: Equatable, Sendable {
    case newest
    /// At the line of the new messages, or the newest where there is none.
    case new
    /// From a search, a pin, a reply or a notification. It is tinted for a moment. Another `number` while the page is open leads there again.
    case message(id: String, number: Int = 0)
  }
}

public enum ConversationRow: Equatable, Identifiable, Sendable, Discreet {
  /// The first row of a day, which is finished short text.
  case day(id: String, day: String)
  /// Where what is new begins. At most one.
  case new
  case message(MessageRow)
  /// A call that did not ring.
  case missedCall(id: String, time: String)
  /// The oldest row there is.
  case beginning
  /// Earlier messages that this device was not given, or could not check yet. The message after it begins a group.
  case gap(id: String, why: WhyGap)
  /// Before a run of messages that one member shared with this device: they rest on that member's word. Finished short text.
  case sharedBy(id: String, name: String)

  public enum Key: Hashable, Sendable { case day(String), new, message(String), missedCall(String), beginning, gap(String), sharedBy(String) }
  public var id: Key {
    switch self {
    case .day(let id, _): .day(id)
    case .new: .new
    case .message(let message): .message(message.id)
    case .missedCall(let id, _): .missedCall(id)
    case .beginning: .beginning
    case .gap(let id, _): .gap(id)
    case .sharedBy(let id, _): .sharedBy(id)
    }
  }

  public var message: MessageRow? { if case .message(let message) = self { message } else { nil } }
}

extension [ConversationRow] {
  /// What this person has just written here and is not there yet, below everything else. The newest first.
  public var onTheirWay: [String] { reversed().lazy.map(\.message).prefix { $0?.own == true && $0?.isOnItsWay == true }.compactMap { $0?.id } }
}

public enum WhyGap: Equatable, Sendable {
  /// They were not shared with this device.
  case notShared
  /// They could not be checked yet.
  case unchecked
}

public enum Typing: Equatable, Sendable, Discreet {
  case one(name: String)
  case many
}

/// A direct message or a mention that came somewhere else. It stays for a moment, and says nothing of the text.
public struct News: Equatable, Identifiable, Sendable, Discreet {
  public let id: String
  public let person: Person
  /// Of the conversation, or who wrote.
  public let title: String
  public let place: Place
  public let time: String

  public init(id: String, person: Person, title: String, place: Place, time: String) { (self.id, self.person, self.title, self.place, self.time) = (id, person, title.plain, place, time) }

  public enum Place: Equatable, Sendable, Discreet {
    case dm
    case channel(name: String, server: String)
  }
}

/// What others write while the conversation is open: each is told once. It knows only the last of those that were there, and the oldest, as
/// there may be thousands.
public struct Hearing: Equatable, Sendable {
  private static let kept = 50
  private var last: Set<String>?
  private var oldest: String?

  public init() {}

  public enum Said: Equatable, Sendable, Discreet {
    case one(author: String, Excerpt)
    case many(Int)
  }

  /// What is to be said of these rows, if somebody has written something new. What was loaded before the oldest, or was there as the page opened,
  /// is not new. Nothing is said of a message that is gone, cannot be read or is a blocked person's.
  public mutating func after(_ rows: [ConversationRow]) -> Said? {
    var new: [MessageRow] = []
    if let last {
      for case .message(let message) in rows.reversed() {
        if last.contains(message.id) { break }
        if !message.own { new.append(message) }
        if message.id == oldest { break }
      }
    }
    last = Set(rows.reversed().lazy.compactMap(\.message).filter { !$0.own }.prefix(Self.kept).map(\.id))
    oldest = rows.lazy.compactMap(\.message).first?.id
    let said = new.compactMap { message in message.excerpt.flatMap { $0.kind == .blocked ? nil : (message.author.name, $0) } }
    guard let newest = said.first else { return nil }
    return said.count > 1 ? .many(said.count) : .one(author: newest.0, newest.1)
  }
}

/// What of this person's own could not be sent while the conversation is open: each failure is told once, and again when another try fails.
public struct Failing: Equatable, Sendable {
  private var known: Set<String>?
  private var oldest: String?

  public init() {}

  /// How many failed since the last rows. What had failed as the page opened, or in older messages that were loaded, is not new.
  public mutating func after(_ rows: [ConversationRow]) -> Int {
    var now: Set<String> = []
    for case .message(let message) in rows.reversed() {
      if message.marks.contains(.notSent) { now.insert(message.id) }
      if message.id == oldest { break }
    }
    let new = known.map { now.subtracting($0).count } ?? 0
    (known, oldest) = (now, rows.lazy.compactMap(\.message).first?.id)
    return new
  }
}

/// What a person did, and in which conversation: the phone's own picker comes back long after it was opened, when another may stand there.
public struct InConversation: Equatable, Sendable {
  public let id: RemoteId
  public let action: ConversationAction

  public init(_ id: RemoteId, _ action: ConversationAction) { (self.id, self.action) = (id, action) }
}

public enum ConversationAction: Equatable, Sendable, Discreet {
  case back
  /// What the update is, and where it comes from.
  case openUpdate
  case openThreads
  /// Of a channel with its members, or of a person.
  case openInfo
  case call
  case callBack(id: String)
  /// The oldest rows are near.
  case loadOlder
  /// Open it once more, after it failed.
  case tryAgain
  /// Whether the person is at the end, where they see what comes. Told once as the list opens, and at each change. While they are not, no row may
  /// leave at the other end: they may be reading it.
  case atNewest(isThere: Bool)
  case act(id: String, MessageAction)
  case field(FieldAction)
  case openNews(id: String)
  /// Its time is over, or it was swiped away.
  case newsGone(id: String)
  case openCall
  case toggleMute
  case leaveCall
  case closeSheet
  case attach(AttachFrom)
  /// Of the phone, where the camera can be allowed again.
  case openSettings
  case sendSmaller(file: String)
  case ofEmoji(EmojiAction)
}
