import ScreenModels

extension Person {
  public init(_ cast: CastPerson, _ presence: Presence = .online) {
    self.init(id: idOf(cast.id), name: cast.name, handle: cast.handle, initials: AvatarRule.initials(of: cast.name), isBot: cast.isBot, presence: presence)
  }
}

/// What an instance of the cast's calls something. Most of what is shown is of the first.
public func idOf(_ id: String, at host: String = Cast.midgard.host) -> RemoteId {
  guard let instance = Host.of(host) else { preconditionFailure("no host") }
  return RemoteId(instance, id)
}

extension CastServer {
  public var at: RemoteId { idOf(id, at: host) }
}
