import ScreenModels
import SwiftUI

/// A state that has a screen. Each family says so beside its screens, and whoever holds a model of that state can show it.
public protocol ScreenState: Equatable, Sendable {
  associatedtype Action: Equatable & Sendable
  associatedtype Screen: View
  @MainActor @ViewBuilder static func screen(_ model: any ScreenModel<Self, Action>) -> Screen
}

/// Draws a model's state and draws it again when it changes, wherever the screen is opened from: the state is read here, in a body.
struct Observed<State: Equatable & Sendable, Action: Equatable & Sendable, Content: View>: View {
  let model: any ScreenModel<State, Action>
  @ViewBuilder let content: (State, @escaping (Action) -> Void) -> Content

  var body: some View { content(model.state, model.send) }
}
