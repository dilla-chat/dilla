import Observation
import ScreenModels

/// One state of the design with invented data: what its id opens in the gallery and in the tests.
public struct Fixture: Identifiable, Sendable {
  public let id: String
  /// A new model at the start of the state. Its type says which screen draws it.
  public let model: @MainActor @Sendable () -> any FixtureStart

  /// `next` is what the screen would show after an action.
  public init<State, Action>(_ id: String, _ start: State, next: @escaping @Sendable (State, Action) -> State) where State: Equatable & Sendable, Action: Equatable & Sendable {
    self.id = id
    model = { FixtureModel(start, next: next) }
  }

  /// A state that stands still, whatever its screen sends.
  public init<State, Action>(_ id: String, _ start: State, sends: Action.Type) where State: Equatable & Sendable, Action: Equatable & Sendable {
    self.init(id, start) { (state: State, _: Action) in state }
  }
}

/// A fixture's model whose state and actions are not known by type.
@MainActor public protocol FixtureStart: AnyObject {
  var anyState: any Equatable & Sendable { get }
}

/// A model that plays a fixture and remembers what it was sent.
@MainActor @Observable public final class FixtureModel<State: Equatable & Sendable, Action: Equatable & Sendable>: ScreenModel, FixtureStart {
  public private(set) var state: State
  @ObservationIgnored public private(set) var sent: [Action] = []
  @ObservationIgnored private let next: @Sendable (State, Action) -> State

  public init(_ start: State, next: @escaping @Sendable (State, Action) -> State = { state, _ in state }) {
    state = start
    self.next = next
  }

  public var anyState: any Equatable & Sendable { state }

  public func send(_ action: Action) {
    sent.append(action)
    state = next(state, action)
  }
}

/// The fixtures by family, each in its own file under Families. An empty list: not built yet.
public enum Fixtures {
  public static func named(_ id: String) -> Fixture? { Family.allCases.lazy.flatMap(of).first { $0.id == id } }

  public static func of(_ family: Family) -> [Fixture] {
    switch family {
    case .signin: signIn
    case .components: components
    case .join: join
    case .home: home + dms + activity + search
    case .conversation: conversation
    case .people: people
    case .voice: voice
    case .call: call
    case .you: you
    case .systemMessages: notices
    }
  }
}
