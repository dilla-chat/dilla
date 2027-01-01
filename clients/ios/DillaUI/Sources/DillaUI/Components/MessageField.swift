import ScreenModels
import SwiftUI

/// Where the next message is written. When that is not possible, the reason stands in its place.
struct MessageField: View {
  let state: FieldState
  /// A sheet is open: the field keeps its words and takes no letters.
  var isHeld = false
  /// The page already says why nothing can be written: the field says only when one can again.
  var isWhySaid = false
  let onAction: (FieldAction) -> Void

  var body: some View {
    switch state {
    case .open(let field): OpenFieldView(field: field, isHeld: isHeld, onAction: onAction)
    case .closed(let reason): FieldNotice(text: isWhySaid && reason == .waitsForUpdate ? Words.s43YouCanWriteHereAgain() : reason.words).padding(.horizontal, Sizes.marginBanner).padding(.bottom, Sizes.composerPadding)
      .fixedSize(horizontal: false, vertical: true) // whole: what is above gives way
    }
  }
}

extension FieldClosed {
  fileprivate var words: String {
    switch self {
    case .onlySomeMayPost(let channel): Words.announceReadOnly(name: channel.isolated)
    case .mayNotWrite(let channel): Words.chpermCannotSend(name: channel.isolated)
    case .timedOut(let time): Words.shellComposerTimedOut(time: time)
    case .waitsForUpdate: Words.s43WaitingForAnUpdate()
    case .hasLeft(let name): Words.g3SomeoneLeftNameHasLeftYouCan(name: name.isolated)
    case .waitsToBeLetIn: Words.s42WaitingYouCanWriteHereAgain()
    case .safety(.personChanged(let name)): Words.s46SendingIsPausedUntilYou(name: name.isolated)
    case .safety(.unknownDevice): Words.privacyOwnUnlisted()
    case .safety(.otherIdentity): Words.privacyOwnChanged()
    case .safety(.nothingToCompare): Words.s46SendingIsPausedHereThere()
    case .safety(.leafFailed): Words.privacyLeafFailed()
    }
  }
}

private struct FieldNotice: View {
  @Environment(\.look) private var look
  let text: String

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusButton)
    Text(ours: text).type(Type.interfaceLarge).foregroundStyle(Colors.textStrong).frame(maxWidth: .infinity, alignment: .leading)
      .padding(Sizes.composerNoticePadding)
      .background(Colors.ground2, in: shape).overlay { shape.strokeBorder(look.colors.cardEdge) }
  }
}

private struct OpenFieldView: View {
  @Environment(\.look) private var look
  @Environment(\.announce) private var announce
  /// The field's own words: from the first letter on the state does not write over them.
  @StateObject private var own: FieldText
  let field: OpenField
  let isHeld: Bool
  let onAction: (FieldAction) -> Void

  init(field: OpenField, isHeld: Bool, onAction: @escaping (FieldAction) -> Void) {
    (self.field, self.isHeld, self.onAction) = (field, isHeld, onAction)
    _own = StateObject(wrappedValue: FieldText(field))
  }

  /// Whether Send is on goes by the words in the field, and by the rest of the state.
  private var canSend: Bool {
    var now = field
    now.text = own.text
    return now.canSend
  }

