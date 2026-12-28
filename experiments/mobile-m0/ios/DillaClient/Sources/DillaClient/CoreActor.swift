// area: the running client: the store and its key, the state the screens read
import Foundation
import m0_core_ffi

/// The one place the shared core is called from: one call at a time, off the main thread, on an open and locked store.
public actor CoreActor {
  /// Who opens the store. A notification extension makes no store and erases none: it works on what the app made.
  public enum Role: Sendable { case app, notification }

  private let core: M0Core
  /// From then on no call is begun. One that runs finishes: the core has no half ones.
  private var end: ContinuousClock.Instant?
  /// The longest call of each function that made one. While one runs, nobody can close the store.
  private(set) var slowest: [String: Duration] = [:]

  /// Opens the store at `path`; the app makes an empty one, with a new key in `keys`, when there is none. The lock is taken
  /// before the store opens and freed after it closes, so a second program gets `E_STORE_LOCKED`. An erase that was cut
  /// short is finished by the app, under the lock, before anything else; until then a notification gets `E_STORE_ERASING`.
  public init(path: String, keys: KeyStore, role: Role) throws {
    let files = StoreFiles(path: path)
    core = try DillaError.wrap(.storeOpen) {
      let secret: Data
      switch role {
      case .app:
        try DillaError.wrap(.storeFolder) {
          try FileManager.default.createDirectory(
            at: URL(fileURLWithPath: path).deletingLastPathComponent(), withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700])
        }
        secret = try files.locked {
          if files.isErasing { try files.erase(keys) }
          return try files.key(keys)
        }
      case .notification:
        guard files.exists else { throw DillaError(.notSignedIn) }
        guard !files.isErasing else { throw DillaError(.storeErasing) }
        guard let kept = try files.storedKey(keys) else { throw DillaError(.storeKeyLost) }
        secret = kept
      }
      guard secret.count == 48 else { throw DillaError(.storeKeyLost) }
      // 32 bytes of key and 16 of salt. The header is readable: iOS ends an app that holds a lock on a file it does not
      // take for SQLite's when the app is suspended.
      let open = try M0Core.open(
        path: path, key: Data(secret.prefix(32)), salt: Data(secret.suffix(16)), header: .readable, lock: .held)
      // The app may have begun an erase between the look above and the lock.
      if role == .notification, files.isErasing {
        try open.shut()
        throw DillaError(.storeErasing)
      }
      return open
    }
  }

  /// Runs `body` on the core. What it throws comes out as a code.
  public func run<T: Sendable>(for name: String = #function, _ body: @Sendable (M0Core) throws -> T) throws -> T {
    if let end, ContinuousClock.now >= end { throw DillaError(.deadline) }
    let began = ContinuousClock.now
    defer {
      let took = ContinuousClock.now - began
      if took > slowest[name, default: .zero] { slowest[name] = took }
    }
    return try DillaError.wrap(.core) { try body(core) }
  }

  /// Every call after `end` answers `E_DEADLINE`.
  func stop(at end: ContinuousClock.Instant) { self.end = end }

  /// Closes the store and frees its lock. Every later call answers `E_CORE_SHUT`.
  public func shut() {
    try? core.shut()
  }

  /// Makes a closed store unreadable, by its key first, and deletes it. `E_STORE_LOCKED`, and nothing happens, while a
  /// notification is at work on it. Only the app calls this.
  static func erase(path: String, keys: KeyStore) throws {
    let files = StoreFiles(path: path)
    guard files.exists || files.isErasing || files.hasId else { return }
    try files.locked { try files.erase(keys) }
  }
}

/// A store's files, beside each other in the client's folder, and the name of its key.
private struct StoreFiles {
  let path: String

  var exists: Bool { has(path) }
  /// There while the store is being erased. Without it a phone whose app ended half way would keep files no key opens.
  var isErasing: Bool { has(marker) }
  var hasId: Bool { has(id) }

  private var marker: String { path + ".erasing" }
  /// A random name under which the key is kept. The server's address cannot be it, since two folders may belong to one server,
  /// and neither can the folder's path, which iOS changes when it updates the app.
  private var id: String { path + ".id" }

  private func has(_ file: String) -> Bool { FileManager.default.fileExists(atPath: file) }

  /// Runs `body` with the lock the core takes for as long as a store is open. The lock's file is never deleted (store.rs says
  /// why).
  func locked<T>(_ body: () throws -> T) throws -> T {
    let file = open(path + ".lock", O_RDWR | O_CREAT | O_CLOEXEC, 0o600)
    guard file >= 0 else { throw DillaError(.storeOpen) }
    defer { close(file) }
    guard flock(file, LOCK_EX | LOCK_NB) == 0 else { throw DillaError(.core, "E_STORE_LOCKED") }
    return try body()
  }

  func storedKey(_ keys: KeyStore) throws -> Data? {
    guard let name = try? Data(contentsOf: URL(fileURLWithPath: id)) else { return nil }
    return try keys.load("store-" + name.hex)
  }

  /// The key of the store, or a new one for a new store. It is saved before the store exists.
  func key(_ keys: KeyStore) throws -> Data {
    if let kept = try storedKey(keys) { return kept }
    // A store whose key is gone cannot be read again: a new key would only hide that.
    guard !exists else { throw DillaError(.storeKeyLost) }
    let (name, secret) = (StoreFiles.random(16), StoreFiles.random(48))
    try name.write(to: URL(fileURLWithPath: id), options: .atomic)
    try keys.save("store-" + name.hex, secret)
    return secret
  }

  /// Swift's own generator is the system's CSPRNG on every platform here.
  private static func random(_ count: Int) -> Data { Data((0..<count).map { _ in UInt8.random(in: .min ... .max) }) }

  /// With the lock held.
  func erase(_ keys: KeyStore) throws {
    try DillaError.wrap(.storeErase) {
      try Data().write(to: URL(fileURLWithPath: marker))
      if let name = try? Data(contentsOf: URL(fileURLWithPath: id)) { try keys.remove("store-" + name.hex) }
      for file in [path, path + "-wal", path + "-shm", path + "-journal", id, marker] where has(file) {
        try FileManager.default.removeItem(atPath: file)
      }
    }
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
