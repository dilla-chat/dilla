/// What nobody but the person may read: an invite, a password, a key, a code. Printed it is only dots, not even how long it is.
/// It is written into no saved state, and has no way to be: it can be neither encoded nor restored.
public struct Secret: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
  public let text: String

  public init(_ text: String) { self.text = text }

  public var isEmpty: Bool { text.isEmpty }
  public var description: String { "•••" }
  public var debugDescription: String { description }
  /// `dump` and a debugger look here.
  public var customMirror: Mirror { Mirror(self, children: []) }
}
