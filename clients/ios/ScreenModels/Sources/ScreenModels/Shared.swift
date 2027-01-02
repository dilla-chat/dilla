// What several screens show. Ids are opaque; times, sizes and names arrive as finished text.

/// A picture that the platform's PictureSource paints.
public struct PictureRef: Equatable, Hashable, Sendable {
  public let id: String
  public init(id: String) { self.id = id }
}

public enum Presence: Equatable, Sendable, CaseIterable { case online, idle, doNotDisturb, offline }

public struct Person: Equatable, Identifiable, Sendable, Discreet {
  public let id: RemoteId
  public let name: String
  public let handle: String
  public let initials: String
  public let picture: PictureRef?
  public let isBot: Bool
  public let presence: Presence

  public init(id: RemoteId, name: String, handle: String, initials: String, picture: PictureRef? = nil, isBot: Bool = false, presence: Presence = .offline) {
    self.id = id
    self.name = name.plain
    self.handle = handle.plain
    self.initials = initials.plain
    self.picture = picture
    self.isBot = isBot
    self.presence = presence
  }
}

/// What a header leads to, beside the way back.
public enum HeaderButton: Equatable, Hashable, Sendable, CaseIterable { case threads, info, call, conversationInfo }

public struct HeaderState: Equatable, Sendable, Discreet {
  public let title: String
  public let isChannel: Bool
  /// Under the title. With a person and without a line it is their handle and how they are.
  public let line: String?
  /// Under the title too, in the place of names: it wraps, and is never cut.
  public let sentence: String?
  /// How many are in the channel.
  public let members: Int?
  public let person: Person?
  public let buttons: [HeaderButton]
  /// A conversation's header (a channel, a DM or a group): round 5's height, title and line.
  public let isConversation: Bool

  public init(
    title: String, isChannel: Bool = false, line: String? = nil, sentence: String? = nil, members: Int? = nil, person: Person? = nil, buttons: [HeaderButton] = [],
    isConversation: Bool = false
  ) {
    self.isConversation = isConversation || isChannel || person != nil
    self.title = title.plain
    self.isChannel = isChannel
    self.line = line?.plain
    self.sentence = sentence?.plain
    self.members = members
    self.person = person
    self.buttons = buttons
  }
}

/// The thin line under the status bar. No line: connected.
public enum ConnectionLine: Equatable, Sendable {
  case offline
  case connecting(node: String)
  case catchingUp
}

/// How loud a banner is: a grey, a yellow or a red edge.
public enum BannerKind: Equatable, Sendable, CaseIterable { case news, warning, error }

/// The banners of a screen are cases of an enum of its own, named by what happened. Each knows how loud it is.
public protocol Banner: Equatable, Sendable {
  var kind: BannerKind { get }
}

/// What a row says about messages not read.
public enum Mark: Equatable, Sendable {
  case none
  case new(Int)
  case mention(Int)
}

/// Where a call is.
public enum CallPlace: Equatable, Sendable, Discreet {
  case room(name: String, server: String)
  /// With one person or a group, by its title.
  case dm(title: String)
}

/// The bar of a running call, above the tabs.
public struct CallBar: Equatable, Sendable {
  public enum State: Equatable, Sendable, CaseIterable { case connected, muted, rejoining }

  public let place: CallPlace
  public let time: String?
  public let state: State

  public init(place: CallPlace, time: String? = nil, state: State) {
    self.place = place
    self.time = time
    self.state = state
  }
}

extension Sequence where Element: Identifiable {
  /// Each id only where it stands first. Rows come from several instances and lists. Whatever a list is given passes through here, and is
  /// counted after it.
  public func eachOnce() -> [Element] {
    var known: Set<Element.ID> = []
    return filter { known.insert($0.id).inserted }
  }
}

