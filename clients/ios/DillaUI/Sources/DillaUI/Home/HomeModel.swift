import ScreenModels
import SwiftUI

// Which screen shows which state of Home.

extension HomeState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<HomeState, HomeAction>) -> some View { Observed(model: model) { HomeScreen(state: $0, send: $1) } }
}

extension DmsState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<DmsState, DmsAction>) -> some View { Observed(model: model) { DmsScreen(state: $0, send: $1) } }
}

extension ActivityState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<ActivityState, ActivityAction>) -> some View { Observed(model: model) { ActivityScreen(state: $0, send: $1) } }
}

extension SearchState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<SearchState, SearchAction>) -> some View { Observed(model: model) { SearchScreen(state: $0, send: $1) } }
}

extension NewDmState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<NewDmState, NewDmAction>) -> some View { Observed(model: model) { NewDmScreen(state: $0, send: $1) } }
}

extension TabsState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<TabsState, TabsAction>) -> some View {
    Observed(model: model) { state, send in
      VStack(spacing: 0) {
        Spacer(minLength: 0)
        TabsBar(active: state.active, marks: state.marks) { send(.tab($0)) }
      }
    }
  }
}
