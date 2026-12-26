// A message, what hangs on it, and the field in which the next one is written.

/// A piece of a message's text.
public enum Span: Equatable, Sendable {
  case plain(String)
  case mention(name: String, you: Bool)
  case channelLink(String)
  case link(String)
  /// Hidden until it is touched.
  case spoiler(String)
  case code(String)
  /// One of the server's own.
  case emoji(PictureRef, name: String)
}

public enum MessageBody: Equatable, Sendable {
  case text([Span])
  case deleted
  case unreadable
  /// From somebody who is blocked. The text is there once a person asked to see it.
  case blocked(shown: [Span]?)
}

/// What a message answers.
public enum ReplyLine: Equatable, Sendable {
  case to(name: String, text: String)
  case deleted
}

public enum MessageMark: Equatable, Hashable, Sendable {
  case sending
  case waitingForConnection
  case notSent
  case edited
  case pinned
  /// It was sent before this person came, and somebody shared it.
  case shared(by: String)
}

/// A picture or another file: in a message, or in the field before it is sent.
public struct FileCard: Equatable, Identifiable, Sendable {
  public enum State: Equatable, Sendable {
    case ready
    /// A large picture on mobile data.
    case waitsForTap
    case notSaved
    case tooLargeToOpen
    case gone
    case cannotPlay
    // Before it is sent:
    case uploading(Progress)
    case failed(code: String)
    case tooLargeToSend
  }

  public let id: String
  public let name: String
  /// "1.2 MB", or with a length: "0:42 · 310 KB".
  public let size: String
  public let picture: PictureRef?
  public let state: State

  public init(id: String, name: String, size: String, picture: PictureRef? = nil, state: State = .ready) {
    self.id = id
    self.name = name
    self.size = size
    self.picture = picture
    self.state = state
  }
}

public enum LinkPreview: Equatable, Sendable {
  case fetching
  case ready(site: String, title: String, text: String?, picture: PictureRef?, link: String)
}

public struct Reaction: Equatable, Identifiable, Sendable {
  public enum Sign: Equatable, Sendable {
    case text(String)
    case picture(PictureRef)
  }

  public let id: String
  public let sign: Sign
  /// "thumbs up"
  public let name: String
  public let count: Int
  public let yours: Bool

  public init(id: String, sign: Sign, name: String, count: Int = 0, yours: Bool = false) {
    self.id = id
    self.sign = sign
    self.name = name
    self.count = count
    self.yours = yours
  }
}

public struct ThreadChip: Equatable, Sendable {
  public let replies: Int
  public let last: String

  public init(replies: Int, last: String) {
    self.replies = replies
    self.last = last
  }
}

/// What a person may do with a message, in the order in which it is offered.
public enum MessageActionKind: Equatable, Hashable, Sendable, CaseIterable {
  case reply, replyInThread, copyText, markUnread, retry, pin, edit, discard, delete, report, block
}

public struct MessageRow: Equatable, Identifiable, Sendable {
  public let id: String
  public let author: Person
  public let own: Bool
  public let time: String
  /// The next ones of the same person follow without a name and a time.
  public let startsGroup: Bool
  public let body: MessageBody
  public let replyTo: ReplyLine?
  public let files: [FileCard]
  public let preview: LinkPreview?
  public let reactions: [Reaction]
  public let thread: ThreadChip?
  public let marks: Set<MessageMark>
  public let actions: [MessageActionKind]

  public init(
    id: String, author: Person, own: Bool = false, time: String, startsGroup: Bool = true, body: MessageBody, replyTo: ReplyLine? = nil, files: [FileCard] = [],
    preview: LinkPreview? = nil, reactions: [Reaction] = [], thread: ThreadChip? = nil, marks: Set<MessageMark> = [], actions: [MessageActionKind] = []
  ) {
    self.id = id
    self.author = author
    self.own = own
    self.time = time
    self.startsGroup = startsGroup
    self.body = body
    self.replyTo = replyTo
    self.files = files
    self.preview = preview
    self.reactions = reactions
    self.thread = thread
    self.marks = marks
    self.actions = actions
  }
}

