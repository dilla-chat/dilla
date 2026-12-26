import ScreenModels
import SwiftUI

/// One message with everything that hangs on it. For a screen reader the message is one stop, and all that can be done with it is
/// in that stop's list; files, a preview and what a message not sent offers follow as stops of their own.
struct MessageView: View {
  @Environment(\.look) private var look
  let message: MessageRow
  var swiped = false
  let onAction: (MessageAction) -> Void

  var body: some View {
    let canReply = message.actions.contains(.reply)
    VStack(alignment: .leading, spacing: 0) {
      if let quiet {
        Text(verbatim: quiet).italic().type(Type.interface).foregroundStyle(look.colors.textQuiet).frame(maxWidth: .infinity, alignment: .leading)
          .asOneStop(message, onAction)
      } else {
        told
      }
    }
    .padding(.horizontal, Sizes.marginRow).padding(.top, message.startsGroup && quiet == nil ? Sizes.messagePaddingTop : Sizes.messagePaddingBottom).padding(.bottom, Sizes.messagePaddingBottom)
    .background { if mentionsYou { Colors.tintWarn } }
    .overlay(alignment: .leading) { if mentionsYou && look.contrast { Colors.warn.frame(width: Sizes.mentionEdge) } }
    .contentShape(Rectangle())
    .onLongPressGesture { if !message.actions.isEmpty { onAction(.openActions) } }
    .swipe(Swipe(toTheRight: true), title: Words.shellMessageReply(), held: swiped, action: canReply ? { onAction(.act(.reply)) } : nil)
  }

  /// What is said in place of a text that is not there.
  private var quiet: String? {
    switch message.body {
    case .deleted: Words.shellMessageDeleted()
    case .unreadable: Words.shellMessageCannotRead()
    case .text, .blocked: nil
    }
  }

  private var spans: [Span]? {
    switch message.body {
    case .text(let spans), .blocked(.some(let spans)): spans
    case .deleted, .unreadable, .blocked(.none): nil
    }
  }

  private var mentionsYou: Bool { spans?.contains { if case .mention(_, true) = $0 { true } else { false } } ?? false }

  @ViewBuilder private var told: some View {
    VStack(alignment: .leading, spacing: 0) {
      if let reply = message.replyTo { ReplyLineView(reply: reply).padding(.bottom, Sizes.messagePaddingBottom) }
      if message.startsGroup { MessageHead(message: message).padding(.bottom, Sizes.messagePaddingBottom) }
      if let spans {
        if !spans.isEmpty { MessageText(spans: spans, onAction: onAction).frame(maxWidth: .infinity, alignment: .leading) }
      } else {
        Button { onAction(.showBlocked) } label: {
          Text(verbatim: Words.h2H3ReportBlockedMessageShow()).type(Type.interface).foregroundStyle(look.colors.textQuiet).frame(maxWidth: .infinity, minHeight: Sizes.touchTarget, alignment: .leading).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
      }
      if let state = message.state, !message.marks.contains(.notSent) { Text(verbatim: state).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.messageStateGap) }
    }
    .asOneStop(message, onAction)
    if message.marks.contains(.notSent) { notSent }
    if !message.files.isEmpty { FileCards(files: message.files) { onAction(.openFile(id: $0)) } save: { onAction(.saveFile(id: $0)) }.padding(.top, Sizes.attachmentGap) }
    if let preview = message.preview { LinkPreviewView(preview: preview) { onAction(.openLink($0)) }.padding(.top, Sizes.attachmentGap) }
    // The message's stop says them and offers them.
    if !message.reactions.isEmpty { ReactionChips(reactions: message.reactions) { onAction(.react(id: $0)) } more: { onAction(.moreReactions) }.accessibilityHidden(true) }
    if let thread = message.thread { ThreadChipView(thread: thread) { onAction(.openThread) }.accessibilityHidden(true) }
  }

  /// "not sent · retry · discard"
  private var notSent: some View {
    Flow(gap: Sizes.connectionGap) {
      Text(verbatim: "\(Words.shellMessageFailed()) ·").foregroundStyle(Colors.danger).frame(minHeight: Sizes.touchTarget).accessibilityHidden(true)
      word(Words.shellMessageRetry(), .retry)
      word(Words.shellMessageDiscard(), .discard)
    }
    .type(Type.extraSmall)
  }

