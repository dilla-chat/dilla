// Rows that more than one list has: conversations, people, servers.

/// The last message, by who wrote it.
public enum DmPreview: Equatable, Sendable, Discreet {
  /// From the other person of two.
  case fromThem(Excerpt)
  case fromYou(Excerpt)
  /// In a group.
  case fromMember(name: String, Excerpt)
  case noMessages
}

public struct DmRow: Equatable, Identifiable, Sendable, Discreet {
  public let id: RemoteId
  /// Without this person; more than one is a group.
  public let people: [Person]
  public let title: String
  public let preview: DmPreview
  public let time: String
  public let mark: Mark
  public let muted: Bool
  /// How long the call lasts that goes on in it.
  public let callTime: String?

  public init(id: RemoteId, people: [Person], title: String, preview: DmPreview, time: String, mark: Mark = .none, muted: Bool = false, callTime: String? = nil) {
    self.id = id
    self.people = people
    self.title = title.plain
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
  public var id: RemoteId { person.id }

  public init(person: Person, you: Bool = false, isOwner: Bool = false) {
    self.person = person
    self.you = you
    self.isOwner = isOwner
  }
}

/// Who is there, once it is known.
public struct ServerCount: Equatable, Sendable {
  public let online: Int
  public let inVoice: Int

  public init(online: Int, inVoice: Int) {
    self.online = online
    self.inVoice = inVoice
  }
}

public struct ServerRow: Equatable, Identifiable, Sendable, Discreet {
  public let id: RemoteId
  public let name: String
  public let initials: String
  public let picture: PictureRef?
  public let count: ServerCount?
  public let mark: Mark
  public let isOpen: Bool
  public let muted: Bool

  public init(id: RemoteId, name: String, initials: String, picture: PictureRef? = nil, count: ServerCount? = nil, mark: Mark = .none, isOpen: Bool = false, muted: Bool = false) {
    self.id = id
    self.name = name.plain
    self.initials = initials.plain
    self.picture = picture
    self.count = count
    self.mark = mark
    self.isOpen = isOpen
    self.muted = muted
  }
}

/// The servers of one account.
public struct InstanceGroup: Equatable, Identifiable, Sendable, Discreet {
  public let instance: Host
  public let handle: String
  public let reachable: Bool
  /// When this phone was last connected to an instance that is not reachable now. Nobody may know, as where it never answered.
  public let lastSeen: String?
  public let servers: [ServerRow]
  public var id: Host { instance }

  public init(instance: Host, handle: String, reachable: Bool = true, lastSeen: String? = nil, servers: [ServerRow]) {
    self.instance = instance
    self.handle = handle.plain
    self.reachable = reachable
    self.lastSeen = lastSeen?.plain
    self.servers = servers
  }
}

/// One group alone is shown without the line that says whose it is.
public struct ServersState: Equatable, Sendable {
  public var groups: [InstanceGroup]
  public init(groups: [InstanceGroup]) { self.groups = groups }
}
