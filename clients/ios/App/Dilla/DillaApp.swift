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
    // The walk's tests begin as a new phone. Until the real engine is built in, the stand-in is the engine.
    if ProcessInfo.processInfo.arguments.contains("-asNew") { try? StandIn.forget(in: keys) }
    _session = State(initialValue: Session(engine: StandIn(keys: keys), deviceName: UIDevice.current.model, days: Days(today: Words.d1DayToday(), yesterday: Words.d1DayYesterday())))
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