  private func word(_ text: String, _ kind: MessageActionKind) -> some View {
    Button { onAction(.act(kind)) } label: {
      Text(verbatim: text).foregroundStyle(look.colors.accentSign).frame(minWidth: Sizes.touchTarget, minHeight: Sizes.touchTarget, alignment: .leading).contentShape(Rectangle())
    }
    .buttonStyle(.plain)
  }
}

/// Who and when. At a large text the time goes under the name, and the face grows with it.
private struct MessageHead: View {
  @Environment(\.look) private var look
  let message: MessageRow

  var body: some View {
    let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: Sizes.messageAvatarGap))
    HStack(spacing: Sizes.messageAvatarGap) {
      Avatar(person: message.author, size: look.isLarge ? Sizes.avatarDmRow : Sizes.avatarMessage)
      layout {
        Text(verbatim: message.author.name).type(Type.interfaceLarge.bold).foregroundStyle(Colors.text).lineLimit(look.isLarge ? 2 : 1).mayShorten()
        if message.author.isBot { BotTag() }
        Text(verbatim: ([message.time] + message.notes).joined(separator: " · ")).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet).fixedSize(horizontal: !look.isLarge, vertical: false)
      }
    }
  }
}

/// The message that is answered, above the answer.
private struct ReplyLineView: View {
  @Environment(\.look) private var look
  let reply: ReplyLine

  var body: some View {
    HStack(spacing: Sizes.fieldErrorGap) {
      Text(verbatim: "↳").foregroundStyle(look.colors.faintSign)
      switch reply {
      case .to(let name, let text):
        Text(verbatim: name).type(Type.interface.semibold).foregroundStyle(Colors.textStrong).lineLimit(1).mayShorten().layoutPriority(1)
        Text(verbatim: text).lineLimit(1).mayShorten()
      case .deleted: Text(verbatim: Words.shellMessageReplyDeleted()).lineLimit(look.isLarge ? 2 : 1).mayShorten()
      }
    }
    .type(Type.interface).foregroundStyle(look.colors.textQuiet)
  }
}

extension MessageRow {
  /// Beside the time.
  fileprivate var notes: [String] {
    var notes: [String] = own ? [Words.voiceRoomYou()] : []
    if marks.contains(.edited) { notes.append(Words.shellMessageEdited()) }
    if marks.contains(.pinned) { notes.append(Words.shellMessagePinned()) }
    for case .shared(let by) in marks { notes.append(Words.historySharedBy(name: by)) }
    return notes
  }

  /// Where it is on its way.
  fileprivate var state: String? {
    if marks.contains(.notSent) { return Words.shellMessageFailed() }
    if marks.contains(.waitingForConnection) { return Words.d2WaitingToSendNoConnection() }
    return marks.contains(.sending) ? Words.shellMessagePending() : nil
  }

  fileprivate var spoken: (label: String, value: String) {
    let text: String
    switch body {
    case .deleted: return (Words.shellMessageDeleted(), "")
    case .unreadable: return (Words.shellMessageCannotRead(), "")
    case .text(let spans), .blocked(.some(let spans)): text = spans.spoken
    case .blocked(.none): text = Words.d2BlockedMessage()
    }
    var parts = own ? [Words.voiceRoomYou(), text] : [text]
    parts += notes.dropFirst(own ? 1 : 0)
    switch replyTo {
    case .to(let name, let answered): parts.append(Words.s413ReplyToNameText(name: name, text: answered))
    case .deleted: parts.append(Words.shellMessageReplyDeleted())
    case nil: break
    }
    parts += reactions.map(\.spoken)
    if let thread { parts += [Words.threadSummaryOther(count: thread.replies), Words.threadSummaryLast(time: thread.last)] }
    if let state { parts.append(state) }
    return ("\(author.name), \(time)", parts.filter { !$0.isEmpty }.joined(separator: " · "))
  }
}

extension Reaction {
  /// "Thumbs up, 3 reactions, including yours"
  var spoken: String {
    let name = name.prefix(1).uppercased() + name.dropFirst()
    return yours ? Words.dAChannelEmojiNReactionsIncludingYours(emoji: name, n: count) : Words.dAChannelEmojiNReactions(emoji: name, n: count)
  }
}

extension View {
  /// The message as one stop: who, when and what; and in its list what a long press, a swipe or a tap on a part of it does.
  fileprivate func asOneStop(_ message: MessageRow, _ onAction: @escaping (MessageAction) -> Void) -> some View {
    let spoken = message.spoken
    return accessibilityElement(children: .ignore)
      .accessibilityLabel(Text(verbatim: spoken.label)).accessibilityValue(Text(verbatim: spoken.value))
      .offers(message.offered.map { offer in ReaderAction(offer.title) { onAction(offer.does) } })
  }
}

