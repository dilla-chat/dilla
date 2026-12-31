// A message, what hangs on it, and the field in which the next one is written.

/// A piece of a message's text. People and channels lead by their id, never by the name: two can be called the same.
public enum Span: Equatable, Sendable, Discreet {
  case plain(String)
  case mention(id: RemoteId, name: String, you: Bool)
  case channelLink(id: RemoteId, name: String)
  case link(Link)
  /// Hidden until it is touched.
  case spoiler(String)
  case code(String)
  /// One of the server's own.
  case emoji(PictureRef, name: String)
  /// Words in the sender's markdown style: strong, slanted, struck, or the quiet ink of a named link's host.
  case styled(String, SpanStyle)

  fileprivate var words: String {
    switch self {
    case .plain(let text), .spoiler(let text), .code(let text), .styled(let text, _): text
    case .mention(_, let name, _): "@\(name)"
    case .channelLink(_, let name): "#\(name)"
    case .link(let link): link.shown
    case .emoji(_, let name): ":\(name):"
    }
  }
}

/// How the sender's markdown sets a piece of a text.
public struct SpanStyle: OptionSet, Equatable, Hashable, Sendable {
  public let rawValue: Int
  public init(rawValue: Int) { self.rawValue = rawValue }
  public static let strong = SpanStyle(rawValue: 1)
  public static let em = SpanStyle(rawValue: 2)
  public static let strike = SpanStyle(rawValue: 4)
  /// The third ink: " (host)" after a link with words of its own.
  public static let muted = SpanStyle(rawValue: 8)
}

/// How a message's text is laid out, by the sender's markdown. Each block is a range of the body's spans, so what is read and pressed
/// stays the spans' (`MessageBody.spans`); what lies between two blocks (a line break) belongs to none.
public enum MessageBlock: Equatable, Sendable {
  case text(Range<Int>)
  case quote(Range<Int>)
  /// 1 to 3.
  case heading(level: Int, Range<Int>)
  /// A fenced block: the span at `at` is its code, whole. `language` as the sender typed it.
  case code(at: Int, language: String?)
  case list(ordered: Bool, start: Int, items: [ListItem])
  case table(head: [Range<Int>], rows: [[Range<Int>]])

  public struct ListItem: Equatable, Sendable {
    public let spans: Range<Int>
    /// One level, as the desktop has it.
    public let nested: NestedList?
    public init(_ spans: Range<Int>, nested: NestedList? = nil) { (self.spans, self.nested) = (spans, nested) }
  }

  public struct NestedList: Equatable, Sendable {
    public let ordered: Bool
    public let start: Int
    public let items: [Range<Int>]
    public init(ordered: Bool, start: Int, items: [Range<Int>]) { (self.ordered, self.start, self.items) = (ordered, start, items) }
  }
}

public enum MessageBody: Equatable, Sendable {
  case text([Span])
  case deleted
  /// Removed, and this device could not check who removed it.
  case removedUnchecked
  /// This device has no key for it.
  case unreadable
  /// From somebody who is blocked. The text is there once a person asked to see it.
  case blocked(shown: [Span]?)

  /// From somebody who is blocked, and not shown: nothing of it is copied.
  public var isBlockedAndShut: Bool { self == .blocked(shown: nil) }

  public var spans: [Span]? {
    switch self {
    case .text(let spans), .blocked(.some(let spans)): spans
    case .deleted, .removedUnchecked, .unreadable, .blocked(.none): nil
    }
  }

  /// `opened`: once a person has opened all that is hidden in it, it stands in the excerpt as well. `holds`: what the message has besides a text,
  /// named where it has none. Nil for what has nothing to show. The whole message is needed: of one that was cut nobody can say what was
  /// hidden in it.
  public func excerpt(opened: Opened = Opened(), holds: Enclosed? = nil) -> Excerpt? {
    guard let spans else { return if case .blocked = self { Excerpt(.blocked) } else { nil } }
    let isHidden = spans.enumerated().contains { at, span in if case .spoiler = span { !opened.hidden.contains(at) } else { false } }
    if isHidden { return Excerpt(.hidden) }
    let words = spans.map(\.words).joined().plain
    return words.allSatisfy(\.isWhitespace) ? holds.map { Excerpt(.holds($0)) } : Excerpt(.text(words))
  }
}

/// A line of a message for another place, such as a quote or a row of a list. What is hidden there, or was written by a blocked
/// person, is not in it: so it can be neither drawn nor said there. Only `MessageBody.excerpt` makes one.
public struct Excerpt: Equatable, Sendable {
  public enum Kind: Equatable, Sendable, Discreet {
    case text(String)
    /// Something in it is hidden, so nothing of it stands here.
    case hidden
    case blocked
    case holds(Enclosed)
  }

