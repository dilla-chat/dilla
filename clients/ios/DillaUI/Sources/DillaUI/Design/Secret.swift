import SwiftUI

extension View {
  /// For a page on which a code or a key is to be read. iOS lets nobody keep a page out of a screenshot; but in the app switcher,
  /// and while the screen is recorded or mirrored, only its ground is seen. What a screen reader says stays.
  func secret() -> some View { modifier(SecretPage()) }
}

private struct SecretPage: ViewModifier {
  @Environment(\.scenePhase) private var phase
  @Environment(\.isSceneCaptured) private var isCaptured

  func body(content: Content) -> some View {
    content.overlay { if phase != .active || isCaptured { Colors.ground.ignoresSafeArea().accessibilityHidden(true).transition(.identity) } }
  }
}
