import ScreenModels
import SwiftUI

/// What was asked for by holding something, and the questions that follow.
struct HomeSheetView: View {
  let sheet: HomeSheet
  let send: (HomeAction) -> Void

  var body: some View {
    let close = { send(.closeSheet) }
    switch sheet {
    case .channel(let id, let name, let server, let isUnread, let muted, let notify):
      ActionSheet(title: Words.s413ChannelActions(), actions: read(id, isUnread) + [
        SheetAction(title: muted ? Words.cUnmute() : Words.androidMute()) { send(.mute(id: id, on: !muted)) },
        SheetAction(title: Words.c2Notify(), side: "›", value: notify.word) { send(.askNotify(id: id)) },
        SheetAction(title: Words.shellPinsOpen()) { send(.openPins(id: id)) },
        SheetAction(title: Words.messagesLinkCopy()) { send(.copyLink(id: id)) },
      ], onClose: close) { About(name: name, server: server) }
    case .server(let id, let name, let isUnread, let muted, let isOwner, let reachable):
      let leave = SheetAction(
        title: Words.settingsRedesignDangerLeave(server: name.isolated), detail: reachable ? Words.settingsRedesignDangerLeaveHint() : Words.c3CantBeReached(), isDanger: true, isOff: !reachable
      ) { send(.askLeave(id: id)) }
      ActionSheet(title: Words.createActions(), actions: read(id, isUnread) + [
        SheetAction(title: muted ? Words.cUnmute() : Words.signalSettingsMenuMuteServer()) { send(.mute(id: id, on: !muted)) },
        SheetAction(title: Words.c2Notify(), side: "›") { send(.askNotify(id: id)) },
      ] + (isOwner ? [] : [leave]), onClose: close) { About(name: name) } below: { if isOwner { YouOwn(server: name) } }
    case .notify(let id, let state, let failed): NotifySheet(state: state, failed: failed, choose: { send(.notify(id: id, $0)) }, onClose: close)
    case .leave(let id, let server, let state): LeaveSheet(server: server.isolated, state: state, leave: { send(.leave(id: id)) }, onClose: close)
    case .removeInstance(let instance, let state): RemoveSheet(host: instance.shown.isolated, state: state, remove: { send(.removeInstance(instance)) }, onClose: close)
    }
  }

  private func read(_ id: RemoteId, _ isUnread: Bool) -> [SheetAction] { isUnread ? [SheetAction(title: Words.shellChannelsMarkRead()) { send(.markRead(id: id)) }] : [] }
}

extension NotifyChoice? {
  /// In a line; without a choice it does as what is above it.
  var word: String {
    switch self {
    case nil: Words.notifyChannelDefault()
    case .all: Words.c2AllMessages()
    case .mentions: Words.c2MentionsOnly()
    case .nothing: Words.c2Nothing()
    }
  }
}

extension HomeSheet {
  /// What a person is asked or offered, whatever came of it so far.
  var kind: Int {
    switch self {
    case .channel: 0
    case .server: 1
    case .notify: 2
    case .leave: 3
    case .removeInstance: 4
    }
  }
}

/// What a sheet is about: a channel in its server, or a server alone.
struct About: View {
  @Environment(\.look) private var look
  let name: String
  var server: String?

  var body: some View {
    let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(spacing: 0))
    layout {
      Text(verbatim: server == nil ? name : "# \(name)").type(Type.interface.semibold).foregroundStyle(Colors.textStrong)
      if let server { Text(verbatim: look.isLarge ? server : " · \(server)").type(Type.interface).foregroundStyle(look.colors.textQuiet) }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
    .accessibilityElement(children: .ignore).accessibilityLabel(Text(said: [name, server].compactMap(\.self).joined(separator: " · "))).accessibilityAddTraits(.isStaticText)
    .padding(EdgeInsets(top: Sizes.chipGap, leading: Sizes.sheetRowPadding, bottom: Sizes.fieldGap, trailing: Sizes.sheetRowPadding))
  }
}

/// It stays open after a choice, so that a person sees what was chosen.
struct NotifySheet: View {
  @Environment(\.look) private var look
  let state: NotifyChoiceState
  let failed: String?
  let choose: (NotifyChoice?) -> Void
  let onClose: () -> Void