  public let kind: Kind

  init(_ kind: Kind) { self.kind = kind }

  /// Nothing of it can stand in another place: hidden, or a message this phone cannot read.
  public static let hidden = Excerpt(.hidden)
}

/// What a message without a text has. Pictures and other files together are files.
public enum Enclosed: Equatable, Sendable {
  case pictures(Int)
  case gif
  case files(Int)
  case poll
  /// What a newer Dilla sends and this one cannot name.
  case other
}

/// What a message answers, or what is about to be answered.
public enum ReplyLine: Equatable, Sendable, Discreet {
  /// `mine`: it quotes this person's own message, which the quote names "You"; a reader still hears the author's name.
  case to(author: String, Excerpt, mine: Bool = false)
  case deleted
  /// This device does not have it, which says nothing of whether it is still there.
  case missing
}

public enum MessageMark: Equatable, Hashable, Sendable, Discreet {
  case sending
  /// Written without a connection. It goes out by itself.
  case waitingForConnection
  case notSent
  case edited
  case pinned
  /// It was sent before this person came, and somebody shared it.
  case shared(by: String)
  /// Restored from the own backup. It is not drawn, and a reader hears it.
  case fromArchive
}

/// What hangs on a message, or in the tray above the field. A size is finished short text.
public enum FileCard: Equatable, Identifiable, Sendable, Discreet {
  case picture(id: String, PictureRef, PictureState)
  /// `about`: its size, or how long it plays and its size.
  case file(id: String, name: String, about: String, FileState)
  /// On its way out. `picture` is its preview, nil for what has none (yet). `details`: what it may still tell of where it was taken.
  case upload(id: String, name: String, picture: PictureRef?, UploadStep, details: HiddenDetails)

  public var id: String {
    switch self {
    case .picture(let id, _, _), .file(let id, _, _, _), .upload(let id, _, _, _, _): id
    }
  }
}

public enum PictureState: Equatable, Sendable {
  case ready
  case loading
  /// Large, and on mobile data: it comes when it is asked for.
  case waits(size: String)
  /// The phone had no room to keep it.
  case notSaved
}

/// Where a photo or a video was taken, and what else is hidden in it. By the file's kind, not by whether it has a preview. No default: a
/// tray that does not know says nothing.
public enum HiddenDetails: Equatable, Sendable, CaseIterable {
  case notAPhotoOrVideo
  case notKnownYet
  case kept
  case removed

  /// "The place it was taken … removed" is said only where it is true of every photo and video that will be sent, and there is one.
  /// One that is too large is not sent, and carries nothing out.
  public static func areRemoved(from files: [FileCard]) -> Bool {
    let sent = files.compactMap { if case .upload(_, _, _, let step, let details) = $0, details != .notAPhotoOrVideo, !step.isTooLarge { details } else { nil } }
    return !sent.isEmpty && sent.allSatisfy { $0 == .removed }
  }
}

public enum FileState: Equatable, Sendable, CaseIterable { case ready, cannotPlay, tooLarge, gone }

public enum UploadStep: Equatable, Sendable {
  /// From the phone, and then what must not go with it is taken out.
  case reading
  case preparing
  case uploading(Progress)
  case paused
  case waiting
  case failed(code: String)
  /// It never goes. `over`: the instance whose own limit it is over; nil for the limit of Dilla.
  case tooLarge(over: Host? = nil)
  case ready(size: String)

  /// Whether it only needs time.
  public var isOnItsWay: Bool {
    switch self {
    case .reading, .preparing, .uploading, .paused, .waiting: true
    case .failed, .tooLarge, .ready: false
    }
  }

  public var isTooLarge: Bool { if case .tooLarge = self { true } else { false } }
}

/// What a file shows that did not go to `instance`, by the code of the engine or of the instance. One that is too large is not tried again.
public func uploadFailed(code: String, instance: Host) -> UploadStep {
  switch code {
  case "E_ATTACHMENT_TOO_LARGE": .tooLarge()
  case "E_TOO_LARGE": .tooLarge(over: instance)
  default: .failed(code: code)
  }
}

/// What a page tells about itself. Where it is comes from the link, not from the page.
public struct LinkPreview: Equatable, Sendable, Discreet {
  public let link: Link
  public let title: String
  public let text: String?
  public let picture: PictureRef?

  public init(link: Link, title: String, text: String? = nil, picture: PictureRef? = nil) {
    self.link = link
    self.title = title.plain
    self.text = text?.plain
    self.picture = picture
  }
}

