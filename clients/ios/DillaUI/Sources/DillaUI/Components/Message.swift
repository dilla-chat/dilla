import ScreenModels
import SwiftUI

/// Something in a message that can be pressed: what it is called, and what a tap on it does.
struct MessagePart {
  let title: String
  let does: MessageAction
}

/// One message with everything that hangs on it. For a screen reader it is one stop, and all that can be done with it is in that
/// stop's list: its sheet's, then its parts. Where there are too many of those (`Sizes.messagePartsAsActions`), each part is a stop
/// of its own after the message's instead, in the order in which it is drawn.
struct MessageView: View {
  @Environment(\.look) private var look
  let message: MessageRow
  var swiped = false
  let onAction: (MessageAction) -> Void

  var body: some View {
    if case .blocked(.none) = message.body {
      showBlocked.frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.rowPreviewGap)
    } else {
      whole
    }
  }

  private var whole: some View {
    let parts = message.parts, isOne = parts.count <= Sizes.messagePartsAsActions
    return VStack(alignment: .leading, spacing: 0) {
      told.asOneStop(message, parts: isOne ? parts : nil, onAction)
        .overlayPreferenceValue(Text.LayoutKey.self) { layouts in
          if !isOne { PieceStops(pieces: message.pieces, layouts: layouts, onAction: onAction) }
        }
        // Each code block's "copy" is a stop of its own after the message, over its button: the message is one stop otherwise.
        .overlayPreferenceValue(CopyPlaces.self) { places in
          GeometryReader { space in
            // each once: the keys of a dictionary.
            ForEach(places.keys.sorted(), id: \.self) { at in
              let place = space[places[at]!]
              Color.clear.frame(width: place.width, height: place.height)
                .accessibilityElement().accessibilityLabel(Text(said: Words.d2CodeCopyTheCode())).accessibilityAddTraits(.isButton)
                .accessibilityAction { onAction(.copyCode(at: at)) }
                .offset(x: place.minX, y: place.minY)
            }
          }
          .allowsHitTesting(false)
        }
      if message.marks.contains(.notSent) { notSent }
      if !message.files.isEmpty { FileCards(files: message.files, silent: isOne, onAction: onAction).padding(.top, Sizes.attachmentGap) }
      if let preview = message.preview { LinkPreviewView(preview: preview) { onAction(.openPreview) }.unheard(if: isOne).padding(.top, Sizes.attachmentGap) }
      if !message.reactions.isEmpty { ReactionChips(reactions: message.reactions, canReact: message.canReact, all: message.opened.reactions, silent: isOne, onAction: onAction) }
      if let thread = message.thread { ThreadChipView(thread: thread) { onAction(.openThread) }.unheard(if: isOne) }
      // Under the run that one member shared: each of its messages says it, and the line is a stop of its own, as on the board.
      if let by = message.sharedBelow {
        Text(ours: Words.historySharedBy(name: by.isolated)).type(Type.note).foregroundStyle(look.colors.textQuiet)
          .padding(.top, look.step(Sizes.sharedByAbove, smallest: Sizes.sharedByAboveSmallest, large: Sizes.sharedByAboveLarge))
      }
    }
    .padding(.leading, look.railFolds ? 0 : look.step(Sizes.railIndent, smallest: Sizes.railIndentSmallest, large: Sizes.railIndentLarge) - Sizes.listSide)
    // The rail: who wrote it, beside the top of the name's line. Only where a group begins.
    .overlay(alignment: .topLeading) { if message.startsGroup && !look.railFolds && message.quiet == nil { RailMark(message: message) } }
    .accessibilityElement(children: .contain)
    .padding(.horizontal, Sizes.listSide)
    .padding(.top, message.startsGroup
      ? look.step(Sizes.messageBetweenGroups, smallest: Sizes.messageBetweenGroupsSmallest, large: Sizes.messageBetweenGroupsLarge)
      : look.step(Sizes.messageWithinGroup, smallest: Sizes.messageWithinGroupSmallest, large: Sizes.messageWithinGroupLarge))
    .padding(.bottom, message.mentionsYou ? Sizes.mentionTintPadding : 0)
    // The tint of a message that mentions you, mention-tint-padding above and under it, and its bar at the list's edge.
    .background {
      if message.mentionsYou {
        Colors.tintWarn.overlay(alignment: .leading) { Colors.warn.frame(width: Sizes.mentionBar) }
          .padding(.top, message.startsGroup ? look.step(Sizes.messageBetweenGroups, smallest: Sizes.messageBetweenGroupsSmallest, large: Sizes.messageBetweenGroupsLarge) - Sizes.mentionTintPadding : 0)
      }
    }
    .contentShape(Rectangle())
    // no role: a reader has "Message actions" in the message's list.
    .onLongPressGesture { if !message.actions.isEmpty { onAction(.openActions) } }
    .swipe(Swipe(toTheRight: true), title: Words.shellMessageReply(), held: swiped, action: message.actions.contains(.reply) ? { onAction(.act(.reply)) } : nil)
  }

  @ViewBuilder private var told: some View {
    if let quiet = message.quiet {
      QuietText(text: quiet).frame(maxWidth: .infinity, alignment: .leading)
    } else {
      VStack(alignment: .leading, spacing: 0) {
        if message.startsGroup {
          MessageHead(message: message).padding(.bottom, look.step(Sizes.messageNameBody, smallest: Sizes.messageNameBodySmallest, large: Sizes.messageNameBodyLarge))
        }
        if let reply = message.replyTo {
          ReplyLineView(reply: reply)
            .contentShape(Rectangle().inset(by: min(0, (Type.quoteText.at(look.textFactor).line - Sizes.touchTarget) / 2))) // the line is lower than a finger needs
            // no role: the reader has it in the message's list, or as a stop after it.
            .onTapGesture { if case .to = reply { onAction(.openOriginal) } }
            .padding(.top, look.step(Sizes.quoteAbove, smallest: Sizes.quoteAboveSmallest, large: Sizes.quoteAboveLarge))
            .padding(.bottom, look.step(Sizes.quoteBelow, smallest: Sizes.quoteBelowSmallest, large: Sizes.quoteBelowLarge))
        }
        if message.isUnknown {
          // As wide as the row, as the words of a message are: else the column is only as wide as this, and stands in the middle.
          QuietText(text: Words.g1SomethingThisAppCannotShow()).frame(maxWidth: .infinity, alignment: .leading)
        } else if let spans = message.body.spans, !spans.isEmpty, !message.blocks.isEmpty {
          MessageBlocks(spans: spans, blocks: message.blocks, opened: message.opened.hidden, ink: message.isOnItsWay ? look.colors.textQuiet : nil, onAction: onAction)
            .frame(maxWidth: .infinity, alignment: .leading)
        } else if let spans = message.body.spans, !spans.isEmpty {
          MessageText(spans: spans, opened: message.opened.hidden, ink: message.isOnItsWay ? look.colors.textQuiet : nil, onAction: onAction).frame(maxWidth: .infinity, alignment: .leading)
        }
        if let state = message.state { Text(verbatim: state).type(Type.note).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.messageStateGap) }
      }
    }
  }

  /// Nothing of it is drawn or said, nor who wrote it, before a tap.
  private var showBlocked: some View {
    Button { onAction(.showBlocked) } label: {
      Text(verbatim: Words.h2H3ReportBlockedMessageShow()).type(Type.interfaceLarge).foregroundStyle(look.colors.textQuiet).multilineTextAlignment(.leading)
        .padding(.horizontal, Sizes.fieldPadding).padding(.vertical, Sizes.rowPreviewGap).frame(minHeight: Sizes.touchTarget)
        .overlay { RoundedRectangle(cornerRadius: Sizes.radiusButton).strokeBorder(look.colors.controlEdge, style: .dashes) }
        .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
  }

  /// "not sent · retry · discard"
  private var notSent: some View {
    Flow(gap: Sizes.connectionGap) {
      Text(verbatim: "\(Words.shellMessageFailed()) ·").foregroundStyle(Colors.danger).frame(minHeight: Sizes.touchTarget).unheard()
      if message.actions.contains(.retry) { word(Words.shellMessageRetry(), look.colors.accentSign, .retry) }
      if message.actions.contains(.discard) { word(Words.shellMessageDiscard(), Colors.textStrong, .discard) }
    }
    .type(Type.extraSmall)
  }

  private func word(_ text: String, _ ink: Color, _ kind: MessageActionKind) -> some View {
    Button { onAction(.act(kind)) } label: {
      Text(verbatim: text).foregroundStyle(ink).frame(minWidth: Sizes.touchTarget, minHeight: Sizes.touchTarget, alignment: .leading).contentShape(Rectangle())
    }
    .buttonStyle(.plain)
  }
}

