import DillaUI
import ScreenFixtures
import ScreenModels
import SwiftUI

/// A message on a page that can be gone back from: what a swipe over it does, and what the way back does.
struct SwipedMessage: View {
  @State private var path = [1]
  @State private var said = ""
  @State private var page = Relay<ComponentsState, ComponentsAction>("K-3-messages")

  var body: some View {
    NavigationStack(path: $path) {
      Text(verbatim: said.isEmpty ? "Gone back" : "Gone back after \(said)").navigationDestination(for: Int.self) { _ in
        ComponentsState.screen(page.on { if case .message(_, let action) = $0 { said = "\(action)" } })
          .safeAreaInset(edge: .bottom) { Text(verbatim: said.isEmpty ? "Nothing sent" : said) }
      }
    }
  }
}

/// A sheet over a page, that a finger pulls away.
struct PulledAway: View {
  @State private var isOpen = true
  @State private var page = Relay<ComponentsState, ComponentsAction>("K-4-sheets:part=half")

  var body: some View {
    if isOpen { ComponentsState.screen(page.on { _ in isOpen = false }) } else { Text(verbatim: "Closed") }
  }
}
