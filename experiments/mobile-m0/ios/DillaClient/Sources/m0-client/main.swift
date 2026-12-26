// area: none
// The client under test on a computer: scripts/check-b.mjs says what it reads and answers.
import DillaClient
import Foundation

/// A failure of this program's own, as a code.
struct Failure: Error { let code: String }

private struct Secrets: Decodable {
  let server, username, password, recovery_key, totp_secret: String
  let totp_last: UInt64
}

/// Keys in a file of the client's own folder: a computer without a Keychain, and an account that lives for one check.
private struct FileKeys: KeyStore {
  let folder: URL
  private func file(_ name: String) -> URL { folder.appendingPathComponent(name + ".key") }

  func load(_ name: String) throws -> Data? {
    FileManager.default.fileExists(atPath: file(name).path) ? try Data(contentsOf: file(name)) : nil
  }

  func save(_ name: String, _ value: Data) throws {
    guard FileManager.default.createFile(atPath: file(name).path, contents: value, attributes: [.posixPermissions: 0o600]) else {
      throw Failure(code: "E_KEY_FILE")
    }
  }

  func remove(_ name: String) throws {
    if FileManager.default.fileExists(atPath: file(name).path) { try FileManager.default.removeItem(at: file(name)) }
  }
}

private actor Program {
  private let client: DillaClient
  private let secrets: Secrets

  init(secrets file: String, data: String) throws {
    secrets = try JSONDecoder().decode(Secrets.self, from: Data(contentsOf: URL(fileURLWithPath: file)))
    let folder = URL(fileURLWithPath: data)
    client = try DillaClient(
      server: DillaClient.server(secrets.server, allowLoopback: true), data: folder, keys: FileKeys(folder: folder), allowLoopback: true,
      socket: { LiveSocket($0) })
  }

  func run(_ op: String, _ line: [String: Any]) async throws -> [String: Any] {
    switch op {
    case "sign_in":
      let key = try Totp.key(base32: secrets.totp_secret)
      var counter = Totp.next(after: secrets.totp_last)
      while counter == nil {
        try await Task.sleep(for: .seconds(1))
        counter = Totp.next(after: secrets.totp_last)
      }
      try await client.signIn(
        user: secrets.username, password: secrets.password, code: Totp.code(key: key, counter: counter ?? 0), recoveryKey: secrets.recovery_key)
      try await client.connect()
      while try await !client.isUpToDate() { try await Task.sleep(for: .milliseconds(100)) }
      return [:]
    case "servers":
      let servers = try await client.servers()
      return ["servers": servers.count, "channels": servers.map(\.channels.count).reduce(0, +)]
    case "send":
      guard let count = line["n"] as? Int, count > 0 else { throw Failure(code: "E_BAD_LINE") }
      let channel = try await client.servers().first?.channels.first?.id
      guard let channel else { throw Failure(code: "E_NO_CHANNEL") }
      for i in 1...count { try await client.send("test message \(i)", to: channel) }
      return [:]
    case "offline":
      await client.disconnect()
      return [:]
    case "online":
      try await client.connect()
      return [:]
    case "ledger":
      guard let channel = try await client.storedChannels().first else { return ["entries": []] }
      return ["entries": try await shownLedger(client, channel).map { [$0.seq, $0.hash, $0.state] as [Any] }]
    default: throw Failure(code: "E_BAD_LINE")
    }
  }
}

private func code(_ error: any Error) -> String {
  (error as? DillaError)?.code ?? (error as? Failure)?.code ?? "E_OTHER"
}

let arguments = CommandLine.arguments
guard arguments.count == 5, arguments[1] == "--secrets", arguments[3] == "--data" else {
  FileHandle.standardError.write(Data("usage: m0-client --secrets <file> --data <dir>\n".utf8))
  exit(2)
}
private let program: Program
do {
  program = try Program(secrets: arguments[2], data: arguments[4])
} catch {
  FileHandle.standardError.write(Data((code(error) + "\n").utf8))
  exit(1)
}
while let text = readLine() {
  let line = (try? JSONSerialization.jsonObject(with: Data(text.utf8))) as? [String: Any] ?? [:]
  let op = line["op"] as? String ?? ""
  var answer: [String: Any]
  do {
    answer = try await program.run(op, line)
    answer["ok"] = true
  } catch {
    answer = ["ok": false, "code": code(error)]
  }
  (answer["op"], answer["id"]) = (op, line["id"] ?? NSNull())
  FileHandle.standardOutput.write(try JSONSerialization.data(withJSONObject: answer) + Data("\n".utf8))
}
