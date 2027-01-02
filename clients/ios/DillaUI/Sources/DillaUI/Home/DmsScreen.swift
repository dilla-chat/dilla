import ScreenModels
import SwiftUI

/// The conversations with people and groups.
struct DmsScreen: View {
  @Environment(\.look) private var look
  let state: DmsState
  let send: (DmsAction) -> Void

  var body: some View {
    page.magicTapMutes(state.callBar) { send(.toggleMute) }.withSheet(isOpen: state.sheet != nil, kind: state.sheet?.kind ?? 0, onClose: { send(.closeSheet) }) {
      if let sheet = state.sheet { DmSheetView(sheet: sheet, send: send) }
    }
  }

  private var page: some View {
    VStack(spacing: 0) {
      if let line = state.connection { ConnectionLineView(line: line) }
      TabHeader(title: Words.g5DirectMessages(), line: line, isLive: count != nil && state.online > 0, actions: [
        HeaderAction(name: Words.signalSettingsKeyboardSearch(), icon: Icons.searchHeader) { send(.search) }, HeaderAction(name: Words.shellDmsNew(), icon: Icons.compose) { send(.new) },
      ])
      conversations.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
      if let bar = state.callBar { CallBarView(bar: bar) { send(.openCall) } mute: { send(.toggleMute) } leave: { send(.leaveCall) }.transition(look.reducedMotion ? .identity : .move(edge: .bottom)) }
      TabsBar(active: .messages, marks: state.tabs) { send(.tab($0)) }
    }
    .background { Colors.ground.ignoresSafeArea() }
    .announced(state.connection)
  }

  private var count: Int? { if case .ready(let rows) = state.rows { rows.eachOnce().count } else { nil } }
  private var line: String? {
    if state.rows == .loading { return Words.g1LoadingConversations() }
    return count.map { state.online > 0 ? Words.g1MessagesNOnlineNConversations(online: state.online, conversations: $0) : Words.shellDmsCount(n: $0) }
  }

  @ViewBuilder private var conversations: some View {
    switch state.rows {
    // The header says that they are loading.
    case .loading: ScrollView { RowSkeleton(count: 8).padding(.top, Sizes.listPadding) }.scrollDisabled(true)
    case .failed:
      BannerView(kind: .error, text: Words.shellBannerUnreachable(), button: (Words.j1TryAgain(), { send(.tryAgain) })).padding(.top, Sizes.bannerMarginTop).padding(.horizontal, Sizes.marginBanner)
    case .ready(let rows) where rows.isEmpty:
      CentredPage { EmptyNote(title: Words.shellDmsEmpty(), text: Words.homeEmptyBody(), button: (Words.shellDmsNew(), { send(.new) })) }
    case .ready(let rows):
      StillList(rows: rows, padding: Sizes.rowPreviewGap) { row in
        DmRowView(row: row) { send(.open(id: row.id)) } actions: { send(.actions(id: row.id)) } markRead: { send(.markRead(id: row.id)) }
      }
    }
  }
}

extension DmSheet {
  fileprivate var kind: Int { if case .notify = self { 1 } else { 0 } }
}

private struct DmSheetView: View {
  let sheet: DmSheet
  let send: (DmsAction) -> Void

  var body: some View {
    let close = { send(.closeSheet) }
    switch sheet {
    case .actions(let id, let title, let isUnread, let muted, let notify):
      ActionSheet(title: Words.s413ConversationActions(), actions: (isUnread ? [SheetAction(title: Words.shellChannelsMarkRead()) { send(.markRead(id: id)) }] : []) + [
        SheetAction(title: muted ? Words.cUnmute() : Words.androidMute()) { send(.mute(id: id, on: !muted)) },
        SheetAction(title: Words.c2Notify(), side: "›", value: notify.word) { send(.askNotify(id: id)) },
      ], onClose: close) { About(name: title) }
    case .notify(let id, let state, let failed): NotifySheet(state: state, failed: failed, choose: { send(.notify(id: id, $0)) }, onClose: close)
    }
  }
}
