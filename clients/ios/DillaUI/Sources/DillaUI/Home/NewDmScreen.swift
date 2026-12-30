import ScreenModels
import SwiftUI

/// Whom to write to: one opens a conversation, more of them a group.
struct NewDmScreen: View {
  @Environment(\.look) private var look
  @State private var foot: CGFloat = 0
  @State private var field: CGFloat = 0
  @State private var room: CGFloat = 0
  /// What went wrong and the button.
  @State private var answer: CGFloat = 0
  /// Something went wrong, and nobody has typed since.
  @State private var isFresh = false
  @State private var place = ScrollPosition()
  let state: NewDmState
  let send: (NewDmAction) -> Void

  var body: some View {
    GeometryReader { space in
      // On its side beside a keyboard the list needs even the room of the line under the title.
      let isLowest = space.size.height < Sizes.memberRow * 5 && isList
      VStack(spacing: 0) {
        PhoneHeader(state: HeaderState(title: Words.shellDmsNew(), sentence: isLowest ? nil : hint), back: { send(.back) }) { _ in }
        content(hint: isLowest ? hint : nil).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
      }
    }
    .background { Colors.ground.ignoresSafeArea() }
  }

  private var isList: Bool { if case .ready = state.people { !state.isAlone && state.hasServer } else { false } }
  private var hint: String? {
    if !state.hasServer || state.isAlone { return nil }
    return state.people == .loading ? Words.membersLoading() : Words.shellDmsNewBody()
  }

  @ViewBuilder private func content(hint: String?) -> some View {
    switch state.people {
    case _ where !state.hasServer: CentredPage { EmptyNote(title: Words.shellNoServerTitle(), text: Words.a4JoinOneWithAnInvite()) }
    case _ where state.isAlone:
      CentredPage { Text(verbatim: Words.shellDmsAlone()).type(Type.interfaceLarge).foregroundStyle(look.colors.textQuiet).multilineTextAlignment(.center).padding(.horizontal, Sizes.emptyPadding) }
    case .loading: ScrollView { RowSkeleton(count: 8).padding(.top, Sizes.listPadding) }.scrollDisabled(true)
    case .failed:
      BannerView(kind: .error, text: Words.shellBannerUnreachable(), button: (Words.j1TryAgain(), { send(.tryAgain) })).padding(.top, Sizes.bannerMarginTop).padding(.horizontal, Sizes.marginBanner)
    case .ready(let people): GeometryReader { space in list(people.eachOnce(), hint: hint, isLow: space.size.height - field - foot < Sizes.pickPersonRow * (look.isLarge ? 4 : 2)) }
    }
  }

  /// The button stays under the list. Where that would leave no room for the rows, as beside a keyboard, it comes after them.
  private func list(_ people: [Pickable], hint: String?, isLow: Bool) -> some View {
    VStack(spacing: 0) {
      SearchField(label: Words.g2SearchMembers(), query: state.query, isOff: state.opening) { send(.search($0)) }
        .padding(EdgeInsets(top: hint == nil ? Sizes.rowGap : 0, leading: Sizes.marginRow, bottom: Sizes.chipGap, trailing: Sizes.marginRow))
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { field = $0 }
      ScrollViewReader { list in
        ScrollView {
          LazyVStack(alignment: .leading, spacing: 0) {
            if let hint { Text(verbatim: hint).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet).padding(.horizontal, Sizes.marginRow).padding(.bottom, Sizes.chipGap) }
            if people.isEmpty { NoMatch(query: state.query) }
            // each once: whoever gives them has seen to it, and counts them.
            ForEach(people) { one in
              PersonPick(person: one.person, isPicked: one.picked, isOff: state.opening || !one.picked && state.isFull) { send(.pick(id: one.id, on: !one.picked)) }
            }
            if isLow { measuredFoot.id(Foot.Place.foot) }
          }
        }
        .scrollPosition($place).scrollBounceBehavior(.basedOnSize).scrollDismissesKeyboard(.interactively)
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { room = $0 }
        .onChange(of: state.failure, initial: true) { isFresh = state.failure != nil }
        // What is found begins at the top, also for somebody who was at the end.
        .onChange(of: state.query) {
          isFresh = false
          place.scrollTo(edge: .top)
        }
        // Among the rows it may be out of sight, and it warns. Where it has no room beside the button, it begins at the top.
        .onChange(of: Wrong(failure: state.failure, foot: foot, answer: answer), initial: true) {
          guard isLow, isFresh, state.failure != nil else { return }
          list.scrollTo(Foot.Place.foot, anchor: UnitPoint(x: 0, y: foot > room ? min(1, (foot - Sizes.rowGap - answer) / (foot - room)) : 1))
        }
      }
      if !isLow { measuredFoot }
    }
  }

  /// The room is not in it: as a keyboard goes, whoever has gone back to the rows would be taken away from them.
  private struct Wrong: Equatable {
    let failure: NewDmFailure?
    let foot: CGFloat
    let answer: CGFloat
  }

  private var measuredFoot: some View { Foot(state: state, answer: $answer) { send(.start) }.onGeometryChange(for: CGFloat.self) { $0.size.height } action: { foot = $0 } }
}

/// Said as somebody types, too.
private struct NoMatch: View {
  @Environment(\.look) private var look
  let query: String

  var body: some View {
    let words = Words.settingsRedesignMembersNoMatch(query: query.isolated)
    Text(ours: words).type(Type.interfaceLarge).foregroundStyle(look.colors.textQuiet).frame(maxWidth: .infinity, alignment: .leading)
      .padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.rowGap).announced(words)
  }
}

private struct Foot: View {
  @Environment(\.look) private var look
  enum Place { case foot }
  let state: NewDmState
  @Binding var answer: CGFloat
  let start: () -> Void

  var body: some View {
    let isGroup = state.button == .startGroup
    VStack(alignment: .leading, spacing: Sizes.rowGap) {
      if state.hidesChosen { Text(verbatim: Words.g1NPicked(n: state.chosen)).type(Type.interface).foregroundStyle(Colors.textStrong) }
      Text(verbatim: Words.shellDmsGroupLimit(max: state.most)).type(Type.interface).foregroundStyle(look.colors.textQuiet)
      VStack(alignment: .leading, spacing: Sizes.rowGap) {
        if let failure = state.failure { ProblemLine(text: failure.words(isGroup: isGroup)) }
        WideButton(title: isGroup ? Words.shellDmsStartGroup() : Words.shellDmsOpen(), busy: state.opening, off: !state.canStart, action: start)
      }
      .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { answer = $0 }
    }
    .fixedSize(horizontal: false, vertical: true)
    .frame(maxWidth: .infinity, alignment: .leading)
    .padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.rowGap)
  }
}

extension NewDmFailure {
  /// "Try again" stands only where that can help and does no harm.
  fileprivate func words(isGroup: Bool) -> String {
    switch self {
    case .noAnswer: isGroup ? Words.g1NoAnswerYet() : Words.shellBannerUnreachable()
    case .cannotReceive: isGroup ? Words.g1OneCannotReceive() : Words.g1CannotReceive()
    case .tooMany: Words.g1TooMany()
    case .failed(let code): didNotWork(code) { Words.shellBannerCommandError(code: $0) }
    }
  }
}
