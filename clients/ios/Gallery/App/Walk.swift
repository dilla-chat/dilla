import DillaUI
import ScreenFixtures
import ScreenModels
import SwiftUI

/// Plays a path of the design with fixtures: what one screen sends opens the next. A screen that is gone back to is as it was left.
struct Walk: View {
  /// The paths that can be walked, by their number in the design.
  static let paths: Set<Int> = [1, 2]
  let path: Int

  var body: some View { if path == 1 { JoinWalk() } else { SignInWalk() } }
}

/// Path 1: from an invite that somebody sent to Home. The account is made with the way on from the key, and nothing leads back over that.
private struct JoinWalk: View {
  private enum Place { case join, account, key, factor, code, done, main }
  @State private var place = Place.join
  @State private var join = Relay<JoinState, JoinAction>("Join")
  @State private var account = Relay<AccountState, AccountAction>("Account", first: .editName(""), .editPassword(Secret("")))
  @State private var key = Relay<RecoveryKeyState, RecoveryKeyAction>("RecoveryKey")
  @State private var factor = Relay<FactorState, FactorAction>("SecondFactor")
  @State private var code = Relay<AuthenticatorState, AuthenticatorAction>("Code", first: .edit(Secret("")))
  @State private var done = Relay<BackupCodesState, BackupCodesAction>("Done")
  @State private var main = Relay<HomeState, HomeAction>("Main")

  var body: some View {
    switch place {
    case .join: JoinState.screen(join.on { if $0 == .connect { place = .account } })
    case .account:
      AccountState.screen(account.on {
        switch $0 {
        case .create: if !account.state.passwordTooShort { place = .key }
        case .back: place = .join
        default: break
        }
      })
    case .key: RecoveryKeyState.screen(key.on { if $0 == .continue { place = .factor } })
    case .factor: FactorState.screen(factor.on { if case .continue(let factor) = $0 { place = factor == .passkey ? .done : .code } })
    case .code:
      AuthenticatorState.screen(code.on {
        switch $0 {
        case .verify: place = .done
        case .back: place = .factor
        default: break
        }
      })
    case .done: BackupCodesState.screen(done.on { if $0 == .openDilla { place = .main } })
    case .main: HomeState.screen(main)
    }
  }
}

/// Path 2: a person who has an account adds this phone.
private struct SignInWalk: View {
  private enum Place { case start, signIn, code, addDevice, added, main }
  @State private var place = Place.start
  @State private var start = Relay<StartState, StartAction>("Start")
  @State private var signIn = Relay<SignInState, SignInAction>("SignIn")
  @State private var code = Relay<CodeState, CodeAction>("SignInCode", first: .edit(Secret("")))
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
  init(_ id: String, first: Action...) {
    guard let found = Fixtures.named(id)?.model() as? FixtureModel<State, Action> else {
      fatalError("the walk needs the fixture \(id)")
    }
    fixture = found
    first.forEach(found.send)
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