  var body: some View {
    let height = look.isLarge ? Sizes.largestField : look.step(Sizes.messageFieldHeight, smallest: Sizes.messageFieldHeightSmallest, large: Sizes.messageFieldHeightLarge)
    VStack(spacing: Sizes.composerGap) {
      // It says another time every second, so it is not said by itself. One may write on meanwhile.
      if let time = field.waitsFor { FieldNotice(text: Words.slowWait(time: time)) }
      if !field.suggestions.isEmpty { SuggestionList(suggestions: field.suggestions) { own.pick($0) } }
      if !field.files.isEmpty { FileTray(files: field.files) { onAction(.retryFile(id: $0)) } remove: { onAction(.removeFile(id: $0)) } }
      if field.fetchesPreview { FetchingPreview { onAction(.removePreview) } }
      if let strip { strip }
      if let left = field.left {
        Text(verbatim: left < 0 ? Words.e1NCharactersTooMany(n: -left) : Words.e1NCharactersLeft(n: left)).type(Type.extraSmall).foregroundStyle(left < 0 ? Colors.danger : look.colors.textQuiet)
          .frame(maxWidth: .infinity, alignment: .leading).padding(.leading, Sizes.fieldPadding)
      }
      HStack(alignment: .bottom, spacing: Sizes.composerGap) {
        // A thread takes no files.
        if field.place != .thread {
          Button { onAction(.attach) } label: {
            Text(verbatim: "+").type(Type.heading.regular).foregroundStyle(Colors.textStrong).frame(width: Sizes.attachButtonWidth, height: height).contentShape(Rectangle())
          }
          .buttonStyle(.plain).accessibilityLabel(Text(said: Words.dAChannelAttachAPhotoOrFile())).accessibilitySortPriority(2)
        }
        HStack(alignment: .top, spacing: Sizes.fieldGap) {
          Text(verbatim: "›").type(Type.field.bold).foregroundStyle(look.colors.accentSign).unheard()
          WritingField(own: own, text: own.text, label: name.plain, lines: look.isLarge ? Sizes.largestMessageFieldMaxLines : Sizes.messageFieldMaxLines)
            .hint(look.isLarge ? Words.dmCallMessage() : name, isShown: own.text.isEmpty, Type.messageField)
        }
        .padding(.horizontal, Sizes.fieldPadding).padding(.vertical, Sizes.composerPaddingVertical - 1).frame(minHeight: height)
        .contentShape(Rectangle())
        // no role: the space around the text belongs to the field, which has the role.
        .onTapGesture { own.view?.becomeFirstResponder() }
        .fieldBox(own.isInUse ? .inUse : .atRest, isInUse: true) // with more contrast its border is thick in any case
        .accessibilityElement(children: .contain).accessibilitySortPriority(1)
        SendButton(size: look.isLarge ? Sizes.largestSend : Sizes.messageField, isOff: !canSend) { own.send() }
      }
      // From the leading side, whatever stands higher: a field of more lines stands higher than its buttons.
      .accessibilityElement(children: .contain)
    }
    .padding(.horizontal, Sizes.composerPadding).padding(.bottom, Sizes.composerPadding)
    .onChange(of: field, initial: true) { own.shows(field, onAction: onAction) }
    .onChange(of: isHeld, initial: true) { own.isHeld = isHeld }
    // Once for each list, and not again as it gets shorter.
    .onChange(of: field.suggestions) { before, now in
      if !now.isEmpty, !now.allSatisfy(before.contains) { announce(Words.eNToPickFrom(n: now.count), .usual) }
    }
  }

  private var name: String {
    switch field.place {
    case .channel(let name): Words.shellComposerLabel(channel: name.isolated)
    case .dm(let title): Words.shellDmPlaceholder(name: title.isolated)
    case .room(let name): Words.roomChatAfterMessageRoom(room: name.isolated)
    case .thread: Words.threadComposer()
    }
  }

  private var strip: FieldStrip? {
    let cancel = { [writing = field.writing, onAction] in onAction(.cancel(writing: writing)) }
    switch field.editing {
    case .open: return FieldStrip(text: Words.e1EditingYourMessage(), cancelTitle: Words.adminCancel(), cancel: cancel)
    // While it is saved nothing can be typed, sent or cancelled.
    case .saving: return FieldStrip(text: Words.e1EditingYourMessage(), cancelTitle: Words.adminCancel(), isOff: true, cancel: cancel)
    case .failed(let code): return FieldStrip(text: Words.eChangeNotSavedCode(code: code), cancelTitle: Words.adminCancel(), cancel: cancel)
    case nil: break
    }
    switch field.reply {
    case .to(let name, _, let mine): return FieldStrip(text: Words.shellComposerReplying(name: mine ? Words.d2OwnYou() : name.isolated), cancelTitle: Words.shellComposerReplyCancel(), cancel: cancel)
    case .deleted: return FieldStrip(text: Words.shellMessageReplyDeleted(), cancelTitle: Words.shellComposerReplyCancel(), cancel: cancel)
    case .missing: return FieldStrip(text: Words.shellMessageReplyMissing(), cancelTitle: Words.shellComposerReplyCancel(), cancel: cancel)
    case nil: return nil
    }
  }
}

