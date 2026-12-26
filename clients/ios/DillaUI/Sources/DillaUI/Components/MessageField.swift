import ScreenModels
import SwiftUI

/// Where the next message is written. When that is not possible, the reason stands in its place.
struct MessageField: View {
  let state: FieldState
  let onAction: (FieldAction) -> Void

  var body: some View {
    switch state {
    case .open(let field):
      if let time = field.slowFor { FieldNotice(text: Words.slowWait(time: time)) } else { OpenFieldView(field: field, onAction: onAction) }
    case .closed(.onlySomeMayPost(let channel)): FieldNotice(text: Words.announceReadOnly(name: channel))
    case .closed(.mayNotWrite(let channel)): FieldNotice(text: Words.chpermCannotSend(name: channel))
    case .closed(.timedOut(let time)): FieldNotice(text: Words.shellComposerTimedOut(time: time))
    case .closed(.needsUpdate): FieldNotice(text: Words.updateRequired(), button: (Words.updateRequiredAction(), { onAction(.update) }))
    case .closed(.safety(let stop)):
      if case .personChanged(let name) = stop {
        FieldNotice(text: Words.s46SendingIsPausedUntilYou(name: name), button: (Words.settingsRedesignSafetyCompare(), { onAction(.compareSafetyNumbers) }))
      } else {
        FieldNotice(text: Words.s46SendingIsPausedHereThere())
      }
    }
  }
}

private struct FieldNotice: View {
  @Environment(\.look) private var look
  let text: String
  var button: (title: String, action: () -> Void)?

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusButton)
    let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: Sizes.bannerGap)) : AnyLayout(HStackLayout(spacing: Sizes.bannerGap))
    layout {
      Text(verbatim: text).type(Type.interfaceLarge).foregroundStyle(Colors.textStrong).frame(maxWidth: .infinity, alignment: .leading)
      if let button { SmallButton(title: button.title, action: button.action) }
    }
    .padding(Sizes.composerNoticePadding)
    .background(Colors.ground2, in: shape).overlay { shape.strokeBorder(look.colors.cardEdge) }
    .padding(.horizontal, Sizes.marginBanner).padding(.bottom, Sizes.composerPadding)
  }
}

private struct OpenFieldView: View {
  @Environment(\.look) private var look
  @FocusState private var isInUse: Bool
  let field: OpenField
  let onAction: (FieldAction) -> Void

  var body: some View {
    let height = look.isLarge ? Sizes.largestField : Sizes.messageField
    VStack(spacing: Sizes.composerGap) {
      if !field.suggestions.isEmpty { SuggestionList(suggestions: field.suggestions) { onAction(.choose(suggestion: $0)) } }
      if let strip { strip }
      if !field.files.isEmpty { FileTray(files: field.files) { onAction(.removeFile(id: $0)) } retry: { onAction(.retryFile(id: $0)) } }
      if let left = field.left {
        Text(verbatim: left < 0 ? Words.e1NCharactersTooMany(n: -left) : Words.e1NCharactersLeft(n: left)).type(Type.extraSmall).foregroundStyle(left < 0 ? Colors.danger : look.colors.textQuiet)
          .frame(maxWidth: .infinity, alignment: .leading).padding(.leading, Sizes.fieldPadding)
      }
      HStack(alignment: .bottom, spacing: Sizes.composerGap) {
        Button { onAction(.attach) } label: {
          Text(verbatim: "+").type(Type.heading.regular).foregroundStyle(Colors.textStrong).frame(width: Sizes.attachButtonWidth, height: height).contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilityLabel(Text(verbatim: Words.dAChannelAttachAPhotoOrFile()))
        HStack(alignment: .top, spacing: Sizes.fieldGap) {
          Text(verbatim: "›").type(Type.field.bold).foregroundStyle(look.colors.accentSign).accessibilityHidden(true)
          TextField(text: Binding(get: { field.text }, set: { if $0 != field.text { onAction(.edit($0)) } }), prompt: Text(verbatim: look.isLarge ? Words.dmCallMessage() : name).foregroundStyle(look.colors.textQuiet), axis: .vertical) { Text(verbatim: name) }
            .lineLimit(1...(look.isLarge ? 3 : Sizes.messageFieldMaxLines)).type(Type.field).foregroundStyle(look.colors.textBody).focused($isInUse)
            .accessibilityLabel(Text(verbatim: name)).accessibilityIdentifier(BoxedField.identifier)
        }
        .padding(.horizontal, Sizes.fieldPadding).padding(.vertical, Sizes.composerPaddingVertical - 1).frame(minHeight: height)
        .contentShape(Rectangle())
        // no role: the space around the text belongs to the field, which has the role.
        .onTapGesture { isInUse = true }
        .fieldBox(isInUse ? .inUse : .atRest, isInUse: true) // with more contrast its border is thick in any case
        SendButton(size: look.isLarge ? Sizes.largestSend : Sizes.messageField, isOff: !field.canSend) { onAction(.send) }
      }
    }
    .padding(.horizontal, Sizes.composerPadding).padding(.bottom, Sizes.composerPadding)
  }

  private var name: String {
    switch field.place {
    case .channel(let name): Words.shellComposerLabel(channel: name)
    case .dm(let title): Words.shellDmPlaceholder(name: title)
    case .thread: Words.threadComposer()
    }
  }

  private var strip: FieldStrip? {
    if field.editing { return FieldStrip(text: Words.e1EditingYourMessage(), name: nil) { onAction(.cancel) } }
    switch field.reply {
    case .to(let name, _): return FieldStrip(text: Words.shellComposerReplying(name: name), name: name) { onAction(.cancel) }
    case .deleted: return FieldStrip(text: Words.shellMessageReplyDeleted(), name: nil) { onAction(.cancel) }
    case nil: return nil
    }
  }
}

private struct SendButton: View {
  @Environment(\.look) private var look
  let size: CGFloat
  let isOff: Bool
  let send: () -> Void

