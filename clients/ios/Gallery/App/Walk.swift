import DillaUI
import ScreenFixtures
import ScreenModels
import SwiftUI

/// Plays a path of the design with fixtures: what one screen sends opens the next. A screen that is gone back to is as it was left.
struct Walk: View {
  /// The paths that can be walked, by their number in the design.
  static let paths: Set<Int> = [2]

  private enum Place { case start, signIn, code, addDevice, added, main }
  @State private var place = Place.start
  @State private var start = Relay<StartState, StartAction>("Start")
  @State private var signIn = Relay<SignInState, SignInAction>("SignIn")
  @State private var code = Relay<CodeState, CodeAction>("SignInCode", first: .edit(""))
  @State private var addDevice = Relay<AddDeviceState, AddDeviceAction>("AddDevice")
  @State private var added = Relay<AddedState, AddedAction>("Added")
  @State private var main = Relay<HomeState, HomeAction>("Main")

  var body: some View {
    switch place {
    case .start: StartState.screen(start.on { if $0 == .connect { place = .signIn } })
    case .signIn:
      SignInState.screen(signIn.on {
        switch $0 {
        case .signIn: place = .code
        case .back, .backToInstances: place = .start
        default: break
        }
      })
    case .code:
      CodeState.screen(code.on {
        switch $0 {
        case .verify: place = .addDevice
        case .back: place = .signIn
        default: break
        }
      })
    case .addDevice:
      AddDeviceState.screen(addDevice.on {
        switch $0 {
        case .add: place = .added
        case .back: place = .code
        default: break
        }
      })
    case .added: AddedState.screen(added.on { _ in place = .main })
    case .main: HomeState.screen(main)
    }
  }
}

/// A fixture's model that also tells the walk what it was sent.
@MainActor @Observable final class Relay<State: Equatable & Sendable, Action: Equatable & Sendable>: ScreenModel {
  @ObservationIgnored private let fixture: FixtureModel<State, Action>
  @ObservationIgnored private var tell: (Action) -> Void = { _ in }

  /// `first`: sent before anything is shown, where the fixture is further than the walk.
  init(_ id: String, first: Action? = nil) {
    guard let found = Fixtures.named(id)?.model() as? FixtureModel<State, Action> else {
      fatalError("the walk needs the fixture \(id)")
    }
    fixture = found
    if let first { found.send(first) }
  }

  var state: State { fixture.state }

  func on(_ tell: @escaping (Action) -> Void) -> Relay {
    self.tell = tell
    return self
  }

  func send(_ action: Action) {
    fixture.send(action)
    tell(action)
  }
}