/// `name` is what a screen reader says, in small letters.
public enum Emoji: Equatable, Hashable, Sendable, Discreet {
  case sign(String, name: String)
  /// One of the server's own.
  case own(PictureRef, name: String)

  public var name: String {
    switch self {
    case .sign(_, let name), .own(_, let name): name.plain
    }
  }
}

public struct Reaction: Equatable, Sendable {
  public let emoji: Emoji
  public let count: Int
  public let yours: Bool

  public init(_ emoji: Emoji, count: Int, yours: Bool = false) {
    self.emoji = emoji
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

/// What a person may do with a message. `react` is there where reactions are allowed: then a chip can be tapped, and the sheet begins
/// with a row of emoji.
public enum MessageActionKind: Equatable, Hashable, Sendable, CaseIterable {
  case react, reply, replyInThread, copyText, markUnread, pin, edit, retry, discard, delete, report, block
}

/// What a person has opened in a message. `hidden`: the hidden texts, by their place among the spans. `reactions`: all of them, where
/// not all have room.
public struct Opened: Equatable, Sendable {
  public var hidden: Set<Int>
  public var blocked: Bool
  public var reactions: Bool

  public init(hidden: Set<Int> = [], blocked: Bool = false, reactions: Bool = false) {
    self.hidden = hidden
    self.blocked = blocked
    self.reactions = reactions
  }
}

/// What a person has opened in the messages of a conversation, by the id of the message. The conversation holds it and not the row,
/// which goes when it scrolls away: what was opened stays open under a thread or a sheet and further up, and is hidden again once
/// they have left.
public struct OpenedParts: Equatable, Sendable {
  private var parts: [String: Opened] = [:]

  public init(_ parts: [String: Opened] = [:]) { self.parts = parts }

  public subscript(message: String) -> Opened { parts[message] ?? Opened() }

  public mutating func take(_ action: MessageAction, of message: String) {
    switch action {
    case .showHidden(let at): parts[message, default: Opened()].hidden.insert(at)
    case .showBlocked: parts[message, default: Opened()].blocked = true
    case .showReactions: parts[message, default: Opened()].reactions = true
    default: break
    }
  }

  /// As `take(_:of:)`, and a hidden text opens with every other place of its secret.
  public mutating func take(_ action: MessageAction, of message: MessageRow) {
    guard case .showHidden(let at) = action else { return take(action, of: message.id) }
    parts[message.id, default: Opened()].hidden.formUnion(message.secrets.first { $0.contains(at) } ?? [at])
  }

  /// Another text has other places in it, so what was hidden there is hidden again; and a blocked author's words, which the person
  /// chose to see, are not the new ones. All of the reactions stay open: they are not the words.
  public mutating func edited(_ message: String) {
    parts[message]?.hidden = []
    parts[message]?.blocked = false
  }
}

public struct MessageRow: Equatable, Identifiable, Sendable {
  public let id: String
  public let author: Person
  public let own: Bool
  public let time: String
  /// The next ones of the same person follow without a name and a time. A screen reader hears these with each.
  public let startsGroup: Bool
  /// What it says. A blocked author's words stand here once the person asked to see them (`blockedWords`).
  public var body: MessageBody
  /// The words of a blocked author, kept beside the body until the person asks to see them; still with no name.
  public let blockedWords: [Span]?
  /// The words it has, shown or not: what an edit changes.
  public var words: MessageBody { blockedWords.map { .text($0) } ?? body }
  public let replyTo: ReplyLine?
  public let files: [FileCard]
  public let preview: LinkPreview?
  public let reactions: [Reaction]
  public let thread: ThreadChip?
  public let marks: Set<MessageMark>
  /// What this person may do with it, in the order in which the sheet lists it.
  public let actions: [MessageActionKind]
  /// The conversation holds it: see `OpenedParts`.
  public var opened: Opened
  /// How its text is laid out. None: all of it is one block of text.
  public let blocks: [MessageBlock]
  /// The hidden texts that are one secret, by their places among the spans: opening one of them opens all of it. A secret of one
  /// place is not listed.
  public let secrets: [[Int]]
  /// Who shared the run that it ends: "Shared by {name}" stands under it.
  public let sharedBelow: String?

  public init(
    id: String, author: Person, own: Bool = false, time: String, startsGroup: Bool = true, body: MessageBody, replyTo: ReplyLine? = nil, files: [FileCard] = [],
    preview: LinkPreview? = nil, reactions: [Reaction] = [], thread: ThreadChip? = nil, marks: Set<MessageMark> = [], actions: [MessageActionKind] = [], opened: Opened = Opened(),
    sharedBelow: String? = nil, blocks: [MessageBlock] = [], secrets: [[Int]] = [], blockedWords: [Span]? = nil
  ) {
    (self.blocks, self.sharedBelow, self.secrets, self.blockedWords) = (blocks, sharedBelow, secrets, blockedWords)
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
    self.opened = opened
  }
}

extension MessageRow {
  /// What stands for it where it has no text; nil where it is gone or cannot be read.
  public var holds: Enclosed? {
    if body == .deleted || body == .removedUnchecked || body == .unreadable { return nil }
    if files.isEmpty { return .other }
    return files.allSatisfy { if case .picture = $0 { true } else { false } } ? .pictures(files.count) : .files(files.count)
  }
  /// Its line for another place, with what a person has opened in it.
  public var excerpt: Excerpt? { body.excerpt(opened: opened, holds: holds) }
  /// Of a newer Dilla: there is something, and nothing of it can be drawn.
  public var isUnknown: Bool { files.isEmpty && preview == nil && body.spans?.allSatisfy { $0.words.allSatisfy(\.isWhitespace) } == true }
  public var isOnItsWay: Bool { !marks.isDisjoint(with: [.sending, .waitingForConnection, .notSent]) }
}

public enum MessageAction: Equatable, Hashable, Sendable {
  /// One of the message's own list, from its sheet, a swipe or a screen reader.
  case act(MessageActionKind)
  /// The sheet with that list.
  case openActions
  /// Adds this person's reaction or takes it away.
  case react(Emoji)
  case moreEmoji
  /// The sheet with everybody, at one emoji or at the first.
  case whoReacted(Emoji?)
  case openThread
  /// The message that this one answers.
  case openOriginal
  case openPicture(file: String)
  case loadPicture(file: String)
  case saveFile(id: String)
  case retryFile(id: String)
  case removeFile(id: String)
  /// The page that the preview is of.
  case openPreview
  case openLink(Link)
  case openChannel(id: RemoteId)
  case openPerson(id: RemoteId)
  /// The hidden text at this place among the spans.
  case showHidden(at: Int)
  /// The code of the block at this place among the spans, whole, to the clipboard.
  case copyCode(at: Int)
  case showBlocked
  /// All of the reactions.
  case showReactions
}

// MARK: The field

/// Where the field writes to.
public enum FieldPlace: Equatable, Sendable, Discreet {
  case channel(String)
  /// A person or a group, by its title.
  case dm(String)
  case room(String)
  case thread
}

/// What a typed @, # or : may mean. `typed`: what stands in the field once it is picked, from the sign to the space behind it.
public enum Suggestion: Equatable, Sendable, Discreet {
  case someone(Person)
  case everyone
  /// `about`: where it stands among the others, if there are two of the name.
  case channel(id: RemoteId, name: String, about: String? = nil)
  /// Two of a server can have the same name; then the view-model says what to type for each.
  case ofEmoji(Emoji, typed: String? = nil)

  public var typed: String {
    switch self {
    case .someone(let person): "@\(person.handle) "
    case .everyone: "@everyone "
    case .channel(_, let name, _): "#\(name) "
    case .ofEmoji(let emoji, let typed):
      typed ?? {
        if case .sign(let sign, _) = emoji { "\(sign) " } else { ":\(emoji.name): " }
      }()
    }
  }
}

/// A message of one's own is changed in the field.
public enum Editing: Equatable, Sendable, Discreet {
  case open
  /// The change is on its way, and its text stays where it is until it has arrived.
  case saving
  /// It did not arrive. The text is still there, to send it again.
  case failed(code: String)
}

/// A draft that was read late, or a message that could not be sent. `number`: higher than of all before it in this conversation.
public struct Returned: Equatable, Sendable, Discreet {
  public let number: Int
  public let text: String
  public init(_ number: Int, _ text: String) { (self.number, self.text) = (number, text) }
}

/// All that stands in the field. `cursor`: how many characters stand before it, each counted once however many units the phone needs for it
/// (code points); nil while a piece of the text is marked. `writing`: of which text, see `OpenField`. `returned`: the highest number among the
/// words given back that are in it.
public struct Written: Equatable, Sendable, Discreet {
  public let text: String
  public let cursor: Int?
  public let writing: Int
  public let returned: Int
  public init(_ text: String, cursor: Int?, writing: Int = 0, returned: Int = 0) { (self.text, self.cursor, self.writing, self.returned) = (text, cursor, writing, returned) }
}

public struct OpenField: Equatable, Sendable, Discreet {
  /// What the field begins with. From then on the field knows its own words, and the view-model never writes over them: it follows `Written`.
  public var text: String
  public var place: FieldPlace
  public var reply: ReplyLine?
  public var editing: Editing?
  public var files: [FileCard]
  public var suggestions: [Suggestion]
  /// How many letters are left, once it is worth saying. Under zero: that many too many.
  public var left: Int?
  /// Slow mode: how long until the next message may go. One may write on meanwhile.
  public var slowFor: String?
  /// The page of a link is on its way.
  public var fetchesPreview: Bool
  /// Which text it is. With another number another text begins, such as a message that is changed, or the draft after that.
  public var writing: Int
  /// Words that the view-model gives back. The field puts them before its own, once, and says so.
  public var returned: [Returned]
  /// More were picked than a message takes, and those did not come along. `mostFiles`: how many it takes, from the engine.
  public var filesAreFull: Bool
  public var mostFiles: Int?

  public init(
    text: String = "", place: FieldPlace, reply: ReplyLine? = nil, editing: Editing? = nil, files: [FileCard] = [], suggestions: [Suggestion] = [], left: Int? = nil, slowFor: String? = nil,
    fetchesPreview: Bool = false, writing: Int = 0, returned: [Returned] = [], filesAreFull: Bool = false, mostFiles: Int? = nil
  ) {
    self.text = text
    self.place = place
    self.reply = reply
    self.editing = editing
    self.files = files
    self.suggestions = suggestions
    self.left = left
    self.slowFor = slowFor
    self.fetchesPreview = fetchesPreview
    self.writing = writing
    self.returned = returned
    self.filesAreFull = filesAreFull
    self.mostFiles = mostFiles
  }

  /// What is said of slow mode: a change of an old message does not wait.
  public var waitsFor: String? { editing == nil ? slowFor : nil }
  /// Slow mode holds back what would be sent now.
  public var waits: Bool { waitsFor != nil }

  /// Whether there is something to send, and nothing in its way. Two quick taps on "Send" give two of them, the second before the
  /// field could show that the first was taken: a view-model sends nothing while this is false.
  public var canSend: Bool {
    let isReady = files.allSatisfy { if case .upload(_, _, _, let step, _) = $0, case .ready = step { true } else if case .upload = $0 { false } else { true } }
    return isReady && (left ?? 0) >= 0 && !waits && editing != .saving && !(files.isEmpty && text.allSatisfy(\.isWhitespace))
  }
}

/// Why nothing can be written here now.
public enum FieldClosed: Equatable, Sendable, Discreet {
  case onlySomeMayPost(channel: String)
  case mayNotWrite(channel: String)
  case timedOut(until: String)
  case safety(TrustStop)
  case waitsForUpdate
  /// No server is left in which both are, or the account is gone.
  case hasLeft(name: String)
  /// This phone waits to be let back into the conversation.
  case waitsToBeLetIn
}

public enum FieldState: Equatable, Sendable {
  case open(OpenField)
  case closed(FieldClosed)
}

public enum FieldAction: Equatable, Sendable, Discreet {
  /// Something was typed, or only the cursor went elsewhere.
  case edit(Written)
  /// To be sent, or to be the changed message. The field of a new message is empty from that moment, and what is typed next is the next
  /// message. What cannot be sent after all is given back.
  case send(Written)
  case attach
  /// Away with the reply or the edit above the field. `writing`: which text the field had.
  case cancel(writing: Int)
  /// The field has put it in already, `at` so many characters (code points) from the beginning.
  case pick(Suggestion, at: Int, Written)
  case removeFile(id: String)
  case retryFile(id: String)
  case removePreview
}

// MARK: Emoji

public enum EmojiTab: Equatable, Hashable, Sendable, CaseIterable { case recent, server, all }

/// `title` is nil where the tab says it already.
public struct EmojiGroup: Equatable, Sendable {
  public var title: EmojiTab?
  public var emoji: [Emoji]

  public init(title: EmojiTab? = nil, emoji: [Emoji]) {
    self.title = title
    self.emoji = emoji
  }
}

public struct EmojiState: Equatable, Sendable, Discreet {
  public var query: String
  public var tab: EmojiTab
  /// Without one there is no tab for its own.
  public var server: String?
  /// What is shown: of the tab, or found by the query.
  public var groups: [EmojiGroup]

  public init(query: String = "", tab: EmojiTab, server: String?, groups: [EmojiGroup]) {
    self.query = query
    self.tab = tab
    self.server = server?.plain
    self.groups = groups
  }
}

public enum EmojiAction: Equatable, Sendable, Discreet {
  case search(String)
  case tab(EmojiTab)
  case choose(Emoji)
}
