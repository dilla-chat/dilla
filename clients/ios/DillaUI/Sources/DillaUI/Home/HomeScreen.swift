import ScreenModels
import SwiftUI

/// The channels of one server.
struct HomeScreen: View {
  @Environment(\.look) private var look
  let state: HomeState
  let send: (HomeAction) -> Void

  var body: some View {
    VStack(spacing: 0) {
      if let line = state.connection { ConnectionLineView(line: line) }
      if let server = state.server {
        HomeHeader(name: server.name, mentionsElsewhere: server.mentionsElsewhere, line: line(of: server), isLive: state.rows != .loading, openServers: { send(.openServers) }, search: { send(.search) })
      }
      if case .channelGone(let channel) = state.notice {
        BannerView(kind: .news, text: Words.cYouCanNoLongerSee(channel: channel.isolated)).padding(.top, Sizes.bannerMarginTop).padding(.horizontal, Sizes.marginBanner)
      }
      list.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
      if let bar = state.callBar { CallBarView(bar: bar) { send(.openCall) } mute: { send(.toggleMute) } leave: { send(.leaveCall) }.transition(look.reducedMotion ? .identity : .move(edge: .bottom)) }
      TabsBar(active: .home, marks: state.tabs) { send(.tab($0)) }
    }
    .background { Colors.ground.ignoresSafeArea() }
    .announced(state.connection)
  }

  private func line(of server: ServerHead) -> String? {
    if case .signedInAs(let handle) = state.notice { return Words.cAsName(name: handle.isolated) }
    if state.rows == .loading { return Words.c1LoadingChannels() }
    if state.rows == .failed { return nil }
    return "\(Words.layoutSidebarOnline(n: server.online)) · \(Words.layoutSidebarInVoice(n: server.inVoice))"
  }

  @ViewBuilder private var list: some View {
    switch state.rows {
    case .loading: ScrollView { ChannelSkeleton().padding(.top, Sizes.listPadding) }.scrollDisabled(true)
    case .failed:
      ScrollView {
        VStack(spacing: Sizes.emptyMarkBelow) {
          Text(verbatim: Words.shellBannerUnreachable()).type(Type.body).foregroundStyle(Colors.text).multilineTextAlignment(.center)
          SmallButton(title: Words.j1TryAgain()) { send(.tryAgain) }
        }
        .padding(Sizes.emptyPadding).frame(maxWidth: .infinity)
      }
    case .ready(let rows):
      ScrollView {
        LazyVStack(spacing: 0) { ForEach(rows, content: row) }.padding(.top, Sizes.listPadding).padding(.horizontal, Sizes.listPadding)
      }
    }
  }

  @ViewBuilder private func row(_ row: HomeRow) -> some View {
    switch row {
    case .channel(let channel):
      ChannelRowView(row: channel) { send(.openChannel(id: channel.id)) } actions: { send(.channelActions(id: channel.id)) } markRead: { send(.markRead(id: channel.id)) }
    case .voice(let voice): VoiceRowView(row: voice, isLive: state.connection == nil) { send(.openVoice(id: voice.id)) } actions: { send(.channelActions(id: voice.id)) }
    case .category(let category): CategoryRowView(row: category) { send(.toggleCategory(id: category.id)) }
    }
  }
}