extension StrokeStyle {
  /// The border of what can be added or shown.
  static var dashes: StrokeStyle { StrokeStyle(lineWidth: 1, dash: [Sizes.dash, Sizes.dashGap]) }
}

/// For what is no text of anybody.
struct QuietText: View {
  @Environment(\.look) private var look
  let text: String
  var body: some View { Text(verbatim: text).slanted(Type.note).foregroundStyle(look.colors.textQuiet) }
}

/// Who and when, on one baseline: the name (your own: "You", in the accent) and the time. Where the rail folds, the avatar stands in
/// this line and the time goes under the name.
private struct MessageHead: View {
  @Environment(\.look) private var look
  let message: MessageRow

  var body: some View {
    let layout = look.railFolds ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: look.step(Sizes.messageNameTime, smallest: Sizes.messageNameTimeSmallest, large: Sizes.messageNameTimeLarge)))
    // Folded, the avatar's top is the name's line's top, however many lines the name takes.
    HStack(alignment: .top, spacing: Sizes.messageAvatarGap) {
      if look.railFolds { RailMark(message: message) }
      layout {
        if message.own {
          Text(verbatim: Words.d2OwnYou()).type(Type.ownName).foregroundStyle(look.colors.accentSign).lineLimit(1)
        } else {
          Text(verbatim: message.author.name).type(Type.authorName).foregroundStyle(Colors.text).lineLimit(look.railFolds ? 3 : 1).mayShorten()
        }
        if message.author.isBot { TagView(tag: .bot) }
        if let when = ([message.time] + message.notes).joined(separator: " · ").nonEmpty {
          Text(verbatim: when).type(Type.time).foregroundStyle(look.colors.textQuiet).fixedSize(horizontal: !look.railFolds, vertical: false)
        }
      }
    }
  }
}