extension View {
  /// What an empty field is for. The system's own would be said a second time, after the name of the field.
  func hint(_ text: String, isShown: Bool, _ type: TypeToken) -> some View {
    background(alignment: .topLeading) { if isShown { HintText(text: text, type: type) } }
  }
}

private struct HintText: View {
  @Environment(\.look) private var look
  let text: String
  let type: TypeToken

  // It may end short, as the system's own would, and is not read: the field says it.
  var body: some View { Text(verbatim: text).type(type).foregroundStyle(look.colors.textQuiet).lineLimit(1).transformPreference(Text.LayoutKey.self) { $0 = [] }.unheard() }
}

private struct SendButton: View {
  @Environment(\.look) private var look
  let size: CGFloat
  let isOff: Bool
  let send: () -> Void

  var body: some View {
    Button(action: send) {
      Icons.send.resizable().frame(width: Sizes.headerIcon, height: Sizes.headerIcon).foregroundStyle(isOff ? look.colors.textQuiet : Colors.inkOnAccent)
        .frame(width: size, height: size).background(isOff ? Colors.surfaceHigh : Colors.accent, in: RoundedRectangle(cornerRadius: Sizes.radiusButton))
        .overlay { if isOff, let border = look.lengths.offBorder { RoundedRectangle(cornerRadius: Sizes.radiusButton).strokeBorder(look.colors.controlEdge, style: border) } }.contentShape(Rectangle())
    }
    .buttonStyle(.plain).disabled(isOff).accessibilityLabel(Text(said: Words.shellComposerSend()))
  }
}

/// Above the field: what is being answered or changed, and the way out of it.
/// One element whose words change: what changes is told.
private struct FieldStrip: View {
  @Environment(\.look) private var look
  @Environment(\.announce) private var announce
  let text: String
  let cancelTitle: String
  var isOff = false
  let cancel: () -> Void

  var body: some View {
    HStack(spacing: Sizes.fieldGap) {
      Text(marked).type(Type.interface).foregroundStyle(look.colors.textQuiet).frame(maxWidth: .infinity, alignment: .leading).accessibilityLabel(Text(said: text))
      StripCross(title: cancelTitle, action: cancel).disabled(isOff).padding(.vertical, (Sizes.replyStrip - Sizes.touchTarget) / 2)
    }
    .onChange(of: text) { announce($1.plain, .usual) }
    .padding(.leading, Sizes.fieldPadding).frame(minHeight: Sizes.replyStrip)
    .background(Colors.surface)
    .overlay(alignment: .leading) { look.colors.accentSign.frame(width: Sizes.previewEdge) }
    .clipShape(UnevenRoundedRectangle(bottomTrailingRadius: Sizes.radiusButton, topTrailingRadius: Sizes.radiusButton))
  }

  /// The name stands out of the sentence. It is the part that stands in an isolate: the same letters may be in the sentence too.
  private var marked: AttributedString {
    guard let from = text.firstIndex(of: "\u{2068}"), let to = text.lastIndex(of: "\u{2069}"), from < to else { return AttributedString(text) }
    var name = AttributedString(text[from...to])
    name.foregroundColor = Colors.text
    return AttributedString(text[..<from]) + name + AttributedString(text[text.index(after: to)...])
  }
}

