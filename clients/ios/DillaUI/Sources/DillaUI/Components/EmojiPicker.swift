import ScreenModels
import SwiftUI

/// Every emoji for a reaction: those used last, the server's own, and all of them. At a large text half of the page would hold two rows of them.
struct EmojiPicker: View {
  @Environment(\.look) private var look
  @FocusState private var isInUse: Bool
  let state: EmojiState
  /// Over a conversation it can be pulled up to the full height.
  var canGrow = false
  let onAction: (EmojiAction) -> Void
  let onClose: () -> Void

  var body: some View {
    BottomSheet(size: look.isLarge ? .full : .half, title: Words.shellComposerEmoji(), titled: .spoken, canGrow: canGrow, onClose: onClose) {
      VStack(alignment: .leading, spacing: 0) {
        HStack(spacing: Sizes.fieldGap) {
          Icons.search.resizable().frame(width: Sizes.rowIcon, height: Sizes.rowIcon).foregroundStyle(look.colors.textQuiet)
          TextField(text: Binding(get: { state.query }, set: { if $0 != state.query { onAction(.search($0)) } })) { EmptyView() }
            .type(Type.body).foregroundStyle(Colors.text).focused($isInUse).autocorrectionDisabled().textInputAutocapitalization(.never)
            .hint(Words.e2SearchEmoji(), isShown: state.query.isEmpty, Type.body).frame(minHeight: Sizes.touchTarget).accessibilityLabel(Text(said: Words.e2SearchEmoji()))
        }
        .padding(.horizontal, Sizes.fieldPadding).contentShape(Rectangle())
        // no role: the space around the text belongs to the field, which has the role.
        .onTapGesture { isInUse = true }
        .fieldBox(isInUse ? .inUse : .atRest).padding(.horizontal, Sizes.sheetRowPadding)
        tabs
        if !state.query.allSatisfy(\.isWhitespace), state.groups.allSatisfy(\.emoji.isEmpty) {
          Text(verbatim: Words.emojiPickerEmpty()).type(Type.interfaceLarge).foregroundStyle(look.colors.textQuiet).padding(.horizontal, Sizes.sheetRowPadding).padding(.vertical, Sizes.rowGap).announced(Words.emojiPickerEmpty())
        }
        // At 390 wide these are the seven columns of the design; a narrower phone gets six rather than cells that are too small.
        LazyVGrid(columns: [GridItem(.adaptive(minimum: Sizes.emojiButton), spacing: Sizes.emojiGridGap)], spacing: Sizes.emojiGridGap) {
          ForEach(state.groups.indices, id: \.self) { at in
            Section {
              ForEach(state.groups[at].emoji.eachOnce(by: \.self), id: \.self) { emoji in
                Button { onAction(.choose(emoji)) } label: { SignView(emoji: emoji, size: Sizes.emojiGridSize).frame(maxWidth: .infinity, minHeight: Sizes.emojiButton).contentShape(Rectangle()) }
                  .buttonStyle(.plain).accessibilityLabel(Text(said: emoji.name))
              }
            } header: {
              if let title = state.groups[at].title.flatMap(name) { Capitals(text: title).foregroundStyle(look.colors.textQuiet).frame(maxWidth: .infinity, alignment: .leading).padding(.top, Sizes.rowGap).accessibilityAddTraits(.isHeader) }
            }
          }
        }
        .padding(.horizontal, Sizes.dropdownPadding)
      }
    }
  }

  private var tabs: some View {
    Flow(gap: Sizes.emojiTabGap) {
      ForEach(EmojiTab.allCases.filter { name($0) != nil }, id: \.self) { tab in
        let isChosen = tab == state.tab
        Button { onAction(.tab(tab)) } label: {
          Text(verbatim: name(tab) ?? "").type(isChosen ? Type.interface.bold : Type.interface).foregroundStyle(isChosen ? Colors.text : look.colors.textQuiet)
            .padding(.vertical, Sizes.composerGap)
            .overlay(alignment: .bottom) { if isChosen { look.colors.accentSign.frame(height: Sizes.tabActiveLine) } }
            .frame(minWidth: Sizes.touchTarget, minHeight: Sizes.touchTarget).contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilityAddTraits(isChosen ? .isSelected : [])
      }
    }
    .padding(.horizontal, Sizes.chipPadding)
  }

  private func name(_ tab: EmojiTab) -> String? {
    switch tab {
    case .recent: Words.e2Recent()
    case .server: state.server
    case .all: Words.e2All()
    }
  }
}