/// In the rail where a group begins: the author's avatar, or for your own messages the sign "›" where it would stand.
private struct RailMark: View {
  @Environment(\.look) private var look
  let message: MessageRow

  var body: some View {
    if message.own {
      Text(verbatim: "›").type(Type.ownSign).foregroundStyle(look.colors.accentSign)
        .frame(width: look.step(Sizes.ownSignWidth, smallest: Sizes.ownSignWidthSmallest, large: Sizes.ownSignWidthLarge),
               height: look.step(Sizes.ownSignHeight, smallest: Sizes.ownSignHeightSmallest, large: Sizes.ownSignHeightLarge))
        .unheard()
    } else {
      Avatar(person: message.author, size: look.step(Sizes.railAvatar, smallest: Sizes.railAvatarSmallest, large: Sizes.railAvatarLarge)).unheard()
    }
  }
}

extension String {
  fileprivate var nonEmpty: String? { isEmpty ? nil : self }
}

/// The message that is answered, under the name: a bar, the name and one line of it. A blocked person is not named.
private struct ReplyLineView: View {
  @Environment(\.look) private var look
  let reply: ReplyLine

  var body: some View {
    HStack(spacing: Sizes.quoteBarGap) {
      look.colors.faintSign.frame(width: Sizes.quoteBar).frame(maxHeight: .infinity)
      HStack(spacing: Sizes.fieldErrorGap) {
        switch reply {
        case .to(_, let excerpt, true) where excerpt.kind != .blocked:
          Text(verbatim: Words.d2OwnYou()).type(Type.quoteName).foregroundStyle(look.colors.accentSign).lineLimit(1).layoutPriority(1)
          Text(verbatim: excerpt.words.isolated).type(Type.quoteText).lineLimit(1).mayShorten()
        case .to(let name, let excerpt, _) where excerpt.kind != .blocked:
          Text(verbatim: name.isolated).type(Type.quoteName).foregroundStyle(Colors.textStrong).lineLimit(1).mayShorten().layoutPriority(1)
          Text(verbatim: excerpt.words.isolated).type(Type.quoteText).lineLimit(1).mayShorten()
        case .to: Text(verbatim: Words.d2OriginalFromBlocked()).type(Type.quoteText) // a sentence of ours is never cut
        case .deleted: Text(verbatim: Words.shellMessageReplyDeleted()).type(Type.quoteText)
        case .missing: Text(verbatim: Words.shellMessageReplyMissing()).type(Type.quoteText)
        }
      }
    }
    .fixedSize(horizontal: false, vertical: true)
    .foregroundStyle(look.colors.textQuiet)
  }
}

