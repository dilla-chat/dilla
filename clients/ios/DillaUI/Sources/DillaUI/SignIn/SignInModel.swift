import ScreenModels
import SwiftUI

// Which screen shows which state of signing in.

extension StartState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<StartState, StartAction>) -> some View { Observed(model: model) { StartScreen(state: $0, send: $1) } }
}
extension SignInState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<SignInState, SignInAction>) -> some View { Observed(model: model) { SignInScreen(state: $0, send: $1) } }
}
extension CodeState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<CodeState, CodeAction>) -> some View { Observed(model: model) { CodeScreen(state: $0, send: $1) } }
}
extension AddDeviceState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<AddDeviceState, AddDeviceAction>) -> some View { Observed(model: model) { AddDeviceScreen(state: $0, send: $1) } }
}
extension AddedState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<AddedState, AddedAction>) -> some View { Observed(model: model) { AddedScreen(state: $0, send: $1) } }
}
