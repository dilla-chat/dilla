import SwiftUI

@main
struct ProbeApp: App {
  @UIApplicationDelegateAdaptor private var app: AppEvents
  @StateObject private var probe = Probe.shared

  init() { Marks.note("main") }

  var body: some Scene {
    WindowGroup {
      List {
        if !probe.page.isEmpty { Section { ForEach(probe.page, id: \.self) { Text(verbatim: $0) } } }
        Section { ForEach(probe.names, id: \.self) { Text(verbatim: $0) } }
      }
      .onAppear {
        Marks.note("page")
        Marks.write()
      }
    }
  }
}

/// iOS's own events, the same instant the system gives them.
final class AppEvents: NSObject, UIApplicationDelegate {
  func application(_ application: UIApplication, didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
    Marks.note("launched")
    application.isIdleTimerDisabled = true
    let on = NotificationCenter.default
    on.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: nil) { _ in Probe.shared.leave() }
    on.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: nil) { _ in Probe.shared.come(cold: false) }
    Probe.shared.come(cold: true)
    return true
  }
}
