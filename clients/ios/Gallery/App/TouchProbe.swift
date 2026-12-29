import DillaUI
import ScreenFixtures
import ScreenModels
import SwiftUI
import UIKit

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

/// The open list of servers over Home, and below it what a finger asked for so far.
struct OpenServers: View {
  @State private var done: [String] = []
  @State private var page = Relay<HomeState, HomeAction>("Servers")

  var body: some View {
    HomeState.screen(page.on { done.append("\($0)") })
      .safeAreaInset(edge: .bottom) { Text(verbatim: "Asked: \(done.joined(separator: ", "))").foregroundStyle(Colors.text) }
  }
}

/// A sheet that begins to leave while a finger lies on it, as if the instance had answered then, and takes long to go. What a finger
/// did is written above it. It fades where it stands, so that the finger stays over its button.
struct LeavingSheet: View {
  @State private var isOpen = true
  @State private var done: [String] = []

  var body: some View {
    DillaTheme(look: LookSettings(textFactor: 1, contrast: false, reducedMotion: true), pictures: DrawnPictures()) {
      VStack(spacing: 0) {
        Text(verbatim: "\(isOpen ? "Open" : "Leaving"): \(done.joined(separator: ", "))").foregroundStyle(Colors.text)
        SheetTrial(isOpen: isOpen, leavesIn: 8, onClose: { done.append("closed") }, onInside: { done.append("inside") }, onPage: { done.append("page") })
      }
      .background { FirstTouch { isOpen = false } }
    }
  }
}

/// Tells of a finger that lies on the window, and leaves it to whatever it is on.
private struct FirstTouch: UIViewRepresentable {
  let onTouch: () -> Void

  func makeCoordinator() -> Coordinator { Coordinator(onTouch) }
  func makeUIView(context: Context) -> Placed { Placed(context.coordinator) }
  func updateUIView(_ view: Placed, context: Context) {}

  final class Placed: UIView {
    private let coordinator: Coordinator
    init(_ coordinator: Coordinator) {
      self.coordinator = coordinator
      super.init(frame: .zero)
      isUserInteractionEnabled = false
    }
    required init?(coder: NSCoder) { nil }

    override func didMoveToWindow() {
      let press = UILongPressGestureRecognizer(target: coordinator, action: #selector(Coordinator.pressed))
      press.minimumPressDuration = 0.2 // by then the finger is the button's
      press.cancelsTouchesInView = false
      press.delegate = coordinator
      window?.addGestureRecognizer(press)
    }
  }

  final class Coordinator: NSObject, UIGestureRecognizerDelegate {
    private let onTouch: () -> Void
    init(_ onTouch: @escaping () -> Void) { self.onTouch = onTouch }

    @objc func pressed(_ press: UILongPressGestureRecognizer) { if press.state == .began { onTouch() } }
    func gestureRecognizer(_ one: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool { true }
  }
}
