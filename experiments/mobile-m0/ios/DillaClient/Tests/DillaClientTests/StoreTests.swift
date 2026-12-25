import Foundation
import Testing
import m0_core_ffi

@testable import DillaClient

/// The store, its key and its lock. No server is asked.
@Suite struct StoreTests {
  let keys = MemoryKeys()
  let folder = FileManager.default.temporaryDirectory.appendingPathComponent("m0-\(UUID().uuidString)")
  var path: String { folder.appendingPathComponent("store.db").path }

  /// A store with something in it.
  private func make(_ path: String) async throws {
    let store = try CoreActor(path: path, keys: keys, role: .app)
    try await store.run { _ = try $0.enrolBegin(instanceId: Data(count: 16)) }
    await store.shut()
  }

  private func phase(_ path: String, _ role: CoreActor.Role = .app) async throws -> UInt64 {
    let store = try CoreActor(path: path, keys: keys, role: role)
    let phase = try await store.run { try $0.identity() }.phase
    await store.shut()
    return phase
  }

  /// The app was ended in the middle of an erase, and a notification comes before it starts again.
  @Test func onlyTheAppFinishesAnErase() async throws {
    try await make(path)
    #expect(FileManager.default.createFile(atPath: path + ".erasing", contents: nil))
    #expect(throws: DillaError(code: "E_STORE_ERASING")) { try CoreActor(path: path, keys: keys, role: .notification) }
    #expect(FileManager.default.fileExists(atPath: path) && !keys.isEmpty)
    #expect(try await phase(path) == 0)
    // The new store is no part of it.
    try await make(path)
    #expect(try await phase(path, .notification) == 3)
  }

  @Test func aNotificationMakesNoStore() async throws {
    #expect(throws: DillaError(code: "E_NOT_SIGNED_IN")) { try CoreActor(path: path, keys: keys, role: .notification) }
    #expect(keys.isEmpty && !FileManager.default.fileExists(atPath: folder.path))
  }

  /// A notification works on the store while a person presses "start over", or while the app starts with an erase to finish.
  @Test func nothingIsErasedUnderAnOpenStore() async throws {
    try await make(path)
    let open = try CoreActor(path: path, keys: keys, role: .notification)
    #expect(throws: DillaError(.core, "E_STORE_LOCKED")) { try CoreActor.erase(path: path, keys: keys) }
    #expect(!FileManager.default.fileExists(atPath: path + ".erasing"))
    #expect(FileManager.default.createFile(atPath: path + ".erasing", contents: nil))
    #expect(throws: DillaError(.core, "E_STORE_LOCKED")) { try CoreActor(path: path, keys: keys, role: .app) }
    #expect(FileManager.default.fileExists(atPath: path) && !keys.isEmpty)
    #expect(try await open.run { try $0.identity() }.phase == 3)
    await open.shut()
    #expect(try await phase(path) == 0)
  }

  /// Two folders, as for two accounts on one server: each has a key of its own, whatever the server's address looks like.
  @Test func eachFolderHasItsOwnKey() async throws {
    let other = folder.appendingPathComponent("other/store.db").path
    try await make(path)
    try await make(other)
    try CoreActor.erase(path: path, keys: keys)
    #expect(try await phase(other) == 3)
    #expect(try await phase(path) == 0)
    // iOS moves an app's folder when it updates the app.
    let moved = folder.appendingPathComponent("moved")
    try FileManager.default.moveItem(at: folder.appendingPathComponent("other"), to: moved)
    #expect(try await phase(moved.appendingPathComponent("store.db").path) == 3)
  }
}
