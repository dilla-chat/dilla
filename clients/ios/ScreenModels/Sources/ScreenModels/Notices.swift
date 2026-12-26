/// A short message at the bottom of the screen, for six seconds. Two of the same kind in a row differ in their id.
public struct Toast: Equatable, Identifiable, Sendable {
  public enum Says: Equatable, Sendable, Discreet {
    case didNotWork(code: String)
    case blocked(name: String)
    case noLongerInRoom(String)
    case filesTooLarge
  }

  public let id: String
  public let says: Says

  public init(id: String, says: Says) {
    self.id = id
    self.says = says
  }
}

/// Something happened in another conversation than the one on the screen. It says who and where, never what was written.
public enum NewsLine: Equatable, Sendable, Discreet {
  case direct(person: String)
  case mention(person: String, channel: String, server: String)
}
