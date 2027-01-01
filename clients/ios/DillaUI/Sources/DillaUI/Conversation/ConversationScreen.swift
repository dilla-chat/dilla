import ScreenModels
import SwiftUI

extension ConversationState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<ConversationState, InConversation>) -> some View {
    Observed(model: model) { state, send in ConversationScreen(state: state) { send(InConversation(state.id, $0)) }.id(state.id) }
  }
}

/// What people have written, and the field to write in.
struct ConversationScreen: View {
  @Environment(\.look) private var look
  let state: ConversationState
  let send: (ConversationAction) -> Void
  /// Whoever has begun to write is led nowhere any more.
  @State private var hasWritten = false

  var body: some View {
    let sheet = state.shownSheet
    page(isHeld: sheet != nil).magicTapMutes(state.callBar) { send(.toggleMute) }.withSheet(isOpen: sheet != nil, kind: sheet?.kind ?? 0, onClose: { send(.closeSheet) }) {
      if let sheet { ConversationSheetView(sheet: sheet, send: send).environment(\.sheetOffersClose, true) }
    }
  }

  private func page(isHeld: Bool) -> some View {
    VStack(spacing: 0) {
      if let line = state.connection { ConnectionLineView(line: line) }
      header
      Messages(state: state, mayLead: !hasWritten, send: send).frame(maxWidth: .infinity, maxHeight: .infinity)
        .overlay(alignment: .top) { NewsHost(news: state.news, open: { send(.openNews(id: $0)) }, gone: { send(.newsGone(id: $0)) }) }
        .clipped()
        .accessibilityElement(children: .contain)
      if let bar = state.callBar { CallBarView(bar: bar) { send(.openCall) } mute: { send(.toggleMute) } leave: { send(.leaveCall) }.transition(look.reducedMotion ? .identity : .move(edge: .bottom)) }
      if state.field.waitsToBeLetIn && !state.content.isEmpty {
        BannerView(kind: .news, text: Words.s42WaitingThisPhoneIsWaitingTo(), detail: Words.s42WaitingItRejoinsByItselfNobody(), waits: true).padding(.horizontal, Sizes.marginBanner).padding(.bottom, Sizes.composerGap)
          // Whole: the conversation gives way. Where even that is not enough, part (e) lets what stands over the field scroll.
          .fixedSize(horizontal: false, vertical: true)
      }
      if state.content.hasField {
        MessageField(state: state.field, isHeld: isHeld, isWhySaid: state.content.isWaitingForUpdate) { action in
          hasWritten = true
          send(.field(action))
        }
      }
    }
    .background { Colors.ground.ignoresSafeArea() }
    .announced(state.connection)
    .modifier(HeardMessages(content: state.content, field: state.field))
  }

  private var header: some View {
    PhoneHeader(state: state.header, backName: state.place.backName, callName: state.place.callName, back: { send(.back) }) { button in
      switch button {
      case .threads: send(.openThreads)
      case .info, .conversationInfo: send(.openInfo)
      case .call: send(.call)
      }
    }
  }
}

extension ConversationContent {
  /// What is told of the first load, each once.
  fileprivate var waits: String? {
    switch self {
    case .loading(let slow): slow ? Words.s41CheckingWithTheServer() : Words.shellLogLoading()
    default: nil
    }
  }
}

extension ConversationContent {
  /// Where nothing can be written, there is no field: refused, or not passed.
  fileprivate var hasField: Bool {
    switch self {
    case .failed(.refused), .failed(.didNotPass): false
    default: true
    }
  }

  /// The page says what it waits for.
  fileprivate var isWaitingForUpdate: Bool { if case .waitsForUpdate = self { true } else { false } }

  /// Nothing of it stands on this phone.
  fileprivate var isEmpty: Bool { if case .rows(let rows) = self { rows.rows.isEmpty && rows.joinedLater } else { true } }
}

extension FieldState {
  fileprivate var waitsToBeLetIn: Bool { self == .closed(.waitsToBeLetIn) }
}

extension ConversationState {
  /// Of somebody who has left nobody knows how they are, and nobody can call them, whatever the place still says.
  fileprivate var header: HeaderState {
    guard case .closed(.hasLeft) = field, case .dm(let person, _) = place else { return place.header }
    return HeaderState(title: person.name, line: "@\(person.handle)", person: Person(id: person.id, name: person.name, handle: person.handle, initials: person.initials, picture: person.picture, isBot: person.isBot), buttons: [.conversationInfo])
  }
}