  var body: some View {
    Button(action: send) {
      Icons.send.resizable().frame(width: Sizes.headerIcon, height: Sizes.headerIcon).foregroundStyle(isOff ? look.colors.textQuiet : Colors.inkOnAccent)
        .frame(width: size, height: size).background(isOff ? Colors.surfaceHigh : Colors.accent, in: RoundedRectangle(cornerRadius: Sizes.radiusButton)).contentShape(Rectangle())
    }
    .buttonStyle(.plain).disabled(isOff).accessibilityLabel(Text(verbatim: Words.shellComposerSend()))
  }
}

/// Above the field: what is being answered or changed, and the way out of it.
private struct FieldStrip: View {
  @Environment(\.look) private var look
  let text: String
  let name: String?
  let cancel: () -> Void

  var body: some View {
    HStack(spacing: Sizes.fieldGap) {
      Text(marked).type(Type.interface).foregroundStyle(look.colors.textQuiet).frame(maxWidth: .infinity, alignment: .leading)
      Button(action: cancel) {
        Icons.close.resizable().frame(width: Sizes.serverSwitchIcon, height: Sizes.serverSwitchIcon).foregroundStyle(look.colors.textQuiet).frame(width: Sizes.touchTarget, height: Sizes.touchTarget).contentShape(Rectangle())
      }
      .buttonStyle(.plain).accessibilityLabel(Text(verbatim: name == nil ? Words.adminCancel() : Words.shellComposerReplyCancel()))
      .padding(.vertical, (Sizes.replyStrip - Sizes.touchTarget) / 2)
    }
    .padding(.leading, Sizes.fieldPadding).frame(minHeight: Sizes.replyStrip)
    .background(Colors.surface)
    .overlay(alignment: .leading) { look.colors.accentSign.frame(width: Sizes.previewEdge) }
    .clipShape(UnevenRoundedRectangle(bottomTrailingRadius: Sizes.radiusButton, topTrailingRadius: Sizes.radiusButton))
  }

  /// The name stands out of the sentence.
  private var marked: AttributedString {
    var whole = AttributedString(text)
    if let name, let range = whole.range(of: name) { whole[range].foregroundColor = Colors.text }
    return whole
  }
}

private struct SuggestionList: View {
  @Environment(\.look) private var look
  let suggestions: [Suggestion]
  let choose: (String) -> Void

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusCard)
    VStack(spacing: 0) {
      ForEach(suggestions.prefix(Sizes.mentionListMaxRows)) { suggestion in
        Button { choose(suggestion.id) } label: {
          HStack(spacing: Sizes.rowGap) {
            sign(suggestion.what)
            Text(verbatim: name(suggestion.what)).type(Type.body).foregroundStyle(Colors.text).multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
          }
          .padding(.horizontal, Sizes.fieldPadding).frame(minHeight: Sizes.touchTarget)
        }
        .buttonStyle(RowStyle())
      }
    }
    .background(Colors.surface2, in: shape).overlay { shape.strokeBorder(look.colors.cardEdge) }
  }

  @ViewBuilder private func sign(_ what: Suggestion.What) -> some View {
    switch what {
    case .person(let person): Avatar(person: person, size: Sizes.avatarVoiceRow)
    case .everyone: Text(verbatim: "@").type(Type.body).foregroundStyle(look.colors.textQuiet).accessibilityHidden(true)
    case .channel: Text(verbatim: "#").type(Type.body).foregroundStyle(look.colors.textQuiet).accessibilityHidden(true)
    case .emoji(let ref, _): SignView(sign: .picture(ref), size: Sizes.avatarVoiceRow).accessibilityHidden(true)
    }
  }

  private func name(_ what: Suggestion.What) -> String {
    switch what {
    case .person(let person): person.name
    case .everyone: Words.shellComposerMentionEveryone()
    case .channel(let name): name
    case .emoji(_, let name): ":\(name):"
    }
  }
}
