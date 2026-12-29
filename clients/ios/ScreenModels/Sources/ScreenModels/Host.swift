/// The name of an instance, as it may be shown before anything is sent there. There is no other way to one than `of`.
///
/// Only ASCII: the shared core gives a name with other letters in the form that the network uses ("xn--pple-43d.com"), and so it is
/// shown. Nobody can then take one instance for another that only looks the same.
public struct Host: Equatable, Hashable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
  /// All of it, with the port if it has one.
  public let shown: String
  /// Without the port, as the instance calls itself.
  public let name: String

  private init(shown: String, name: String) { (self.shown, self.name) = (shown, name) }

  /// Nil for what is no name of a host: with a sign that does not belong there, a part that is empty or begins or ends with a
  /// hyphen, or a port that does not exist.
  public static func of(_ written: String) -> Host? {
    let signs = Substring(written).unicodeScalars
    let end: Substring.UnicodeScalarView.Index
    if signs.first == "[" {
      guard let close = signs.firstIndex(of: "]") else { return nil }
      let inside = signs[..<close].dropFirst()
      guard !inside.isEmpty, inside.allSatisfy({ $0.isHexDigit || $0 == ":" || $0 == "." }) else { return nil }
      end = signs.index(after: close)
    } else {
      end = signs.firstIndex(of: ":") ?? signs.endIndex
      let parts = signs[..<end].split(separator: ".", omittingEmptySubsequences: false)
      let isName = parts.allSatisfy { part in
        guard let first = part.first, let last = part.last else { return false }
        return first.isLetterOrDigit && last.isLetterOrDigit && part.allSatisfy { $0.isLetterOrDigit || $0 == "-" }
      }
      guard isName else { return nil }
    }
    let rest = signs[end...]
    if let colon = rest.first {
      let port = rest.dropFirst()
      guard colon == ":", port.allSatisfy(\.isDigit), let number = Int(String(port)), (1...65535).contains(number) else { return nil }
    }
    return Host(shown: written, name: String(signs[..<end]))
  }

  public var description: String { "Host(\(shown.count))" }
  public var debugDescription: String { description }
}

/// What an instance calls something of its own: a server, a channel, a person or a conversation. Each instance picks its ids itself, and
/// one can pick those of another on purpose, so an id alone names nothing.
public struct RemoteId: Equatable, Hashable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
  public let instance: Host
  public let id: String

  public init(_ instance: Host, _ id: String) { (self.instance, self.id) = (instance, id) }

  /// What a list keeps of a row. No host has a space in it.
  public var key: String { "\(instance.shown) \(id)" }

  public var description: String { "RemoteId(\(id), \(instance.shown.count))" }
  public var debugDescription: String { description }
}