extension ConversationPlace {
  fileprivate var header: HeaderState {
    switch self {
    case .channel(let name, let server, let members): HeaderState(title: name, isChannel: true, line: server, members: members, buttons: [.threads, .info])
    case .dm(let person, let about): HeaderState(title: person.name, line: about, person: person, buttons: [.call, .conversationInfo])
    case .group(let title, let people): HeaderState(title: title, line: Words.settingsRedesignSafetyCountOther(n: people), buttons: [.call, .conversationInfo], isConversation: true)
    }
  }
  fileprivate var backName: String { if case .channel(_, let server, _) = self { Words.dAChannelBackToServer(server: server) } else { Words.dEABackToMessages() } }
  fileprivate var callName: String? {
    switch self {
    case .channel: nil
    case .dm(let person, _): Words.dEACallName(name: person.name)
    case .group(let title, _): Words.dEACallName(name: title)
    }
  }
}

private struct Messages: View {
  let state: ConversationState
  let mayLead: Bool
  let send: (ConversationAction) -> Void
  /// Whether something else stood here before the rows: then they come in softly.
  @State private var hasWaited = false

  var body: some View {
    if case .rows(let content) = state.content, !(content.rows.isEmpty && content.joinedLater) {
      MessageList(place: state.place, content: content, hasNews: state.news != nil, typing: state.seenTyping, mayLead: mayLead, comesIn: hasWaited, send: send)
    } else {
      VStack(spacing: 0) {
        nothing.frame(maxHeight: .infinity)
        TypingRoom(typing: state.seenTyping)
      }
    }
  }

  @ViewBuilder private var nothing: some View {
    switch state.content {
    case .loading(slow: false): CentredPage { WaitingLine() }.onAppear { hasWaited = true }
    case .loading(slow: true): CentredPage { EmptyNote(isWaiting: true, title: Words.s41CheckingWithTheServer(), text: Words.s41ThisIsTakingLongerThan()) }.onAppear { hasWaited = true }
    case .waitsForConnection:
      CentredPage { EmptyNote(title: Words.shellLogWaiting(), text: isOpen ? Words.d1MessagesShowAsSoonAs() : Words.d1MessagesShowOnceChecked()) }.onAppear { hasWaited = true }
    case .failed(.refused):
      CentredPage { EmptyNote(icon: Icons.refused, title: Words.d1RefusedInstanceRefusedTheMessages(instance: host), text: Words.d1RefusedTryingAgainDoesNotChange(server: server, channel: channel)) }
        .onAppear { hasWaited = true }
    case .failed(.didNotPass):
      CentredPage {
        EmptyNote(
          icon: Icons.report, ink: Colors.warn, title: Words.d1NotPassedTheseMessagesDidNotPass(),
          text: Words.d1NotPassedDillaChecksWhatInstance(instance: host, channel: channel), more: Words.d1NotPassedIfItStaysLikeThis(),
          button: (Words.j1ContactTheHost(), { send(.openInfo) }))
      }
      .onAppear { hasWaited = true }
    case .failed(.couldNotLoad(let canTryAgain)):
      CentredPage {
        EmptyNote(title: Words.d1NotLoadedTheMessagesCouldNotBe(), text: Words.d1NotLoadedYouCanWriteNowIt(), button: canTryAgain ? (Words.j1TryAgain(), { send(.tryAgain) }) : nil)
      }
      .onAppear { hasWaited = true }
    case .waitsForUpdate(let instance, let old):
      // As on Android: what is too old above, with its details; what waits in the middle.
      VStack(spacing: 0) {
        BannerView(
          kind: .warning, text: old == .app ? Words.shellBannerClientTooOld() : Words.shellBannerInstanceTooOld(), button: (Words.s43Details(), { send(.openUpdate) }))
          .padding(.horizontal, Sizes.marginBanner).padding(.top, Sizes.bannerMarginTop).fixedSize(horizontal: false, vertical: true)
        CentredPage {
          EmptyNote(isWaiting: true, title: Words.s43WaitingForAnUpdate(), text: old == .app ? Words.s43YourDirectMessagesStayReadable() : Words.s43MessagesShowOnceInstanceIs(instance: instance.isolated))
        }
      }
      .onAppear { hasWaited = true }
    case .rows where state.field == .closed(.waitsToBeLetIn):
      // The desktop's words of rejoining; the field says when one can write again.
      CentredPage { EmptyNote(isWaiting: true, title: Words.s42WaitingThisPhoneIsWaitingTo(), text: "\(Words.s42WaitingItRejoinsByItselfNobody()) \(Words.d1WaitingMessagesShowWhenItIs())") }
    case .rows:
      CentredPage { EmptyNote(title: Words.shellLogEmptyMade(), text: Words.d1MessagesSentBeforeThisDevice()) }
    }
  }

