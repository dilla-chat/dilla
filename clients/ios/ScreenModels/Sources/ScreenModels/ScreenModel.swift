import Observation

/// What a screen draws from and sends to. A fixture is one today; the client will be one later.
@MainActor public protocol ScreenModel<State, Action>: AnyObject, Observable {
  associatedtype State: Equatable & Sendable
  associatedtype Action: Equatable & Sendable
  var state: State { get }
  func send(_ action: Action)
}
