import ScreenModels

extension Person {
  public init(_ cast: CastPerson, _ presence: Presence = .online) {
    self.init(id: cast.id, name: cast.name, handle: cast.handle, initials: AvatarRule.initials(of: cast.name), isBot: cast.isBot, presence: presence)
  }
}