  private var isOpen: Bool { if case .open = state.field { true } else { false } }
  private var host: String { state.id.instance.shown.isolated }
  private var channel: String {
    switch state.place {
    case .channel(let name, _, _): name.isolated
    case .dm(let person, _): person.name.isolated
    case .group(let title, _): title.isolated
    }
  }
  private var server: String { if case .channel(_, let server, _) = state.place { server.isolated } else { host } }
}

/// Between the list and what stands over the field. The list gives it its room.
struct TypingRoom: View {
  @Environment(\.look) private var look
  let typing: Typing?

  var body: some View {
    ZStack { if let typing { TypingLine(typing: typing).transition(.opacity) } }.animation(Motion.typingLine.animation(look), value: typing == nil)
  }
}

/// Who writes. A long name would push out what the line says.
struct TypingLine: View {
  @Environment(\.look) private var look
  private static let mostOfName = 24
  let typing: Typing

  var body: some View {
    Text(ours: words).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
      .frame(maxWidth: .infinity, minHeight: Sizes.typingLineHeight, alignment: .leading).padding(.horizontal, Sizes.marginRow)
  }

  private var words: String {
    switch typing {
    case .one(let name): Words.typingOne(name: name.plain.cut(to: Self.mostOfName).isolated)
    case .many: Words.typingMany()
    }
  }
}

/// Tells whoever hears the page what others write and what failed, once and as it comes, and that a start goes on. It stands around the page and not in the list, and
/// lives through the page without messages.
private struct HeardMessages: ViewModifier {
  @Environment(\.announce) private var announce
  @State private var hearing = Hearing()
  @State private var failing = Failing()
  @State private var wasOut = false
  let content: ConversationContent
  let field: FieldState

  func body(content page: Content) -> some View {
    page
      .onChange(of: rows, initial: true) {
        guard let rows else { return }
        switch hearing.after(rows) {
        case nil: break
        case .one(let author, let excerpt): announce(excerpt.written(by: author).plain, .usual)
        case .many(let count): announce(Words.i1NNewMessages(n: count), .usual)
        }
        switch failing.after(rows) {
        case 0: break
        case 1: announce(Words.shellMessageFailed(), .usual)
        case let count: announce(Words.s48NFailed(n: count), .usual)
        }
      }
      .onChange(of: field.stands, initial: true) { _, now in
        // For that waiting only: whoever is stopped for another reason later was not out.
        if now == .out { wasOut = true } else if now == .open, wasOut {
          wasOut = false
          announce(Words.s42WaitingThisPhoneIsBackIn(), .usual)
        }
      }
      .onChange(of: content.waits, initial: true) { if let waits = content.waits { announce(waits, .usual) } }
  }

  private var rows: [ConversationRow]? { if case .rows(let content) = content { content.rows } else { nil } }
}

extension FieldState {
  fileprivate enum Stands { case open, out, closed }
  fileprivate var stands: Stands { if case .open = self { .open } else { waitsToBeLetIn ? .out : .closed } }
}

extension ConversationState {
  /// A sheet that has nothing left to be about is not drawn: the emoji for a message that cannot be reacted to any more.
  var shownSheet: ConversationSheet? {
    guard case .pickEmoji(let id, _) = sheet else { return sheet }
    guard case .rows(let content) = content else { return nil }
    let message = content.rows.lazy.compactMap { if case .message(let message) = $0, message.id == id { message } else { nil } }.first
    return message?.actions.contains(.react) == true ? sheet : nil
  }
}

private struct ConversationSheetView: View {
  let sheet: ConversationSheet
  let send: (ConversationAction) -> Void

  var body: some View {
    let close = { send(.closeSheet) }
    switch sheet {
    case .attach(let cameraIsOpen): AttachSheet(choose: { send(.attach($0)) }, openSettings: cameraIsOpen ? nil : { send(.openSettings) }, onClose: close)
    case .tooLarge(let file, let name, let size, let smaller):
      let title = Words.e3NameIsSize(name: name.fileName.isolated, size: size), leaves = SheetAction(title: Words.e3DontSendIt(), action: close)
      if let smaller {
        Question(title: title, text: "\(Words.shellTrayOverLimitToast()). \(Words.e3ASmallerVersionLooksLess())", main: SheetAction(title: Words.e3SendASmallerVersionAbout(size: smaller)) { send(.sendSmaller(file: file)) }, other: leaves, onCancel: close)
      } else {
        Question(title: title, text: Words.shellTrayOverLimitToast(), main: leaves, hasOneAnswer: true, onCancel: close)
      }
    case .pickEmoji(_, let state): EmojiPicker(state: state, canGrow: true, onAction: { send(.ofEmoji($0)) }, onClose: close)
    }
  }
}
