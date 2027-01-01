import DillaUI
import PhoneClient
import SwiftUI
import UIKit
import UniformTypeIdentifiers

@main struct DillaApp: App {
  @Environment(\.scenePhase) private var phase
  @State private var session: Session
  /// A voice call's parts: CallKit's or the app's alone, as the storefront last said.
  @State private var voice: VoiceStack

  init() {
    let keys = Keychain(service: "chat.dilla.app.engine")
    let arguments = ProcessInfo.processInfo.arguments
    let days = Days(today: Words.d1DayToday(), yesterday: Words.d1DayYesterday())
    let session = Session(
      engine: Self.engine(keys, arguments), deviceName: UIDevice.current.model, days: days,
      opens: { UIApplication.shared.open($0) }, copies: { UIPasteboard.general.setItems([[UTType.plainText.identifier: $0]], options: [.localOnly: true]) },
      backgroundTime: SystemBackgroundTime())
    _session = State(initialValue: session)
    _voice = State(initialValue: VoiceStack(session: session))
  }

  /// The engine, in a folder of its own that is in no backup. What a test may ask for (a phone that is new, the stand-in) is in the
  /// test host's build alone (App/TestHost), never in the app that ships; a Debug build alone reaches a host on this computer over plain http.
  private static func engine(_ keys: Keychain, _ arguments: [String]) -> any Engine {
    var root = URL.applicationSupportDirectory.appending(path: "engine", directoryHint: .isDirectory)
    #if TEST_HOST
      if let asked = TestHost.engine(keys, arguments, root: root) { return asked }
    #endif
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
      // The fonts, and the look as the phone asks for it: its text size, more contrast, less motion.
      DillaTheme { Root(session: session) }
        .task { await session.open() }
        .onChange(of: phase) { _, now in
          Task {
            switch now {
            case .active:
              voice.calls.foreground()
              await session.foreground()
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