private struct StripCross: View {
  @Environment(\.look) private var look
  let title: String
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      Icons.close.resizable().frame(width: Sizes.serverSwitchIcon, height: Sizes.serverSwitchIcon).foregroundStyle(look.colors.textQuiet).frame(width: Sizes.touchTarget, height: Sizes.touchTarget).contentShape(Rectangle())
    }
    .buttonStyle(.plain).accessibilityLabel(Text(said: title))
  }
}

/// While the page of a link is on its way: the message can go without it.
private struct FetchingPreview: View {
  @Environment(\.look) private var look
  let remove: () -> Void

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusButton)
    HStack(spacing: Sizes.fieldGap) {
      Spinner()
      Text(verbatim: Words.d6GettingAPreview()).type(Type.interface).foregroundStyle(look.colors.textQuiet).frame(maxWidth: .infinity, alignment: .leading).announced(Words.d6GettingAPreview()).accessibilitySortPriority(1)
      StripCross(title: Words.previewsDismiss(), action: remove)
    }
    .accessibilityElement(children: .contain) // the cross is higher than the line, and read after it
    .padding(.leading, Sizes.fieldPadding).background(Colors.surface, in: shape).overlay { shape.strokeBorder(look.colors.cardEdge) }
  }
}

/// What a typed sign may mean. More than fit are reached by scrolling.
private struct SuggestionList: View {
  @Environment(\.look) private var look
  let suggestions: [Suggestion]
  let choose: (Suggestion) -> Void

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusCard)
    ViewThatFits(in: .vertical) {
      rows
      ScrollView { rows }
    }
    .frame(maxHeight: Sizes.touchTarget * CGFloat(look.isLarge ? Sizes.mentionListMaxRows * 2 : Sizes.mentionListMaxRows)).fixedSize(horizontal: false, vertical: true)
    .background(Colors.surface2, in: shape).clipShape(shape).overlay { shape.strokeBorder(look.colors.cardEdge) }
  }

  private var rows: some View {
    VStack(spacing: 0) {
      ForEach(suggestions.indices, id: \.self) { at in
        Button { choose(suggestions[at]) } label: {
          HStack(spacing: Sizes.rowGap) { row(suggestions[at]) }
            .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, Sizes.fieldPadding).padding(.vertical, look.isLarge ? Sizes.rowPreviewGap : 0).frame(minHeight: Sizes.touchTarget)
        }
        .buttonStyle(RowStyle()).isOneButton().accessibilityLabel(Text(said: spoken(suggestions[at]).plain))
      }
    }
  }

  @ViewBuilder private func row(_ suggestion: Suggestion) -> some View {
    switch suggestion {
    case .someone(let person):
      Avatar(person: person, size: Sizes.avatarMessage)
      Flow(gap: Sizes.chipGap) {
        name(person.name.isolated)
        Text(verbatim: "@\(person.handle)".isolated).type(Type.interface).foregroundStyle(look.colors.textQuiet)
      }
    case .everyone: name(spoken(suggestion))
    case .channel(_, let channel, let about):
      VStack(alignment: .leading, spacing: 0) {
        name("#\(channel)".isolated)
        if let about { Text(verbatim: about.isolated).type(Type.interface).foregroundStyle(look.colors.textQuiet) }
      }
    case .ofEmoji(let emoji, _):
      SignView(emoji: emoji, size: Sizes.avatarVoiceRow)
      name(spoken(suggestion))
    }
  }

  private func name(_ text: String) -> some View { Text(verbatim: text).type(Type.body).foregroundStyle(Colors.text).multilineTextAlignment(.leading) }

  private func spoken(_ suggestion: Suggestion) -> String {
    switch suggestion {
    case .someone(let person): "\(person.name) · @\(person.handle)"
    case .everyone: Words.shellComposerMentionEveryone()
    case .channel(_, let name, let about): (["#\(name)".isolated] + [about?.isolated].compactMap(\.self)).joined(separator: " · ")
    case .ofEmoji(let emoji, _): ":\(emoji.name):".isolated
    }
  }
}