public enum MessageAction: Equatable, Sendable {
  /// One of the message's own list, from its sheet, a swipe or a screen reader.
  case act(MessageActionKind)
  /// The sheet with that list.
  case openActions
  case react(id: String)
  case moreReactions
  case openThread
  case openFile(id: String)
  case saveFile(id: String)
  case openLink(String)
  case openChannel(String)
  /// The message that this one answers.
  case openOriginal
  case showBlocked
}

// MARK: The field

public enum FieldPlace: Equatable, Sendable {
  case channel(String)
  /// A person or a group, by its title.
  case dm(String)
  case thread
}

/// What the field offers while a name, a channel or an emoji is being typed.
public struct Suggestion: Equatable, Identifiable, Sendable {
  public enum What: Equatable, Sendable {
    case person(Person)
    case everyone
    case channel(String)
    case emoji(PictureRef, name: String)
  }

  public let id: String
  public let what: What

  public init(id: String, what: What) {
    self.id = id
    self.what = what
  }
}

public struct OpenField: Equatable, Sendable {
  public var text: String
  public var place: FieldPlace
  public var reply: ReplyLine?
  public var editing: Bool
  public var files: [FileCard]
  public var suggestions: [Suggestion]
  /// How many letters are left, once it is worth saying. Under zero: that many too many.
  public var left: Int?
  /// Slow mode: until when this person waits. The text stays.
  public var slowFor: String?

  public init(text: String = "", place: FieldPlace, reply: ReplyLine? = nil, editing: Bool = false, files: [FileCard] = [], suggestions: [Suggestion] = [], left: Int? = nil, slowFor: String? = nil) {
    self.text = text
    self.place = place
    self.reply = reply
    self.editing = editing
    self.files = files
    self.suggestions = suggestions
    self.left = left
    self.slowFor = slowFor
  }

  /// Whether there is something to send, and nothing in its way.
  public var canSend: Bool {
    let isReady = files.allSatisfy { $0.state == .ready }
    return isReady && (left ?? 0) >= 0 && slowFor == nil && !(files.isEmpty && text.allSatisfy(\.isWhitespace))
  }
}

/// Why nothing can be written here now.
public enum FieldClosed: Equatable, Sendable {
  case onlySomeMayPost(channel: String)
  case mayNotWrite(channel: String)
  case timedOut(until: String)
  case safety(TrustStop)
  case needsUpdate
}

public enum FieldState: Equatable, Sendable {
  case open(OpenField)
  case closed(FieldClosed)
}

public enum FieldAction: Equatable, Sendable {
  case edit(String)
  case send
  case attach
  /// Away with the reply or the edit above the field.
  case cancel
  case choose(suggestion: String)
  case removeFile(id: String)
  case retryFile(id: String)
  case compareSafetyNumbers
  case update
}

// MARK: Emoji

public struct EmojiSign: Equatable, Identifiable, Sendable {
  public let id: String
  public let sign: Reaction.Sign
  public let name: String

  public init(id: String, sign: Reaction.Sign, name: String) {
    self.id = id
    self.sign = sign
    self.name = name
  }
}

public enum EmojiTab: Equatable, Hashable, Sendable, CaseIterable { case recent, server, all }

public struct EmojiState: Equatable, Sendable {
  public var query: String
  public var tab: EmojiTab
  public var server: String
  /// What is shown: of the tab, or found by the query.
  public var signs: [EmojiSign]

  public init(query: String = "", tab: EmojiTab, server: String, signs: [EmojiSign]) {
    self.query = query
    self.tab = tab
    self.server = server
    self.signs = signs
  }
}

public enum EmojiAction: Equatable, Sendable {
  case search(String)
  case tab(EmojiTab)
  case choose(id: String)
}
