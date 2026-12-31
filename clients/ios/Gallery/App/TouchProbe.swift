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

/// Many conversations, whose order changes by the buttons under them or, while a finger lies on the page, by itself: a test with a real
/// finger does nothing else while it presses. What was asked for stands under the list.
struct StillConversations: View {
  let movesUnderAFinger: Bool
  @State private var state: DmsState = {
    var state = Fixtures.conversations
    state.rows = .ready((0..<40).map { DmRow(id: idOf("nr-\($0)"), people: [Person(Cast.mira)], title: "Nr \($0)", preview: .noMessages, time: "") })
    return state
  }()
  @State private var asked = "nothing"
  @State private var new = 0

  var body: some View {
    DmsState.screen(Told(state: state) { action in
      asked = "\(action)"
      switch action {
      case .actions(let id): state.sheet = .actions(id: id, title: id.id, isUnread: false, muted: false)
      case .closeSheet: state.sheet = nil
      default: break
      }
    })
    .safeAreaInset(edge: .bottom) {
      HStack {
        Button { add() } label: { Text(verbatim: "Add") }
        Button { change { $0.insert($0.remove(at: $0.firstIndex { $0.title == "Nr 8" }!), at: 0) } } label: { Text(verbatim: "Nr 8 to the front") }
        Text(verbatim: "Asked: \(asked)").foregroundStyle(Colors.text)
      }
      .frame(height: 44)
    }
    .background { if movesUnderAFinger { FirstTouch { (0..<3).forEach { _ in add() } } } }
  }

  private func add() {
    new += 1
    change { $0.insert(DmRow(id: idOf("new-\(new)"), people: [Person(Cast.mira)], title: "New \(new)", preview: .noMessages, time: ""), at: 0) }
  }
  private func change(_ by: (inout [DmRow]) -> Void) {
    guard case .ready(var rows) = state.rows else { return }
    by(&rows)
    state.rows = .ready(rows)
  }
}

/// What happened, and more of it the moment that a finger lies there.
struct StillActivity: View {
  @State private var state = Fixtures.whatHappened
  @State private var asked = "nothing"

  var body: some View {
    ActivityState.screen(Told(state: state) { asked = "\($0)" })
      .safeAreaInset(edge: .bottom) { Text(verbatim: "Asked: \(asked)").foregroundStyle(Colors.text) }
      .background {
        FirstTouch {
          guard case .ready(let rows) = state.fresh else { return }
          state.fresh = .ready((0..<3).map { .entry(ActivityEntry(id: idOf("new-\($0)"), person: Person(Cast.lin), place: .direct, time: "now", what: .missedCall)) } + rows)
        }
      }
  }
}

/// A conversation in which a message comes in the moment that a finger comes down. The page says which one was held.
struct StillMessages: View {
  /// The message that the finger lies on is removed then, instead of a new one that comes.
  var removesHeld = false
  @State private var state = Fixtures.miraDm
  @State private var opened = "Nothing opened"

  var body: some View {
    ConversationState.screen(Told(state: state) { if case .act(let id, .openActions) = $0.action { opened = "Opened \(id)" } })
      .safeAreaInset(edge: .bottom) { Text(verbatim: opened).foregroundStyle(Colors.text) }
      .background {
        FirstTouch {
          guard case .rows(var content) = state.content, let last = content.rows.last?.message else { return }
          if removesHeld { content.rows.removeAll { $0.message?.id == "standup" } } else {
            content.rows.append(.message(MessageRow(id: "new", author: last.author, time: "20:30", body: last.body)))
          }
          state.content = .rows(content)
        }
      }
  }
}

/// The conversation of the board `Channel`, saying what it was asked last: a link, a long press.
struct MessageTouch: View {
  @State private var asked = "Nothing asked"

  var body: some View {
    ConversationState.screen(Told(state: Fixtures.channel) { asked = "Asked: \($0)" })
      .safeAreaInset(edge: .bottom) { Text(verbatim: asked).foregroundStyle(Colors.text) }
  }
}

/// A state as it is now, and who hears what is sent.
@MainActor private final class Told<State: Equatable & Sendable, Action: Equatable & Sendable>: ScreenModel {
  let state: State
  private let tell: (Action) -> Void
  init(state: State, tell: @escaping (Action) -> Void) { (self.state, self.tell) = (state, tell) }
  func send(_ action: Action) { tell(action) }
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
