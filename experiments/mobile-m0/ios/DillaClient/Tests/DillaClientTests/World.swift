import Foundation
import Testing

#if canImport(FoundationNetworking)
  import FoundationNetworking
#endif

@testable import m0_client

/// The accounts swift-world.mjs made, on a host each. Their secrets are read here and never printed.
enum World: String {
  /// For the two suites that sign in.
  case first = "M0_SECRETS"
  case unfinished = "M0_UNFINISHED_SECRETS"
  /// For the suite that talks. Its desktop runs: `peer` asks it.
  case sync = "M0_SYNC_SECRETS"

  static func secret(_ name: String) throws -> String { try first.secret(name) }

  func secret(_ name: String) throws -> String {
    guard let value = try all()[name] as? String else { throw Missing() }
    return value
  }

  func all() throws -> [String: Any] {
    let json = try JSONSerialization.jsonObject(with: Data(contentsOf: file()))
    return json as? [String: Any] ?? [:]
  }

  /// Has the desktop do something (check-b.mjs lists what it can), and answers what it said.
  @discardableResult
  static func peer(_ op: String, _ more: [String: Any] = [:]) async throws -> [String: Any] {
    guard let url = ProcessInfo.processInfo.environment["M0_SYNC_PEER"].flatMap(URL.init) else { throw Missing() }
    var request = URLRequest(url: url, timeoutInterval: 160)
    request.httpMethod = "POST"
    request.httpBody = try JSONSerialization.data(withJSONObject: more.merging(["op": op]) { $1 })
    let (data, _) = try await URLSession.shared.data(for: request)
    let answer = try JSONSerialization.jsonObject(with: data) as? [String: Any] ?? [:]
    let code = answer["code"] as? String ?? ""
    try #require(answer["ok"] as? Bool == true, "the peer: \(op): \(code)")
    return answer
  }

  /// A place for a store of the test's, not made yet. swift-world.mjs deletes it with its own folder at the end: on a Mac
  /// nobody empties the system's folder for temporary files soon.
  static func newFolder() throws -> URL {
    try first.file().deletingLastPathComponent().appendingPathComponent("store-\(UUID().uuidString)")
  }

  private func file() throws -> URL {
    guard let path = ProcessInfo.processInfo.environment[rawValue] else { throw Missing() }
    return URL(fileURLWithPath: path)
  }

  /// There is no world: run the tests through scripts/swift.sh.
  struct Missing: Error {}
}

/// The codes of one account: each counter once, in the whole run.
actor Codes {
  static let first = Codes(.first), unfinished = Codes(.unfinished), sync = Codes(.sync)
  private let world: World
  private var last: UInt64?

  private init(_ world: World) { self.world = world }

  func next() async throws -> String {
    let spent = try last ?? (world.all()["totp_last"] as? NSNumber)?.uint64Value ?? 0
    // A counter lasts 30 seconds, and the next unused one is at most two away.
    let counter = try await eventually(within: .seconds(90), every: .seconds(1)) { Totp.next(after: spent) }
    last = counter
    return try Totp.code(key: Totp.key(base32: world.secret("totp_secret")), counter: counter)
  }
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
