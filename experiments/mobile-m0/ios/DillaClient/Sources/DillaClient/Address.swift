// area: the gateway and HTTP
import Foundation

/// Where an instance is, under the desktop's rule (dilla-client/src/instances.rs, `canonical_instance`): TLS, or loopback where
/// it is allowed, and nothing in it but the place and the path the instance may live under. One instance has one spelling.
///
/// The rule reads the text as it was given. Foundation turns some of what it refuses into something harmless to look at.
struct Address: Sendable, Equatable {
  /// `scheme://host[:port][/path]`, without a slash at its end.
  let base: String

  init(_ typed: String, allowLoopback: Bool) throws {
    let lower = typed.lowercased()
    guard !typed.isEmpty, typed.utf8.count <= 2048,
      typed.unicodeScalars.allSatisfy({
        !$0.properties.isWhitespace && $0.properties.generalCategory != .control && !"\\?#\u{feff}".unicodeScalars.contains($0)
      }),
      Address.hostIsPlain(typed),
      !["%2f", "%5c", "%00", "%2e"].contains(where: lower.contains),
      let parts = URLComponents(string: typed), let scheme = parts.scheme?.lowercased(), let host = parts.host?.lowercased(),
      !host.isEmpty, !host.hasSuffix("."), parts.user == nil, parts.password == nil
    else { throw DillaError(.address) }
    let local = allowLoopback && ["127.0.0.1", "[::1]", "::1", "localhost"].contains(host)
    guard scheme == "https" || local && scheme == "http" else { throw DillaError(.insecure) }
    var path = parts.percentEncodedPath
    // The desktop resolves `.` and `..`. Nobody types them, so here they are refused.
    guard !path.split(separator: "/").contains(where: { $0 == "." || $0 == ".." }), !(path + "/").hasPrefix("/assets/")
    else { throw DillaError(.address) }
    while path.hasSuffix("/") { path.removeLast() }

    var canonical = URLComponents()
    (canonical.scheme, canonical.host) = (scheme, host)
    canonical.port = parts.port == (scheme == "https" ? 443 : 80) ? nil : parts.port
    canonical.percentEncodedPath = path
    guard let base = canonical.string else { throw DillaError(.address) }
    self.base = base
  }

  /// Whether nothing but ASCII stands where the host does, and nothing encoded. What another name becomes depends on whose rules
  /// are asked: `straße` is `strasse` under old ones, and that is somebody else's server. Until the shared core turns names
  /// into hosts for every client, a person types the `xn--` form.
  private static func hostIsPlain(_ typed: String) -> Bool {
    guard let start = typed.range(of: "://")?.upperBound else { return false }
    return typed[start...].prefix { $0 != "/" }.unicodeScalars.allSatisfy { $0.isASCII && $0 != "%" }
  }

  /// A route of the instance's: `path` starts with a slash.
  func route(_ path: String) throws -> URL {
    guard let url = URL(string: base + path) else { throw DillaError(.address) }
    return url
  }

  /// Where the gateway's socket is opened: with TLS exactly when the instance is asked with TLS, and under its path like all
  /// else, since the socket carries the session token.
  func gateway() throws -> URL {
    guard let url = URL(string: "ws" + base.dropFirst("http".count) + "/gateway") else { throw DillaError(.address) }
    return url
  }
}
