// area: none
// A notification extension's work as a program, one process for each push: `m0-peer rounds` starts it. `--data` is a phone's folder as
// `m0-peer seed-host` leaves it. Nothing here prints a name, an id or a text.
//
//   m0-wake --data <dir> [--deadline <s>]   a PushRecord on stdin, a WakeReport on stdout, and `freeMs` when the lock was held:
//                                           how much longer it would have had to wait
//   m0-wake --data <dir> --kill-session     puts a token there that the server never gave
//   m0-wake --data <dir> --app <ms>         the app: connects, stays so long, and closes. Prints `open`, and then how long both took
import DillaClient
import Foundation
import m0_core_ffi

/// Reads what the seeder wrote. A wake makes no key and removes none.
private struct FileKeys: KeyStore {
  let folder: URL
  func load(_ name: String) throws -> Data? {
    let file = folder.appendingPathComponent(name + ".key")
    return FileManager.default.fileExists(atPath: file.path) ? try Data(contentsOf: file) : nil
  }
  func save(_ name: String, _ value: Data) throws { throw DillaError(code: "E_KEY_FILE") }
  func remove(_ name: String) throws { throw DillaError(code: "E_KEY_FILE") }
}

private struct Phone: Decodable { let server: String }

private func say(_ line: [String: Any]) throws {
  FileHandle.standardOutput.write(try JSONSerialization.data(withJSONObject: line, options: .sortedKeys) + Data("\n".utf8))
}

private func ms(since began: ContinuousClock.Instant) -> Int { Int((ContinuousClock.now - began) / .milliseconds(1)) }

private func run(_ folder: URL, _ rest: [String]) async throws {
  let keys = FileKeys(folder: folder)
  let store = folder.appendingPathComponent("store.db").path
  let phone = try JSONDecoder().decode(Phone.self, from: Data(contentsOf: folder.appendingPathComponent("phone.json")))
  let server = try DillaClient.server(phone.server, allowLoopback: true)
  let client = { @Sendable (role: CoreActor.Role) in
    DillaClient(server: server, data: folder, keys: keys, role: role, allowLoopback: true, socket: { LiveSocket($0) })
  }
  switch rest.first {
  case "--kill-session":
    let core = try CoreActor(path: store, keys: keys, role: .notification)
    let token = String((0..<43).map { _ in "0123456789abcdefghijklmnopqrstuvwxyz".randomElement() ?? "0" })
    try await core.run { try $0.sessionStore(token: token, expires: 4_000_000_000, idleExpires: 4_000_000_000) }
    await core.shut()
  case "--app":
    let app = client(.app)
    let began = ContinuousClock.now
    let connecting = Task { try await app.connect() }
    while (try? await app.isUpToDate()) == nil { try await Task.sleep(for: .milliseconds(5)) }
    try say(["open": true])
    try await Task.sleep(for: .milliseconds(Int(rest.last ?? "") ?? 0))
    let closing = ContinuousClock.now
    await app.disconnect()
    _ = await connecting.result
    try say(["openMs": ms(since: began) - ms(since: closing), "closeMs": ms(since: closing)])
  default:
    let decoder = JSONDecoder()
    decoder.dataDecodingStrategy = .custom {
      let text = try $0.singleValueContainer().decode(String.self)
      let bytes = stride(from: 0, to: text.count, by: 2).compactMap { UInt8(text.dropFirst($0).prefix(2), radix: 16) }
      guard text.count == 2 * bytes.count else { throw DillaError(code: "E_PUSH") }
      return Data(bytes)
    }
    let push = try decoder.decode(PushRecord.self, from: Data((readLine() ?? "").utf8))
    let seconds = rest.first == "--deadline" ? Int(rest.last ?? "") ?? 25 : 25
    let (outcome, report) = await Wake.run(push: push, client: { client(.notification) }, deadline: .seconds(seconds))
    guard var line = try JSONSerialization.jsonObject(with: JSONEncoder().encode(report)) as? [String: Any] else { return }
    if case .generic("E_STORE_LOCKED") = outcome {
      let began = ContinuousClock.now
      while true {
        if let core = try? CoreActor(path: store, keys: keys, role: .notification) {
          await core.shut()
          break
        }
        guard ms(since: began) < 60_000 else { break }
        try await Task.sleep(for: .milliseconds(2))
      }
      line["freeMs"] = ms(since: began)
    }
    try say(line)
  }
}

let arguments = CommandLine.arguments
guard arguments.count >= 3, arguments[1] == "--data" else {
  FileHandle.standardError.write(Data("usage: m0-wake --data <dir> [--deadline <s> | --kill-session | --app <ms>]\n".utf8))
  exit(2)
}
do {
  try await run(URL(fileURLWithPath: arguments[2]), Array(arguments.dropFirst(3)))
} catch {
  FileHandle.standardError.write(Data(((error as? DillaError)?.code ?? "E_OTHER").utf8 + Data("\n".utf8)))
  exit(1)
}
