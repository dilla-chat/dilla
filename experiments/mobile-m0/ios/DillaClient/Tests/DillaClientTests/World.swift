import Foundation

/// The account swift-world.mjs made. Its secrets are read here and never printed.
enum World {
  static func secret(_ name: String) throws -> String {
    guard let value = try all()[name] as? String else { throw Missing() }
    return value
  }

  static func all() throws -> [String: Any] {
    let json = try JSONSerialization.jsonObject(with: Data(contentsOf: file()))
    return json as? [String: Any] ?? [:]
  }

  /// A place for a store of the test's, not made yet. swift-world.mjs deletes it with its own folder at the end: on a Mac
  /// nobody empties the system's folder for temporary files soon.
  static func newFolder() throws -> URL {
    try file().deletingLastPathComponent().appendingPathComponent("store-\(UUID().uuidString)")
  }

  private static func file() throws -> URL {
    guard let path = ProcessInfo.processInfo.environment["M0_SECRETS"] else { throw Missing() }
    return URL(fileURLWithPath: path)
  }

  /// There is no world: run the tests through scripts/swift.sh.
  struct Missing: Error {}
}

/// Asks for a value again and again until there is one, and not forever.
@discardableResult
func eventually<T>(within limit: Duration, every pause: Duration = .milliseconds(10), _ value: () -> T?) async throws -> T {
  let end = ContinuousClock.now + limit
  while true {
    if let value = value() { return value }
    guard ContinuousClock.now < end else { throw TooLate() }
    try await Task.sleep(for: pause)
  }
}

struct TooLate: Error {}
