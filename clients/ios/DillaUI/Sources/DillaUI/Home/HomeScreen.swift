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
      } else if case .noServer(let instance, let handle) = state.rows {
        HomeHeader(name: Words.settingsRedesignAboutGroupDilla(), mentionsElsewhere: 0, line: Words.a4InstanceName(instance: instance.shown.isolated, name: handle.isolated), isLive: false, openServers: { send(.openServers) }, search: nil)
      }
      if case .channelGone(let channel) = state.notice {
        BannerView(kind: .news, text: Words.cYouCanNoLongerSee(channel: channel.isolated)).padding(.top, Sizes.bannerMarginTop).padding(.horizontal, Sizes.marginBanner)
      }
      Group {
        if state.hasGaps {
          WarningCard(title: Words.restoreGaps(), text: Words.b3YouCanUseDillaAs()) { send(.closeHistory) }
        } else if let restored = state.restored {
          RestoringCard(progress: restored, isShort: true)
        }
      }
      .padding(.top, Sizes.listPadding).padding(.horizontal, Sizes.marginBanner)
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
    case .loading: 
      // Under the server's name it stands already that they are loading.
      ScrollView { ChannelSkeleton().padding(.top, Sizes.listPadding) }.scrollDisabled(true).accessibilityHidden(state.server != nil)
    case .failed:
      ScrollView {
        VStack(spacing: Sizes.emptyMarkBelow) {
          Text(verbatim: Words.shellBannerUnreachable()).type(Type.body).foregroundStyle(Colors.text).multilineTextAlignment(.center)
          SmallButton(title: Words.j1TryAgain()) { send(.tryAgain) }
        }
        .padding(Sizes.emptyPadding).frame(maxWidth: .infinity)
      }
    case .noServer: NoServer { send(.joinServer) }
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

/// It stands in the middle, and scrolls where that is not room enough.
private struct NoServer: View {
  @Environment(\.look) private var look
  let join: () -> Void

  var body: some View {
    GeometryReader { space in
      ScrollView {
        VStack(spacing: 0) {
          Text(verbatim: Words.shellNoServerTitle()).type(Type.medium).foregroundStyle(Colors.text).accessibilityAddTraits(.isHeader)
          Text(verbatim: Words.a4JoinOneWithAnInvite()).type(Type.interfaceLarge).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.fieldGap)
          WideButton(title: Words.joinTitle(), action: join).padding(.top, Sizes.formButtonTop)
          Text(verbatim: Words.a4NewServerInTheDesktopApp()).type(Type.interface).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.fieldBelow)
        }
        .multilineTextAlignment(.center).padding(.horizontal, Sizes.emptyPadding).padding(.vertical, Sizes.listPadding)
        .frame(maxWidth: .infinity, minHeight: space.size.height)
      }
      .scrollBounceBehavior(.basedOnSize)
    }
  }
}