/// Where a reader stops at the pieces of a text, each over the place where it is drawn. A finger goes through them to the text.
private struct PieceStops: View {
  let pieces: [(at: Int?, part: MessagePart)]
  let layouts: Text.LayoutKey.Value
  let onAction: (MessageAction) -> Void

  var body: some View {
    GeometryReader { space in
      ZStack(alignment: .topLeading) {
        ForEach(pieces.indices, id: \.self) { index in
          // The line above an answer is no piece of the text: it stands at the top.
          let piece = pieces[index], place = piece.at.flatMap { self.place(of: $0, in: space) } ?? CGRect(x: 0, y: 0, width: space.size.width, height: Type.interface.line)
          Color.clear.frame(width: place.width, height: place.height)
            .accessibilityElement().accessibilityLabel(Text(said: piece.part.title)).accessibilityAddTraits(piece.part.does.isLink ? .isLink : .isButton)
            .accessibilityAction { onAction(piece.part.does) }
            .offset(x: place.minX, y: place.minY)
        }
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
    .allowsHitTesting(false)
  }

  private func place(of at: Int, in space: GeometryProxy) -> CGRect? {
    var whole: CGRect?
    for each in layouts {
      let start = space[each.origin]
      for line in each.layout { for run in line where run[PieceMark.self]?.at == at { whole = whole.map { $0.union(run.typographicBounds.rect.offsetBy(dx: start.x, dy: start.y)) } ?? run.typographicBounds.rect.offsetBy(dx: start.x, dy: start.y) } }
    }
    return whole
  }
}

extension MessageAction {
  fileprivate var isLink: Bool { if case .openLink = self { true } else { false } }
}

// MARK: What it says

extension MessageRow {
  /// What is said in place of a text that is not there.
  fileprivate var quiet: String? {
    switch body {
    case .deleted: Words.shellMessageDeleted()
    case .removedUnchecked: Words.shellMessageDeletedUnverified()
    case .unreadable: Words.shellMessageCannotRead()
    case .text, .blocked: nil
    }
  }

  fileprivate var mentionsYou: Bool { !own && body.spans?.contains { if case .mention(_, _, true) = $0 { true } else { false } } == true }
  fileprivate var isBlocked: Bool { if case .blocked = body { true } else { false } }
  var canReact: Bool { actions.contains(.react) }

  private var sharedBy: String? {
    for case .shared(let by) in marks { return Words.historySharedBy(name: by.isolated) }
    return nil
  }
  private var changes: [String] { (marks.contains(.edited) ? [Words.shellMessageEdited()] : []) + (marks.contains(.pinned) ? [Words.shellMessagePinned()] : []) }

  /// Beside the time.
  fileprivate var notes: [String] { (isBlocked ? [Words.shellMessageReplyBlocked()] : []) + changes }

  /// Where it is on its way.
  fileprivate var state: String? {
    if marks.contains(.waitingForConnection) { return Words.d2WaitingToSendNoConnection() }
    return marks.contains(.sending) ? Words.shellMessagePending() : nil
  }

  private var answers: String? {
    switch replyTo {
    case nil: nil
    case .to(let author, let excerpt, let mine): excerpt.kind == .blocked ? Words.d2OriginalFromBlocked() : Words.s413ReplyToNameText(name: mine ? Words.d2OwnYou() : author, text: excerpt.words)
    case .deleted: Words.shellMessageReplyDeleted()
    case .missing: Words.shellMessageReplyMissing()
    }
  }

  /// `whole`: with what hangs on it, whose stops are silent then.
  fileprivate func spoken(whole: Bool) -> (label: String, value: String) {
    var parts: [String] = (own ? [Words.voiceRoomYou()] : []) + (isBlocked ? [Words.shellMessageReplyBlocked()] : [])
    if let spans = body.spans { parts.append(isUnknown ? Words.g1SomethingThisAppCannotShow() : spans.spoken(opened: opened.hidden, blocks: blocks)) }
    parts += changes + (marks.contains(.fromArchive) ? [Words.archiveLabel()] : []) + [sharedBy, answers, state].compactMap(\.self) + (marks.contains(.notSent) ? [Words.shellMessageFailed()] : [])
    if quiet != nil { parts = [] }
    if whole { parts += files.spoken + [preview?.spoken].compactMap(\.self) + reactions.spoken(all: opened.reactions) + [thread?.spoken].compactMap(\.self) }
    return ((quiet ?? [author.name, author.isBot ? Words.layoutProfileBot() : nil, time].compactMap(\.self).joined(separator: ", ")).plain, parts.filter { !$0.isEmpty }.joined(separator: " · ").plain)
  }

  // MARK: What can be pressed in it

  /// In its text and in the line above that, from the top down. `at`: the place among the spans.
  fileprivate var pieces: [(at: Int?, part: MessagePart)] {
    guard let spans = body.spans else { return [] }
    var pieces: [(at: Int?, part: MessagePart)] = []
    if case .to = replyTo { pieces.append((nil, MessagePart(title: Words.shellMessageReplyJump(), does: .openOriginal))) }
    for (at, span) in spans.enumerated() {
      guard let does = span.action(at: at, opened: opened.hidden), !pieces.contains(where: { $0.part.does == does }) else { continue }
      pieces.append((at, MessagePart(title: span.spoken(at: at, opened: opened.hidden), does: does)))
    }
    return pieces
  }

  /// All of them. What leads to the same is one.
  fileprivate var parts: [MessagePart] {
    var seen: Set<MessageAction> = []
    let below = files.parts + [preview.map { MessagePart(title: $0.spoken, does: .openPreview) }].compactMap(\.self) + reactions.parts(canReact: canReact, all: opened.reactions)
    return (pieces.map(\.part) + below + [thread.map { MessagePart(title: $0.spoken, does: .openThread) }].compactMap(\.self)).filter { seen.insert($0.does).inserted }
  }
}

extension View {
  /// The message as one stop: who, when and what; and in its list what a long press, a swipe or a tap on a part of it does.
  /// `parts` is nil where each of them is a stop of its own.
  fileprivate func asOneStop(_ message: MessageRow, parts: [MessagePart]?, _ onAction: @escaping (MessageAction) -> Void) -> some View {
    let spoken = message.spoken(whole: parts != nil)
    var offers = message.actions.isEmpty ? [] : [MessagePart(title: Words.s413MessageActions(), does: .openActions)]
    offers += message.actions.map { MessagePart(title: $0.title(for: message.author), does: .act($0)) }
    offers += (parts ?? []).filter { $0.does != .openThread }
    if !message.reactions.isEmpty { offers.append(MessagePart(title: Words.d4WhoReacted(), does: .whoReacted(nil))) }
    offers += (parts ?? []).filter { $0.does == .openThread } // it stands below the reactions
    return accessibilityElement(children: .ignore)
      .accessibilityLabel(Text(said: spoken.label)).accessibilityValue(Text(said: spoken.value)).accessibilitySortPriority(1)
      .accessibilityAddTraits(message.quiet == nil ? [] : .isStaticText) // one low line, with nothing in it to press
      .offers(offers.map { part in ReaderAction(part.title.plain) { onAction(part.does) } })
  }
}

extension MessageActionKind {
  func title(for author: Person) -> String {
    switch self {
    case .react: Words.shellMessageReact()
    case .reply: Words.shellMessageReply()
    case .replyInThread: Words.threadComposer()
    case .copyText: Words.messagesMenuCopyText()
    case .markUnread: Words.shellMessageMarkUnread()
    case .pin: Words.shellMessagePin()
    case .edit: Words.shellMessageEdit()
    case .retry: Words.commandsRetry()
    case .discard: Words.dDiscard()
    case .delete: Words.shellDeleteConfirm()
    case .report: Words.dEAReportThisMessage()
    case .block: Words.dEABlockName(name: author.name.isolated)
    }
  }

  fileprivate var isDanger: Bool { [.discard, .delete, .report, .block].contains(self) }
}

/// The sheet of a long press on a message: a few reactions, then what may be done with it.
struct MessageActions: View {
  let message: MessageRow
  /// Those used last.
  var recent: [Emoji] = []
  let onAction: (MessageAction) -> Void
  let onClose: () -> Void

  var body: some View {
    let rows = message.actions.filter { $0 != .react }.map { kind in SheetAction(title: kind.title(for: message.author), isDanger: kind.isDanger) { onAction(.act(kind)) } }
    ActionSheet(title: Words.s413MessageActions(), actions: rows, onClose: onClose) {
      if message.canReact {
        Flow(gap: Sizes.chipRowGap) {
          ForEach(recent.eachOnce(by: \.self).prefix(Sizes.recentEmoji), id: \.self) { emoji in
            Button { onAction(.react(emoji)) } label: { SignView(emoji: emoji, size: Sizes.emojiSize).disc() }.buttonStyle(.plain).accessibilityLabel(Text(said: Words.dEAReactWithEmoji(emoji: emoji.name)))
          }
          Button { onAction(.moreEmoji) } label: { Text(verbatim: "+").type(Type.medium.regular).foregroundStyle(Colors.textStrong).disc() }.buttonStyle(.plain).accessibilityLabel(Text(said: Words.dEAMoreEmoji()))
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
  let choose: (AttachFrom) -> Void
  /// Where the camera was refused: its row leads to the phone's settings.
  var openSettings: (() -> Void)?
  let onClose: () -> Void

  var body: some View {
    ActionSheet(title: Words.dEAAttachUpTo1025(), titled: .label, actions: AttachFrom.allCases.map { way in
      if way == .camera, let openSettings { SheetAction(title: way.title, detail: Words.s45CameraIsBlocked(), hint: Words.s45BlockedOpenSettings(), action: openSettings) }
      else { SheetAction(title: way.title, detail: way.detail, side: "›") { choose(way) } }
    }, onClose: onClose)
  }
}

extension AttachFrom {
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
