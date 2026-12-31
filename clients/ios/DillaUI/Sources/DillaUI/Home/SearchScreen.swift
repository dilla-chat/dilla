import ScreenModels
import SwiftUI

/// Channels, people and messages that this phone holds.
struct SearchScreen: View {
  @Environment(\.look) private var look
  let state: SearchState
  let send: (SearchAction) -> Void

  /// So many rows high the page has to be under the field, for the filters, the foot and a few of them. Else these scroll with the rows.
  private var rows: Int { look.isLarge ? 9 : 6 }

  var body: some View {
    VStack(spacing: 0) {
      HStack(spacing: Sizes.rowPreviewGap) {
        SearchField(label: Words.signalSettingsKeyboardSearch(), query: state.query) { send(.search($0)) }
        TextButton(title: Words.adminCancel()) { send(.cancel) }.padding(.horizontal, Sizes.fieldPadding).fixedSize()
      }
      .padding(.leading, Sizes.marginRow).padding(.trailing, Sizes.rowPreviewGap).padding(.vertical, Sizes.searchHeaderPadding)
      GeometryReader { space in page(isLow: space.size.height < Sizes.foundRow * CGFloat(rows)) }
    }
    .background { Colors.ground.ignoresSafeArea() }
    .modifier(Told(state: state, instead: instead))
  }

  /// What stands in the place of the rows.
  private var instead: String? { state.isTooLong ? Words.g5ThisSearchTextIsToo() : state.foundNothing ? Words.searchEmpty(query: state.query.trimmed.isolated) : nil }

  @ViewBuilder private func page(isLow: Bool) -> some View {
    VStack(spacing: 0) {
      if !isLow { scopes }
      if let instead {
        CentredPage {
          if isLow { scopes }
          EmptyNote(icon: Icons.search, title: instead, text: state.isTooLong ? Words.searchNote() : state.since.map { Words.g5ThisPhoneHoldsMessagesSince(date: $0) } ?? Words.searchNote())
        }
      } else {
        StillList(rows: lines(isLow: isLow), padding: 0, about: "\(state.query.trimmed) \(state.scopes.firstIndex(of: state.scope) ?? 0)", content: line).scrollDismissesKeyboard(.interactively)
        if !isLow { note }
      }
    }
  }

  private var scopes: some View {
    Filters(choices: state.scopes, chosen: state.scope, word: \.word) { send(.choose($0)) }
      .padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.rowPreviewGap).frame(maxWidth: .infinity, alignment: .leading)
      .overlay(alignment: .bottom) { look.colors.hairline.frame(height: 1) }
  }
  private var note: some View { Quiet(text: Words.searchNote()) }

  /// The three groups, under a word on messages that are on their way or did not come. Before something is typed there is none of it.
  private func lines(isLow: Bool) -> [Line] {
    var all: [Line] = isLow ? [.scopes(state.scopes, state.scope)] : []
    if state.asks {
      let answer = state.messages, query = state.query
      if answer.stage == .searching { all.append(.searching) }
      if answer.stage == .failed { all.append(.failed) }
      if !state.channels.isEmpty { all += [.label(.channels)] + state.channels.map { .channel($0, query) } }
      if !state.people.isEmpty { all += [.label(.people)] + state.people.map { .person($0, query) } }
      if !answer.hits.isEmpty { all += [.label(.messages)] + answer.hits.map { .hit($0, query) } }
      if answer.stage == .ended && answer.hits.count >= SearchState.most { all.append(.most) }
    }
    if isLow { all.append(.note) }
    return all
  }

  @ViewBuilder private func line(_ line: Line) -> some View {
    switch line {
    case .scopes: scopes
    case .searching:
      HStack(spacing: Sizes.connectionGap) {
        Spinner()
        Text(verbatim: Words.searchLoading()).type(Type.interfaceLarge).foregroundStyle(look.colors.textQuiet)
      }
      .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.rowGap)
    case .failed:
      BannerView(kind: .error, text: Words.searchFailed(), button: (Words.j1TryAgain(), { send(.tryAgain) }), saysItself: false).padding(.top, Sizes.bannerMarginTop).padding(.horizontal, Sizes.marginBanner)
    case .label(let group): GroupLabel(text: group.word).padding(.horizontal, Sizes.marginRow).padding(.top, Sizes.groupLabelPaddingTop).padding(.bottom, Sizes.groupLabelPaddingBottom)
    case .channel(let channel, let query): FoundRow(name: channel.name, beside: channel.server, query: query, hasSign: !channel.isVoice) { send(.openChannel(id: channel.id)) }
    case .person(let person, let query): FoundRow(name: person.name, beside: "@\(person.handle)", query: query) { send(.openPerson(id: person.id)) }
    case .hit(let hit, let query): HitRow(hit: hit, query: query) { send(.openMessage(id: hit.id)) }
    case .most: Quiet(text: Words.g5TheNewestNAreShown(n: SearchState.most))
    case .note: note
    }
  }
}

private struct Quiet: View {
  @Environment(\.look) private var look
  let text: String

  var body: some View {
    Text(verbatim: text).type(Type.interface).foregroundStyle(look.colors.textQuiet).fixedSize(horizontal: false, vertical: true)
      .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.foundRowGap)
  }
}

private enum Group: Hashable, Sendable {
  case channels, people, messages
  var word: String {
    switch self {
    case .channels: Words.searchGroupChannels()
    case .people: Words.searchGroupPeople()
    case .messages: Words.searchGroup()
    }
  }
}

/// What stands in the list, each with the text that it was found for.
private enum Line: Equatable, Identifiable {
  case scopes([SearchScope], SearchScope)
  case searching, failed, most, note
  case label(Group)
  case channel(FoundChannel, String)
  case person(Person, String)
  case hit(Hit, String)

  enum Key: Hashable, Sendable { case scopes, searching, failed, most, note, label(Group), row(Group, RemoteId) }
  var id: Key {
    switch self {
    case .scopes: .scopes
    case .searching: .searching
    case .failed: .failed
    case .most: .most
    case .note: .note
    case .label(let group): .label(group)
    case .channel(let channel, _): .row(.channels, channel.id)
    case .person(let person, _): .row(.people, person.id)
    case .hit(let hit, _): .row(.messages, hit.id)
    }
  }
}

extension SearchScope {
  fileprivate var word: String {
    switch self {
    case .everywhere: Words.g5Everywhere()
    case .channel(_, let name): Words.g5InChannel(channel: name.isolated)
    case .directMessages: Words.g5DirectMessages()
    case .thisConversation: Words.gInThisConversation()
    }
  }
}

/// What a reader hears of the search: that it goes on, and once how much it found, or what the page says instead, or that it
/// failed: the banner of that may not be on the screen.
private struct Told: ViewModifier {
  private struct Moment: Equatable {
    let query: String
    let scope: SearchScope
    let stage: SearchAnswer.Stage
    let instead: String?
  }
  @Environment(\.announce) private var announce
  @State private var last: String?
  let state: SearchState
  let instead: String?

  func body(content: Content) -> some View {
    // Not when a row goes later: the moment is the same.
    content.onChange(of: Moment(query: state.query.trimmed, scope: state.scope, stage: state.messages.stage, instead: instead), initial: true) {
      let words = instead ?? (!state.asks ? nil : state.messages.stage == .failed ? Words.searchFailed() : state.messages.stage == .searching ? Words.searchLoading() : Words.settingsRedesignSearchResultsOther(n: state.found))
      if let words, words != last { announce(words.plain, .usual) }
      last = words
    }
  }
}
