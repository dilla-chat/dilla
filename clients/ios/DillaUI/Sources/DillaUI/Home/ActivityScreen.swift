import ScreenModels
import SwiftUI

/// Mentions, direct messages that are not read, and missed calls.
struct ActivityScreen: View {
  @Environment(\.look) private var look
  let state: ActivityState
  let send: (ActivityAction) -> Void

  var body: some View {
    VStack(spacing: 0) {
      if let line = state.connection { ConnectionLineView(line: line) }
      TabHeader(title: Words.activityTitle(), type: Type.heading, line: Words.g4ActivityMentionsUnreadDirectMessagesAnd())
      content.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
      if let bar = state.callBar { CallBarView(bar: bar) { send(.openCall) } mute: { send(.toggleMute) } leave: { send(.leaveCall) }.transition(look.reducedMotion ? .identity : .move(edge: .bottom)) }
      TabsBar(active: .activity, marks: state.tabs) { send(.tab($0)) }
    }
    .background { Colors.ground.ignoresSafeArea() }
    .announced(state.connection)
    .magicTapMutes(state.callBar) { send(.toggleMute) }
  }

  @ViewBuilder private var content: some View {
    switch state.fresh {
    case .loading:
      ScrollView {
        RowSkeleton(count: 8).padding(.top, Sizes.listPadding)
          .accessibilityElement(children: .ignore).accessibilityLabel(Text(said: Words.g4LoadingActivity()))
      }
      .scrollDisabled(true)
    case .failed:
      BannerView(kind: .error, text: Words.shellBannerUnreachable(), button: (Words.j1TryAgain(), { send(.tryAgain) })).padding(.top, Sizes.bannerMarginTop).padding(.horizontal, Sizes.marginBanner)
    case .ready where state.isEmpty:
      CentredPage { EmptyNote(icon: Icons.bell, title: Words.activityEmptyTitle(), text: Words.g4MentionsDirectMessagesAndMissed()) }
    case .ready(let fresh): StillList(rows: lines(fresh), padding: 0, content: line)
    }
  }

  /// From the top down. The label over what is new stays the first, whatever comes.
  private func lines(_ rows: [ActivityRow]) -> [Line] {
    let fresh = rows.eachOnce()
    var all: [Line] = fresh.isEmpty ? [] : [.new(fresh.count)] + fresh.map { .row($0, isNew: true) }
    let new = Set(fresh.map(\.id)), earlier = state.earlier.filter { !new.contains($0.id) }
    if !earlier.isEmpty { all += [.earlier] + earlier.map { .row($0, isNew: false) } }
    if state.older != .none { all.append(.older(isLoading: state.older == .loading)) }
    return all
  }

  @ViewBuilder private func line(_ line: Line) -> some View {
    switch line {
    case .new(let count): label(Words.g4ActivityNewN(n: count))
    case .earlier: label(Words.g4ActivityEarlier())
    case .row(.entry(let entry), let isNew): ActivityEntryRow(entry: entry, isNew: isNew) { send(.open(id: entry.id)) } callBack: { send(.callBack(id: entry.id)) }
    case .row(.gone(let id, let channel), let isNew): ActivityGoneRow(channel: channel, isNew: isNew) { send(.dismiss(id: id)) }
    case .older(let isLoading):
      TextButton(title: Words.g4ActivityShowOlder(), off: isLoading) { send(.showOlder) }
        .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.rowPreviewGap)
    }
  }

  private func label(_ text: String) -> some View {
    GroupLabel(text: text).padding(.horizontal, Sizes.marginRow).padding(.top, Sizes.groupLabelPaddingTop).padding(.bottom, Sizes.groupLabelPaddingBottom)
  }
}

private enum Line: Equatable, Identifiable {
  case new(Int)
  case earlier
  case row(ActivityRow, isNew: Bool)
  case older(isLoading: Bool)

  enum Key: Hashable, Sendable { case new, earlier, older, row(RemoteId) }
  var id: Key {
    switch self {
    case .new: .new
    case .earlier: .earlier
    case .row(let row, _): .row(row.id)
    case .older: .older
    }
  }
}
