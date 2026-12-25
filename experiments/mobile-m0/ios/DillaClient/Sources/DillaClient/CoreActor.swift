// area: the running client: the store and its key, the state the screens read
import Foundation
import m0_core_ffi

/// The one place the shared core is called from: one call at a time, off the main thread, on an open and locked store.
public actor CoreActor {
  private let core: M0Core

  /// Opens the store at `path`, or makes an empty one, with the key `keys` holds for this server. The lock is taken before
  /// the store opens and freed after it closes, so a second program (a notification extension) gets `E_STORE_LOCKED`.
  /// The first open makes the key, so only the app itself may do that, never an extension. An erase that was cut short is
  /// finished first.
  public init(path: String, keys: KeyStore, server: String) throws {
    let folder = URL(fileURLWithPath: path).deletingLastPathComponent()
    try DillaError.wrap(.storeFolder) {
      try FileManager.default.createDirectory(
        at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
    }
    if FileManager.default.fileExists(atPath: CoreActor.marker(path)) {
      try CoreActor.erase(path: path, keys: keys, server: server)
    }
    core = try DillaError.wrap(.storeOpen) {
      let name = try CoreActor.keyName(server)
      var secret: Data
      if let kept = try keys.load(name) {
        secret = kept
      } else {
        // A store whose key is gone cannot be read again: a new key would only hide that.
        guard !FileManager.default.fileExists(atPath: path) else { throw DillaError(.storeKeyLost) }
        // Swift's own generator is the system's CSPRNG on every platform here. The key is saved before the store exists.
        secret = Data((0..<48).map { _ in UInt8.random(in: .min ... .max) })
        try keys.save(name, secret)
      }
      guard secret.count == 48 else { throw DillaError(.storeKeyLost) }
      // 32 bytes of key and 16 of salt. The header is readable: iOS ends an app that holds a lock on a file it does not
      // take for SQLite's when the app is suspended.
      return try M0Core.open(
        path: path, key: Data(secret.prefix(32)), salt: Data(secret.suffix(16)), header: .readable, lock: .held)
    }
  }

  /// Runs `body` on the core. What it throws comes out as a code.
  public func run<T: Sendable>(_ body: @Sendable (M0Core) throws -> T) throws -> T {
    try DillaError.wrap(.core) { try body(core) }
  }

  /// Closes the store and frees its lock. Every later call answers `E_CORE_SHUT`.
  public func shut() {
    try? core.shut()
  }

  /// Beside the store while it is being erased. Without it a phone whose app ended half way would keep files no key opens.
  private static func marker(_ path: String) -> String { path + ".erasing" }

  /// Makes a closed store unreadable, by its key first, and deletes it. The lock's file stays (store.rs says why).
  static func erase(path: String, keys: KeyStore, server: String) throws {
    try DillaError.wrap(.storeErase) {
      let files = FileManager.default
      if files.fileExists(atPath: path) {
        try Data().write(to: URL(fileURLWithPath: marker(path)))
      }
      try keys.remove(keyName(server))
      for file in ["", "-wal", "-shm", "-journal", ".erasing"].map({ path + $0 }) where files.fileExists(atPath: file) {
        try files.removeItem(atPath: file)
      }
    }
  }

  /// The address itself would be readable in the Keychain.
  private static func keyName(_ server: String) throws -> String {
    try "store-" + shortHash(bytes: Data(server.utf8)).hex
  }
}

extension DillaError {
  /// Turns whatever `body` throws into a code: the core's own, or `other` for an error whose text might name something.
  static func wrap<T>(_ other: Own, _ body: () throws -> T) throws -> T {
    do {
      return try body()
    } catch let error as DillaError {
      throw error
    } catch M0Error.Core(let code) {
      throw DillaError(.core, code)
    } catch {
      throw DillaError(other)
    }
  }
}
