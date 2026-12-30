import DillaUI
import ScreenFixtures
import ScreenModels
import SwiftUI

/// The four tabs, search and whom to write to, as they lead to each other. A page stays as it was left while another is over it. A search
/// that was left is over, and the next one is empty. The tab "You" has no screen yet.
/// The keyboard of a page that is over them also takes room from the hidden tabs. Leaving them out of that changed nothing of the 25 points that a
/// tab stood too low after a search, on a page of 360 x 640 only. To be measured again in the app's own shell, on the smallest phone.
struct ConnectedHome: View {
  private enum Aside { case search, newDm }
  @State private var tab = HomeTab.home
  /// Those that were open: each is made when it is first wanted.
  @State private var opened: Set<HomeTab> = [.home]
  @State private var aside: Aside?
  @State private var home = Relay<HomeState, HomeAction>("Main")
  @State private var dms = Relay<DmsState, DmsAction>("DMs")
  @State private var activity = Relay<ActivityState, ActivityAction>("Activity")
  @State private var whom = Relay<NewDmState, NewDmAction>("G-1.3")
  @State private var search = Self.newSearch()

  private static func newSearch() -> Relay<SearchState, SearchAction> { Relay(FixtureModel(Fixtures.nothing(for: ""), next: Fixtures.onSearch)) }

  var body: some View {
    ZStack {
      HomeState.screen(home.on { action in
        if case .tab(let to) = action { open(to) }
        if action == .search { begin() }
      }).asOneOf(isShown: aside == nil && tab == .home)
      if opened.contains(.messages) {
        DmsState.screen(dms.on { action in
          if case .tab(let to) = action { open(to) }
          if action == .search { begin() }
          if action == .new { aside = .newDm }
        }).asOneOf(isShown: aside == nil && tab == .messages)
      }
      if opened.contains(.activity) {
        ActivityState.screen(activity.on { if case .tab(let to) = $0 { open(to) } }).asOneOf(isShown: aside == nil && tab == .activity)
      }
      if aside == .search { SearchState.screen(search.on { if $0 == .cancel { aside = nil } }) }
      if aside == .newDm { NewDmState.screen(whom.on { if $0 == .back { aside = nil } }) }
    }
  }

  private func open(_ to: HomeTab) {
    guard to != .you else { return }
    opened.insert(to)
    tab = to
  }
  private func begin() { (search, aside) = (Self.newSearch(), .search) }
}

extension View {
  /// It keeps its place while another is shown, and nobody finds it then.
  fileprivate func asOneOf(isShown: Bool) -> some View { opacity(isShown ? 1 : 0).allowsHitTesting(isShown).accessibilityHidden(!isShown) }
}