  var body: some View {
    BottomSheet(size: .small, title: Words.c2Notify(), titled: .spoken, mayGrow: true, onClose: onClose) {
      Text(verbatim: title.drawn).type(Type.large).foregroundStyle(Colors.text).accessibilityLabel(Text(said: title.name)).accessibilityAddTraits(.isHeader)
        .padding(EdgeInsets(top: Sizes.chipGap, leading: Sizes.sheetRowPadding, bottom: Sizes.fieldGap, trailing: Sizes.sheetRowPadding))
      if let failed { ProblemLine(text: didNotWork(failed) { Words.settingsErrorOther(code: $0) }).padding(.horizontal, Sizes.sheetRowPadding).padding(.bottom, Sizes.fieldGap) }
      if case .channel(_, let server, let choice, let ofServer) = state {
        PickRow(title: Words.signalSettingsMenuNotifyDefault(), detail: set(server.isolated, to: ofServer), isChosen: choice == nil) { choose(nil) }
      }
      if case .conversation(_, let choice, let ofPhone) = state {
        PickRow(title: Words.signalSettingsMenuNotifyDefault(), detail: NotifyChoice?.some(ofPhone).word, isChosen: choice == nil) { choose(nil) }
      }
      PickRow(title: Words.signalSettingsMenuNotifyAll(), isChosen: state.choice == .all) { choose(.all) }
      PickRow(title: Words.signalSettingsMenuNotifyMentions(), isChosen: state.choice == .mentions) { choose(.mentions) }
      PickRow(title: Words.signalSettingsMenuNotifyNothing(), isChosen: state.choice == .nothing) { choose(.nothing) }
      if case .channel = state {
        Text(verbatim: Words.c2OnThisIphoneChannelsNotify()).type(Type.interface).foregroundStyle(look.colors.textQuiet).fixedSize(horizontal: false, vertical: true)
          .padding(.top, Sizes.fieldGap).padding(.horizontal, Sizes.sheetRowPadding)
      }
    }
  }

  private var title: (drawn: String, name: String) {
    switch state {
    case .channel(let name, _, _, _): ("# \(name)", name)
    case .server(let name, _), .conversation(let name, _, _): (name, name)
    }
  }
  private func set(_ server: String, to choice: NotifyChoice) -> String {
    switch choice {
    case .all: Words.c2ServerIsSetToAll(server: server)
    case .mentions: Words.c2MidgardCrewIsSetTo(server: server)
    case .nothing: Words.c2ServerIsSetToNothing(server: server)
    }
  }
}

private var whatAnOwnerDoes: String { "\(Words.c2HandItToAnotherMember()) \(Words.c2BothAreDoneInThe())" }

/// In the place of leaving. The two sentences are one stop, and nothing to press.
private struct YouOwn: View {
  @Environment(\.look) private var look
  let server: String

  var body: some View {
    let title = Words.c2YouOwnServer(server: server.isolated)
    VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
      Text(ours: title).type(Type.interfaceLarge).foregroundStyle(Colors.text)
      Text(verbatim: whatAnOwnerDoes).type(Type.interface).foregroundStyle(look.colors.textQuiet)
    }
    .frame(maxWidth: .infinity, alignment: .leading)
    .padding(.horizontal, Sizes.sheetRowPadding).padding(.vertical, Sizes.dropdownPadding).frame(minHeight: Sizes.sheetAction)
    .overlay(alignment: .top) { look.colors.hairline.frame(height: 1) }
    .accessibilityElement(children: .ignore).accessibilityLabel(Text(said: title.plain)).accessibilityValue(Text(said: whatAnOwnerDoes)).accessibilityAddTraits(.isStaticText)
  }
}

/// One question whatever came of it, so that a reader stays at its button and is told what is new.
private struct LeaveSheet: View {
  @Environment(\.announce) private var announce
  let server: String
  let state: LeaveState
  let leave: () -> Void
  let onClose: () -> Void

  var body: some View {
    let isOwner = state == .owner, isUnknown = state == .noAnswer, leaving = state == .leaving
    let again = SheetAction(title: isUnknown ? Words.j1TryAgain() : leaving ? Words.cLeaving() : Words.androidLeave(), isDanger: !isUnknown, action: leave)
    Question(
      title: isOwner ? owns : Words.adminLeaveTitle(server: server), text: isOwner ? whatAnOwnerDoes : isUnknown ? Words.c2NoAnswerYet() : Words.adminLeaveBody(server: server),
      main: isOwner ? SheetAction(title: Words.i1Ok(), action: onClose) : again, other: isUnknown ? SheetAction(title: Words.shellLightboxClose(), action: onClose) : nil,
      wrong: wrong, busy: leaving ? .main : nil, hasOneAnswer: isOwner, onCancel: onClose
    )
    // What went wrong says itself.
    .onChange(of: state) {
      if isUnknown { announce(Words.c2NoAnswerYet(), .usual) }
      if isOwner { announce("\(owns) \(whatAnOwnerDoes)".plain, .usual) }
    }
  }

  private var owns: String { Words.c2YouOwnServer(server: server) }
  private var wrong: String? { if case .failed(let code) = state { didNotWork(code) { Words.adminLeaveErrorOther(code: $0) } } else { nil } }
}

private struct RemoveSheet: View {
  let host: String
  let state: RemoveState
  let remove: () -> Void
  let onClose: () -> Void

  var body: some View {
    let removing = state == .removing
    Question(
      title: Words.c3RemoveThisInstance(), text: Words.c3WhatThisPhoneHolds(host: host), main: SheetAction(title: removing ? Words.factorSettingsRemoveBusy() : Words.c3Remove(), isDanger: true, action: remove),
      wrong: wrong, busy: removing ? .main : nil, onCancel: onClose)
  }

  private var wrong: String? {
    switch state {
    case .asked, .removing: nil
    case .keyKept: Words.c3KeyWasNotDeleted(host: host)
    case .unfinished: Words.c3RemovalIsNotFinished()
    }
  }
}