/// A row of a list that a finger holds: as it is now, or gone. One that is gone keeps its place and its height, and is empty: nothing to see,
/// to hear or to touch.
public enum Still<Row: Identifiable>: Identifiable {
  case row(Row)
  case gone(Row.ID)

  public var id: Row.ID {
    switch self {
    case .row(let row): row.id
    case .gone(let id): id
    }
  }
  public var row: Row? { if case .row(let row) = self { row } else { nil } }
}
extension Still: Equatable where Row: Equatable {}
extension Still: Sendable where Row: Sendable, Row.ID: Sendable {}

extension Sequence where Element: Identifiable {
  /// Those that a finger found, in the order in which it found them, and as they are now: what was changed meanwhile shows no old words, and what was
  /// removed is `gone`.
  public func still(_ found: [Element.ID]) -> [Still<Element>] {
    let now = Dictionary(map { ($0.id, $0) }) { first, _ in first }
    return found.map { now[$0].map(Still.row) ?? .gone($0) }
  }
}

extension Sequence {
  /// Each only where it stands first, for what is known by one of its values.
  public func eachOnce<Key: Hashable>(by key: KeyPath<Element, Key>) -> [Element] {
    var known: Set<Key> = []
    return filter { known.insert($0[keyPath: key]).inserted }
  }
}

public enum Loadable<Value: Equatable & Sendable>: Equatable, Sendable {
  case loading
  case failed
  case ready(Value)
}

public enum NotifyChoice: Equatable, Sendable, CaseIterable { case all, mentions, nothing }

/// What is known of a person's safety number.
public enum Trust: Equatable, Sendable, CaseIterable { case firstSeen, notCompared, verified, changed }

/// Why something waits until a person has looked at a safety number.
public enum TrustStop: Equatable, Sendable, Discreet {
  case personChanged(name: String)
  case unknownDevice
  case otherIdentity
  case nothingToCompare
  /// A device failed the identity check for another reason, or one the app does not know: there is nothing to compare.
  case leafFailed
}

/// The one sign a person in a voice channel carries, besides speaking and sharing.
public enum VoiceMark: Equatable, Sendable, CaseIterable { case none, muted, deafened, mutedByModerator, idle }

public struct VoicePerson: Equatable, Identifiable, Sendable {
  public let person: Person
  public let you: Bool
  public let speaking: Bool
  public let voice: VoiceMark
  public let sharing: Bool
  public var id: RemoteId { person.id }

  public init(person: Person, you: Bool = false, speaking: Bool = false, voice: VoiceMark = .none, sharing: Bool = false) {
    self.person = person
    self.you = you
    self.speaking = speaking
    self.voice = voice
    self.sharing = sharing
  }
}

/// How far something is, in whole steps.
public struct Progress: Equatable, Sendable {
  public let done: Int
  public let total: Int
  /// Conversations still to join, once all parts are read.
  public let joining: Int

  public init(done: Int, total: Int, joining: Int = 0) {
    self.done = done
    self.total = total
    self.joining = joining
  }
}

/// How a person without a picture is drawn. The rule is the desktop's, so one person looks the same everywhere.
public enum AvatarRule {
  /// The place of the ground among `count` colours: FNV-1a over the code points of `avatar58:<name>`.
  public static func ground(of name: String, among count: Int) -> Int {
    var hash: UInt32 = 0x811c_9dc5
    for scalar in "avatar58:\(name)".unicodeScalars { hash = (hash ^ scalar.value) &* 0x0100_0193 }
    return Int(hash % UInt32(count))
  }

  /// The first letters of the first two words, else the first two characters. A character is a code point, not what looks like one.
  public static func initials(of name: String) -> String {
    let words = name.unicodeScalars.split(whereSeparator: \.properties.isWhitespace)
    let letters: [Unicode.Scalar] = words.count > 1 ? words.prefix(2).compactMap(\.first) : words.first.map { Array($0.prefix(2)) } ?? []
    return String(String.UnicodeScalarView(letters)).uppercased()
  }
}
