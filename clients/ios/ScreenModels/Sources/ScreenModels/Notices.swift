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
