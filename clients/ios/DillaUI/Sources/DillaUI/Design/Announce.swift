import SwiftUI

extension EnvironmentValues {
  /// Says a sentence to someone who listens to the screen, wherever they are on it. A test listens here instead.
  @Entry public var announce: @MainActor @Sendable (String) -> Void = { AccessibilityNotification.Announcement($0).post() }
}

extension View {
  /// Says the text when it comes and when another takes its place. A number that counts down does not make it another text.
  func announced(_ text: String) -> some View { modifier(Announced(text: text)) }
}

private struct Announced: ViewModifier {
  @Environment(\.announce) private var announce
  let text: String

  func body(content: Content) -> some View { content.onChange(of: text.filter { !$0.isNumber }, initial: true) { announce(text) } }
}
