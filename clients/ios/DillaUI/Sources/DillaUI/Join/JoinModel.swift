import ScreenModels
import SwiftUI

// Which screen shows which state of joining by an invite and of making an account.

extension JoinState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<JoinState, JoinAction>) -> some View { Observed(model: model) { JoinScreen(state: $0, send: $1) } }
}
extension AccountState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<AccountState, AccountAction>) -> some View { Observed(model: model) { AccountScreen(state: $0, send: $1) } }
}
extension RecoveryKeyState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<RecoveryKeyState, RecoveryKeyAction>) -> some View { Observed(model: model) { RecoveryKeyScreen(state: $0, send: $1) } }
}
extension FactorState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<FactorState, FactorAction>) -> some View { Observed(model: model) { FactorScreen(state: $0, send: $1) } }
}
extension AuthenticatorState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<AuthenticatorState, AuthenticatorAction>) -> some View { Observed(model: model) { AuthenticatorScreen(state: $0, send: $1) } }
}
extension BackupCodesState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<BackupCodesState, BackupCodesAction>) -> some View { Observed(model: model) { BackupCodesScreen(state: $0, send: $1) } }
}
extension InviteOverHome: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<InviteOverHome, InviteOverHomeAction>) -> some View {
    Observed(model: model) { state, send in
      HomeScreen(state: state.home) { send(.home($0)) }
        .withSheet(isOpen: state.invite != nil, onClose: { send(.invite(.cancel)) }) {
          if let invite = state.invite { JoinServerSheet(state: invite) { send(.invite($0)) } }
        }
    }
  }
}
