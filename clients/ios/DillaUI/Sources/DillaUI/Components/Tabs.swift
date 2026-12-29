import ScreenModels
import SwiftUI

/// The bar at the bottom of the four places. Its words stop growing early; held, one shows large in the middle of the screen.
struct TabsBar: View {
  @Environment(\.look) private var look
  let active: HomeTab
  let marks: TabMarks
  /// Something lies over the page, which hides it from the reader. A bar of tabs has to be told, or a test still finds it.
  var isCovered = false
  let open: (HomeTab) -> Void

  var body: some View {
    HStack(spacing: 0) { ForEach(HomeTab.allCases, id: \.self, content: button) }
      .frame(minHeight: Sizes.tabs)
      .background(Colors.ground2.ignoresSafeArea(edges: .bottom))
      .overlay(alignment: .top) { look.colors.hairline.frame(height: 1) }
      .accessibilityElement(children: .contain)
      .accessibilityAddTraits(.isTabBar)
  }

  private func button(_ tab: HomeTab) -> some View {
    let isActive = tab == active, mark = mark(tab)
    return Button { open(tab) } label: {
      VStack(spacing: Sizes.tabIconGap) {
        icon(tab).resizable().frame(width: Sizes.tabIcon, height: Sizes.tabIcon)
        Text(verbatim: name(tab)).type(isActive ? Type.tabLabel.bold : Type.tabLabel).lineLimit(1).fixedSize()
      }
      .foregroundStyle(isActive ? look.colors.accentSign : look.colors.textQuiet)
      .frame(maxWidth: .infinity, minHeight: Sizes.tabs)
      .overlay(alignment: .top) { // as far from the middle as it is drawn, however wide the phone is
        TabCount(mark: mark).frame(width: 0, alignment: .leading)
          .offset(x: Sizes.tabMarkLeft - Sizes.screenWidth / CGFloat(2 * HomeTab.allCases.count), y: Sizes.tabMarkTop)
      }
      .overlay(alignment: .top) { if isActive { look.colors.accentSign.frame(height: Sizes.tabActiveLine) } }
      .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .accessibilityLabel(Text(said: name(tab)))
    .accessibilityValue(Text(said: said(mark)))
    .accessibilityAddTraits(isActive ? .isSelected : [])
    .outOfReach(if: isCovered)
    .accessibilityShowsLargeContentViewer { Label { Text(verbatim: name(tab)) } icon: { icon(tab) } }
  }

  /// On a tab the yellow count is of all that is new, not only of mentions.
  private func said(_ mark: Mark) -> String {
    switch mark {
    case .none: ""
    case .new(let count), .mention(let count): Words.layoutRowNew(n: count)
    }
  }

  private func mark(_ tab: HomeTab) -> Mark {
    switch tab {
    case .messages: marks.messages
    case .activity: marks.activity
    case .home, .you: .none
    }
  }

  private func name(_ tab: HomeTab) -> String {
    switch tab {
    case .home: Words.homeTab()
    case .messages: Words.searchGroup()
    case .activity: Words.activityTitle()
    case .you: Words.workspaceGroupYou()
    }
  }

  private func icon(_ tab: HomeTab) -> Image {
    switch tab {
    case .home: Icons.home
    case .messages: Icons.messages
    case .activity: Icons.bell
    case .you: Icons.you
    }
  }
}
