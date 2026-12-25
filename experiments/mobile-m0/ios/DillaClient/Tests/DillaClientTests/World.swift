import Foundation

/// The account swift-world.mjs made. Its secrets are read here and never printed.
enum World {
  static func secret(_ name: String) throws -> String {
    guard let value = try all()[name] as? String else { throw Missing() }
    return value
  }

  static func all() throws -> [String: Any] {
    guard let file = ProcessInfo.processInfo.environment["M0_SECRETS"] else { throw Missing() }
    let json = try JSONSerialization.jsonObject(with: Data(contentsOf: URL(fileURLWithPath: file)))
    return json as? [String: Any] ?? [:]
  }

  /// There is no world: run the tests through scripts/swift.sh.
  struct Missing: Error {}
}
