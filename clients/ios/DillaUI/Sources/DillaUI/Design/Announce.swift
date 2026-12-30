import SwiftUI
import UIKit

/// Which of two sentences is heard, when both come at once.
public enum Turn: Sendable {
  case usual
  /// Nothing talks over it.
  case first
  /// It waits until the others are said.
  case after
}

extension EnvironmentValues {
  /// Says a sentence to someone who listens to the screen, wherever they are on it. A test listens here instead.
  @Entry public var announce: @MainActor @Sendable (String, Turn) -> Void = { text, turn in
    var said = AttributedString(text)
    said.accessibilitySpeechAnnouncementPriority = switch turn { case .usual: .default; case .first: .high; case .after: .low }
    AccessibilityNotification.Announcement(said).post()
  }
  /// Whether a screen reader reads the screen out; nil: as the phone says. Who steers by voice or by a switch hears nothing of it.
  @Entry public var isReadOut: Bool?
  /// Where a screen reader is. A test stands in for the reader.
  @Entry public var readerFocus = ReaderFocus()
  /// Lets seconds pass. A test has a clock of its own.
  @Entry public var pause: @MainActor @Sendable (Double) async -> Void = { try? await Task.sleep(for: .seconds($0)) }
}

public struct ReaderFocus: Sendable {
  /// The element that is being read, if there is a reader.
  public var current: @MainActor @Sendable () -> NSObject?
  /// Reads on at an element, or with nil at the first thing on the screen.
  public var move: @MainActor @Sendable (NSObject?) -> Void

  public init(
    current: @escaping @MainActor @Sendable () -> NSObject? = { UIAccessibility.focusedElement(using: nil) as? NSObject },
    move: @escaping @MainActor @Sendable (NSObject?) -> Void = { UIAccessibility.post(notification: .screenChanged, argument: $0) }
  ) {
    self.current = current
    self.move = move
  }
}

extension View {
  /// Says the text when it comes and when another takes its place. `isCountdown`: another number does not make it another text.
  func announced(_ text: String, isCountdown: Bool = false, turn: Turn = .usual) -> some View { modifier(Announced(text: text.plain, isCountdown: isCountdown, turn: turn)) }
}

/// Something that a screen reader's list of actions offers.
struct ReaderAction {
  let title: String
  let does: () -> Void
  init(_ title: String, _ does: @escaping () -> Void) { (self.title, self.does) = (title, does) }
}

extension View {
  /// What a swipe, a long press or a part of the view does, for someone who hears the screen: read in this order.
  func offers(_ actions: [ReaderAction]) -> some View {
    // SwiftUI hands the system the last one first.
    accessibilityActions { ForEach(actions.indices.reversed(), id: \.self) { at in Button(action: actions[at].does) { Text(said: actions[at].title) } } }
  }
}

private struct Announced: ViewModifier {
  @Environment(\.announce) private var announce
  let text: String
  let isCountdown: Bool
  let turn: Turn

  func body(content: Content) -> some View { content.onChange(of: isCountdown ? text.filter { !$0.isNumber } : text, initial: true) {
      // Two that come at once would else be told from the bottom up, and the later one would be cut short.
      if turn == .after { Task { announce(text, turn) } } else { announce(text, turn) }
    }
  }
}
