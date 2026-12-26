// Rows that more than one list has: conversations, people, servers.

public enum DmPreview: Equatable, Sendable {
  /// The last message; `by` is nil for the other person of two.
  case message(by: DmAuthor?, text: String)
  case nothingYet
}

public enum DmAuthor: Equatable, Sendable {
  case you
  case person(String)
}

public struct DmRow: Equatable, Identifiable, Sendable {
  public let id: String
  /// Without this person; more than one is a group.
  public let people: [Person]
  public let title: String
  public let preview: DmPreview
  public let time: String
  public let mark: Mark
  public let muted: Bool
  /// How long the call lasts that goes on in it.
  public let callTime: String?

  public init(id: String, people: [Person], title: String, preview: DmPreview, time: String, mark: Mark = .none, muted: Bool = false, callTime: String? = nil) {
    self.id = id
    self.people = people
    self.title = title
    self.preview = preview
    self.time = time
    self.mark = mark
    self.muted = muted
    self.callTime = callTime
  }
}

public struct MemberRow: Equatable, Identifiable, Sendable {
  public let person: Person
  public let you: Bool
  public let isOwner: Bool
  public var id: String { person.id }

  public init(person: Person, you: Bool = false, isOwner: Bool = false) {
    self.person = person
    self.you = you
    self.isOwner = isOwner
  }
}

public struct ServerRow: Equatable, Identifiable, Sendable {
  public let id: String
  public let name: String
  public let initials: String
  public let picture: PictureRef?
  public let mark: Mark
  public let isOpen: Bool

  public init(id: String, name: String, initials: String, picture: PictureRef? = nil, mark: Mark = .none, isOpen: Bool = false) {
    self.id = id
    self.name = name
    self.initials = initials
    self.picture = picture
    self.mark = mark
    self.isOpen = isOpen
  }
}

/// The servers of one account.
public struct InstanceGroup: Equatable, Identifiable, Sendable {
  public let host: String
  public let handle: String
  public let reachable: Bool
  public let lastSeen: String?
  public let servers: [ServerRow]
  public var id: String { "\(handle) \(host)" }

  public init(host: String, handle: String, reachable: Bool = true, lastSeen: String? = nil, servers: [ServerRow]) {
    self.host = host
    self.handle = handle
    self.reachable = reachable
    self.lastSeen = lastSeen
    self.servers = servers
  }
}

/// One group alone is shown without the line that says whose it is.
public struct ServersState: Equatable, Sendable {
  public var groups: [InstanceGroup]
  public init(groups: [InstanceGroup]) { self.groups = groups }
}
