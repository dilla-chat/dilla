import SwiftUI

/// Nothing but a lit screen, to stand in front while the probe is in the background.
@main
struct StandApp: App {
  var body: some Scene {
    WindowGroup { Color.black.onAppear { UIApplication.shared.isIdleTimerDisabled = true } }
  }
}
