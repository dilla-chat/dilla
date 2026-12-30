import ScreenModels
import SwiftUI

/// A state that has a screen. Each family says so beside its screens, and whoever holds a model of that state can show it.
public protocol ScreenState: Equatable, Sendable {
  associatedtype Action: Equatable & Sendable
  associatedtype Screen: View
  @MainActor @ViewBuilder static func screen(_ model: any ScreenModel<Self, Action>) -> Screen
  /// Whether the action means anything in this state. One that does not never reaches the model.
  func takes(_ action: Action) -> Bool
}
extension ScreenState {
  public func takes(_ action: Action) -> Bool { true }
}

/// Draws a model's state and draws it again when it changes, wherever the screen is opened from: the state is read here, in a body.
struct Observed<State: ScreenState, Content: View>: View {
  let model: any ScreenModel<State, State.Action>
  @ViewBuilder let content: (State, @escaping (State.Action) -> Void) -> Content

  /// Asks the model's state of this moment: the one that is drawn may be older.
  var body: some View { content(model.state) { if model.state.takes($0) { model.send($0) } } }
}