extension MessageRow {
  /// All that a finger can do with the message and with what the reader hears as a part of it.
  fileprivate var offered: [(title: String, does: MessageAction)] {
    var offers: [(title: String, does: MessageAction)] = actions.isEmpty ? [] : [(Words.s413MessageActions(), .openActions)]
    offers += MessageActionKind.allCases.filter(actions.contains).map { ($0.title(for: author), .act($0)) }
    if case .blocked(.none) = body { offers.append((Words.h2H3ReportBlockedMessageShow(), .showBlocked)) }
    if case .text(let spans) = body {
      for span in spans {
        switch span {
        case .link(let link): offers.append((link, .openLink(link)))
        case .channelLink(let name): offers.append(("#\(name)", .openChannel(name)))
        default: break
        }
      }
    }
    offers += reactions.map { (Words.dEAReactWithEmoji(emoji: $0.name), .react(id: $0.id)) }
    if thread != nil { offers.append((Words.threadTitle(), .openThread)) }
    return offers
  }
}

extension MessageActionKind {
  func title(for author: Person) -> String {
    switch self {
    case .reply: Words.shellMessageReply()
    case .replyInThread: Words.threadComposer()
    case .copyText: Words.messagesMenuCopyText()
    case .markUnread: Words.shellMessageMarkUnread()
    case .retry: Words.shellMessageRetry()
    case .pin: Words.shellMessagePin()
    case .edit: Words.shellMessageEdit()
    case .discard: Words.dDiscard()
    case .delete: Words.shellDeleteConfirm()
    case .report: Words.dEAReportThisMessage()
    case .block: Words.dEABlockName(name: author.name)
    }
  }

  fileprivate var isDanger: Bool { [.discard, .delete, .report, .block].contains(self) }
}

/// The sheet of a long press on a message: a few reactions, then what may be done with it.
struct MessageActions: View {
  let message: MessageRow
  /// Those used last.
  var recent: [EmojiSign] = []
  let onAction: (MessageAction) -> Void
  let onClose: () -> Void

  var body: some View {
    let rows = MessageActionKind.allCases.filter(message.actions.contains).map { kind in
      SheetAction(title: kind.title(for: message.author), isDanger: kind.isDanger) { onAction(.act(kind)) }
    }
    ActionSheet(title: Words.s413MessageActions(), actions: rows, onClose: onClose) {
      if !recent.isEmpty {
        Flow(gap: Sizes.chipRowGap) {
          ForEach(recent) { emoji in
            Button { onAction(.react(id: emoji.id)) } label: { SignView(sign: emoji.sign, size: Sizes.emojiSize).disc() }.buttonStyle(.plain).accessibilityLabel(Text(verbatim: Words.dEAReactWithEmoji(emoji: emoji.name)))
          }
          Button { onAction(.moreReactions) } label: { Text(verbatim: "+").type(Type.medium.regular).foregroundStyle(Colors.textStrong).disc() }.buttonStyle(.plain).accessibilityLabel(Text(verbatim: Words.dEAMoreEmoji()))
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(EdgeInsets(top: 0, leading: Sizes.sheetRowPadding, bottom: Sizes.fieldPadding, trailing: Sizes.sheetRowPadding))
      }
    }
  }
}

extension View {
  fileprivate func disc() -> some View { frame(width: Sizes.emojiButton, height: Sizes.emojiButton).background(Colors.surfaceHigh, in: Circle()).contentShape(Circle()) }
}

/// The three ways to add a file. Each opens what the phone has for it.
struct AttachSheet: View {
  enum Way: CaseIterable { case photos, camera, files }
  let choose: (Way) -> Void
  let onClose: () -> Void

  var body: some View {
    ActionSheet(title: Words.dEAAttachUpTo1025(), titled: .label, actions: Way.allCases.map { way in SheetAction(title: way.title, detail: way.detail, side: "›") { choose(way) } }, onClose: onClose)
  }
}

extension AttachSheet.Way {
  fileprivate var title: String {
    switch self {
    case .photos: Words.dEAPhotos()
    case .camera: Words.callStageBarCamera()
    case .files: Words.dEAFiles()
    }
  }
  fileprivate var detail: String {
    switch self {
    case .photos: Words.dEAPickFromYourLibraryDilla()
    case .camera: Words.dEATakeAPhotoNow()
    case .files: Words.dEAAnyFileOnThisPhone()
    }
  }
}
