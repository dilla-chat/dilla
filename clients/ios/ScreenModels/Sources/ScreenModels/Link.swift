/// An address that may be drawn as a link and opened: of http or https, or one address of e-mail. There is no other way to one than
/// `of`, and what opens is what is shown; only the https in front may have been left out by whoever wrote it.
///
/// The desktop's `safe_link`: a real host, no name or password in front of it, no letters in it that pass for others, and no sign
/// that nobody sees. The links of a message come parsed from the shared core; this is no parser, only what keeps a phone from ever
/// drawing or opening one that breaks the rule.
public struct Link: Equatable, Hashable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
  public let shown: String
  /// What opens.
  public let address: String
  /// Where it leads, for a line that has no room for all of it.
  public let host: String

  private init(shown: String, address: String, host: String) { (self.shown, self.address, self.host) = (shown, address, host) }

  /// Nil for what may only stand there as a text.
  public static func of(_ written: String) -> Link? {
    let signs = Substring(written).unicodeScalars
    guard !signs.contains(where: { $0.isUnseen || $0 == "\\" }) else { return nil }
    if let rest = signs.after("mailto:") {
      guard let domain = domain(ofMail: rest) else { return nil }
      return Link(shown: written, address: "mailto:\(String(rest))", host: domain)
    }
    let rest = signs.after("https://") ?? signs.after("http://")
    guard let host = host(ofWeb: rest ?? signs, isBare: rest == nil) else { return nil }
    return Link(shown: written, address: rest == nil ? "https://\(written)" : written, host: host)
  }

  /// The same address, shown otherwise: shortened by the engine, or as the words a sender gave it.
  public func shown(as words: String) -> Link { Link(shown: words, address: address, host: host) }

  public var description: String { "Link(\(shown.count))" }
  public var debugDescription: String { description }

  private static func domain(ofMail rest: Substring.UnicodeScalarView) -> String? {
    let sides = rest.split(separator: "@", omittingEmptySubsequences: false)
    guard sides.count == 2, let first = sides[1].first, let last = sides[1].last, !sides[0].isEmpty else { return nil }
    // No "%": a mail app decodes it, and "a%2Cb@host" would open with a second address that nobody was shown.
    let isLocal = sides[0].allSatisfy { $0.isLetterOrDigit || "._+-".unicodeScalars.contains($0) }
    return isLocal && first.isLetterOrDigit && last.isLetterOrDigit && sides[1].allSatisfy(\.isOfHost) ? String(sides[1]) : nil
  }

  /// `isBare`: nobody wrote a scheme, so the host has to look like one.
  private static func host(ofWeb rest: Substring.UnicodeScalarView, isBare: Bool) -> String? {
    let host: Substring.UnicodeScalarView
    if rest.first == "[" {
      guard !isBare, let end = rest.firstIndex(of: "]") else { return nil }
      let inside = rest[..<end].dropFirst()
      guard !inside.isEmpty, inside.allSatisfy({ $0.isHexDigit || $0 == ":" || $0 == "." }) else { return nil }
      host = rest[...end]
    } else {
      host = rest.prefix(while: \.isOfHost)
      guard let first = host.first, first.isLetterOrDigit else { return nil }
      if isBare { guard host.contains("."), host.contains(where: { $0.isLetterOrDigit && !$0.isDigit }) else { return nil } }
    }
    var after = rest[host.endIndex...]
    if after.first == ":" {
      let port = after.dropFirst().prefix(while: \.isDigit)
      guard !port.isEmpty else { return nil }
      after = after[port.endIndex...]
    }
    guard let next = after.first else { return String(host) }
    return "/?#".unicodeScalars.contains(next) ? String(host) : nil
  }
}

// Written out, and no case ignored by an engine: some take U+017F for an s then, and U+212A for a k.
extension Unicode.Scalar {
  var isDigit: Bool { ("0"..."9").contains(self) }
  var isLetterOrDigit: Bool { isDigit || ("a"..."z").contains(self) || ("A"..."Z").contains(self) }
  var isHexDigit: Bool { isDigit || ("a"..."f").contains(self) || ("A"..."F").contains(self) }
  fileprivate var isOfHost: Bool { isLetterOrDigit || self == "." || self == "-" }
}

extension Substring.UnicodeScalarView {
  /// The rest behind a scheme, which may be in capitals too.
  fileprivate func after(_ scheme: String) -> Self? {
    let small = scheme.unicodeScalars
    let isSame = count >= small.count && zip(self, small).allSatisfy { sign, other in sign == other || (("A"..."Z").contains(sign) && sign.value + 32 == other.value) }
    return isSame ? dropFirst(small.count) : nil
  }
}
