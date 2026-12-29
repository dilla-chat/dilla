import ScreenModels
import SwiftUI

/// The servers of this phone, under the header, and what lies below them out of reach. A tap beside the list closes it, and so does the
/// header.
struct ServerMenu: View {
  @Environment(\.look) private var look
  let state: ServersState
  let send: (HomeAction) -> Void

  var body: some View {
    ZStack(alignment: .top) {
      // no role: a reader closes the list by the header, or with the escape gesture.
      look.colors.scrim.ignoresSafeArea(edges: [.horizontal, .bottom]).onTapGesture { send(.closeServers) }.accessibilityHidden(true)
      ServersDropdown(state: state) { send(.openServer(id: $0)) } actions: { send(.serverActions(id: $0)) } remove: { send(.askRemoveInstance($0)) } below: {
        look.colors.cardEdge.frame(height: 1).padding(Sizes.listPadding)
        AddRow(title: Words.joinTitle(), hint: Words.c1C3ServerByInvite(), isRound: true) { send(.joinServer) }
        AddRow(title: Words.c1C3ServerAddAnInstance(), hint: Words.c1C3ServerSignIn(), isRound: false) { send(.addInstance) }
        Text(verbatim: Words.c1C3ServerANewServerIsMade()).type(Type.interface).foregroundStyle(look.colors.textQuiet).fixedSize(horizontal: false, vertical: true)
          .padding(EdgeInsets(top: Sizes.listPadding, leading: Sizes.dropdownRowPadding, bottom: Sizes.rowPreviewGap, trailing: Sizes.dropdownRowPadding))
      }
      // It begins over the edge of the header, unless that is as low as with large text.
      .padding(.top, look.isLarge ? 0 : -(Sizes.dropdownOverlap + Sizes.dropdownRowPadding))
    }
    .accessibilityElement(children: .contain)
    .accessibilityLabel(Text(said: Words.c1C3ServerYourServers())).accessibilityIdentifier(NamedGroup.identifier)
    .accessibilityAction(.escape) { send(.closeServers) }
  }
}
