import ScreenModels
import SwiftUI

/// The channels of one server.
struct HomeScreen: View {
  @Environment(\.look) private var look
  let state: HomeState
  let send: (HomeAction) -> Void

  var body: some View {
    page.withSheet(isOpen: state.sheet != nil, kind: state.sheet?.kind ?? 0, onClose: { if state.sheet?.isBusy == false { send(.closeSheet) } }) {
      if let sheet = state.sheet { HomeSheetView(sheet: sheet, send: send) }
    }
  }

  private var page: some View {
    let isOpen = state.servers != nil, openServers = { send(isOpen ? .closeServers : .openServers) }
    return VStack(spacing: 0) {
      if let line = state.connection { ConnectionLineView(line: line) }
      if let server = state.server {
        HomeHeader(name: server.name, mentionsElsewhere: server.mentionsElsewhere, line: line(of: server), isLive: state.rows != .loading && state.rows != .failed, isOpen: isOpen, openServers: openServers, search: isOpen ? nil : { send(.search) })
      } else if case .noServer(let instance, let handle) = state.rows {
        HomeHeader(name: Words.settingsRedesignAboutGroupDilla(), mentionsElsewhere: 0, line: Words.a4InstanceName(instance: instance.shown.isolated, name: handle.isolated), isLive: false, isOpen: isOpen, openServers: openServers, search: nil)
      }
      ZStack(alignment: .top) {
        // Nothing below the open list is read or pressed.
        channels.accessibilityElement(children: .contain).accessibilityHidden(isOpen)
        if let servers = state.servers { ServerMenu(state: servers, send: send) }
      }
    }
    .background { Colors.ground.ignoresSafeArea() }
    // Of the whole page: a reader who opened the list is still at the header, beside it.
    .accessibilityElement(children: .contain).accessibilityAction(.escape) { if isOpen { send(.closeServers) } }
    .announced(state.connection)
  }

  private var channels: some View {
    VStack(spacing: 0) {
      banner.padding(.top, Sizes.bannerMarginTop).padding(.horizontal, Sizes.marginBanner)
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
      TabsBar(active: .home, marks: state.tabs, isCovered: state.servers != nil) { send(.tab($0)) }
    }
  }

  /// One at a time, the graver one: a notice says why the list did not come, and a removal waits until that is over.
  @ViewBuilder private var banner: some View {
    let failed = state.rows == .failed, tryAgain = failed ? (title: Words.j1TryAgain(), action: { send(.tryAgain) }) : nil
    switch state.notice {
    case .appTooOld: BannerView(kind: .error, text: Words.shellBannerClientTooOld(), button: tryAgain)
    case .instanceTooOld: BannerView(kind: .error, text: Words.shellBannerInstanceTooOld(), button: tryAgain)
    case nil:
      if failed {
        BannerView(kind: .error, text: Words.shellBannerUnreachable(), button: tryAgain)
      } else if let server = state.removedFrom {
        BannerView(kind: .news, text: Words.removedNotice(server: server.isolated), button: (Words.shellBannerDismiss(), { send(.closeRemoved) }))
      }
    }
  }

  private func line(of server: ServerHead) -> String? {
    if state.rows == .loading { return Words.c1LoadingChannels() }
    if let handle = server.writesAs { return Words.cAsName(name: handle.isolated) }
    if state.rows == .failed { return nil }
    return ServerCount(online: server.online, inVoice: server.inVoice).words
  }

  @ViewBuilder private var list: some View {
    switch state.rows {
    case .loading: 
      // Under the server's name it stands already that they are loading.
      ScrollView { ChannelSkeleton().padding(.top, Sizes.listPadding) }.scrollDisabled(true).accessibilityHidden(state.server != nil)
    case .failed: Color.clear // the banner says it
    case .noServer: NoServer { send(.joinServer) }
    case .ready(let rows):
      ScrollView {
        LazyVStack(spacing: 0) { ForEach(rows, content: row) }.padding(.top, Sizes.listPadding).padding(.horizontal, Sizes.listPadding)
      }
      .id(state.server?.id) // another server begins at its top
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
