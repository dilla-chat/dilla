import SwiftUI

/// Nothing but a lit screen, to stand in front while the probe is in the background. Its start is what the system takes by itself.
@main
struct StandApp: App {
  @UIApplicationDelegateAdaptor private var app: StandEvents

  init() { Marks.note("main") }

  var body: some Scene {
    WindowGroup {
      Color.black.onAppear {
        UIApplication.shared.isIdleTimerDisabled = true
        Marks.note("page")
        Marks.write()
      }
    }
  }
}

final class StandEvents: NSObject, UIApplicationDelegate {
  func application(_ application: UIApplication, didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
    Marks.note("launched")
    return true
  }
}
