import DillaUI
import PhoneClient
import StandInEngine
import SwiftUI
import UIKit

@main struct DillaApp: App {
  @Environment(\.scenePhase) private var phase
  @State private var session: Session

  init() {
    let keys = Keychain(service: "chat.dilla.app.engine")
    let arguments = ProcessInfo.processInfo.arguments
    let days = Days(today: Words.d1DayToday(), yesterday: Words.d1DayYesterday())
    _session = State(initialValue: Session(engine: Self.engine(keys, arguments), deviceName: UIDevice.current.model, days: days))
  }

  /// The engine, in a folder of its own that is in no backup. The walk's tests may ask for a phone that is new (`-asNew`), and for the
  /// stand-in (`-standIn`); a test build alone reaches a host on this computer over plain http.
  private static func engine(_ keys: Keychain, _ arguments: [String]) -> any Engine {
    let isNew = arguments.contains("-asNew")
    if arguments.contains("-standIn") {
      if isNew { try? StandIn.forget(in: keys) }
      return StandIn(keys: keys)
    }
    var root = URL.applicationSupportDirectory.appending(path: "engine", directoryHint: .isDirectory)
    if isNew {
      try? FileManager.default.removeItem(at: root)
      try? keys.removeAll()
    }
    do {
      try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
      var values = URLResourceValues()
      values.isExcludedFromBackup = true
      try root.setResourceValues(values)
      #if DEBUG
        let allowLoopback = true
      #else
        let allowLoopback = false
      #endif
      return try RealEngine(root: root, keys: keys, allowLoopback: allowLoopback)
    } catch {
      return Unopened()
    }
  }

  var body: some Scene {
    WindowGroup {
      Root(session: session)
        .task { await session.open() }
        .onChange(of: phase) { _, now in
          Task {
            switch now {
            case .active: await session.foreground()
            case .background: await session.background()
            default: break
            }
          }
        }
    }
  }
}

/// An engine whose store could not be opened: every call says so, and the start page stays.
private final class Unopened: Engine {
  func canonicalAddress(text: String, allowLoopback: Bool) throws -> String { throw EngineError("E_STORE") }
  func instances() throws -> [InstanceRow] { throw EngineError("E_STORE") }
  func signIn(address: String) throws -> any SignInFlow { throw EngineError("E_STORE") }
  func start(instanceId: String) throws -> any PhoneClient { throw EngineError("E_STORE") }
}
