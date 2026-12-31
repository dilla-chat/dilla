import ScreenModels
import SwiftUI

/// A message's text laid out by the sender's markdown (round 5, R5-C): each block draws its range of the spans, so a reader hears
/// and presses the spans as before.
struct MessageBlocks: View {
  @Environment(\.look) private var look
  let spans: [Span]
  let blocks: [MessageBlock]
  var opened: Set<Int> = []
  var ink: Color?
  let onAction: (MessageAction) -> Void

  var body: some View {
    VStack(alignment: .leading, spacing: look.step(Sizes.codeBlockAbove, smallest: Sizes.codeBlockAboveSmallest, large: Sizes.codeBlockAboveLarge)) {
      ForEach(blocks.indices, id: \.self) { at in block(blocks[at]) }
    }
  }

  @ViewBuilder private func block(_ block: MessageBlock) -> some View {
    switch block {
    case .text(let range): text(range)
    case .heading(_, let range): text(range, token: Type.messageBody.bold)
    case .quote(let range):
      HStack(spacing: Sizes.quoteBarGap) {
        look.colors.faintSign.frame(width: Sizes.quoteBar).frame(maxHeight: .infinity)
        text(range, ink: look.colors.textQuiet)
      }
      .fixedSize(horizontal: false, vertical: true)
    case .code(let at, let language):
      if case .code(let code) = spans[at] { CodeBlock(code: code, language: language, at: at) { onAction(.copyCode(at: at)) } }
    case .list(let ordered, let start, let items):
      VStack(alignment: .leading, spacing: 0) {
        ForEach(items.indices, id: \.self) { index in
          item(ordered ? "\(start + index)." : "•", items[index].spans)
          if let nested = items[index].nested {
            VStack(alignment: .leading, spacing: 0) {
              ForEach(nested.items.indices, id: \.self) { inner in item(nested.ordered ? "\(nested.start + inner)." : "◦", nested.items[inner]) }
            }
            .padding(.leading, Sizes.quoteBarGap * 2)
          }
        }
      }
    case .table(let head, let rows):
      ScrollView(.horizontal) {
        Grid(alignment: .leading, horizontalSpacing: Sizes.codeBlockPaddingSide, verticalSpacing: Sizes.quoteBelow) {
          GridRow { ForEach(head.indices, id: \.self) { text(head[$0], token: Type.messageBody.bold) } }
          ForEach(rows.indices, id: \.self) { row in
            Divider().gridCellUnsizedAxes(.horizontal)
            GridRow { ForEach(rows[row].indices, id: \.self) { text(rows[row][$0]) } }
          }
        }
      }
      .scrollIndicators(.hidden)
    }
  }

  private func item(_ sign: String, _ range: Range<Int>) -> some View {
    HStack(alignment: .firstTextBaseline, spacing: Sizes.quoteBarGap) {
      Text(verbatim: sign).type(Type.messageBody).foregroundStyle(look.colors.textQuiet).unheard()
      text(range)
    }
  }

  private func text(_ range: Range<Int>, token: TypeToken = Type.messageBody, ink: Color? = nil) -> some View {
    MessageText(spans: spans, opened: opened, ink: ink ?? self.ink, range: range, token: token, onAction: onAction).frame(maxWidth: .infinity, alignment: .leading)
  }
}

/// Where each code block's "copy" stands, by the block's place among the spans.
struct CopyPlaces: PreferenceKey {
  static let defaultValue: [Int: Anchor<CGRect>] = [:]
  static func reduce(value: inout [Int: Anchor<CGRect>], nextValue: () -> [Int: Anchor<CGRect>]) { value.merge(nextValue()) { $1 } }
}

/// A fenced block: a top row with its language and "copy", then the code, which does not wrap and scrolls sideways under a fade.
struct CodeBlock: View {
  @Environment(\.look) private var look
  @State private var copied = 0
  let code: String
  let language: String?
  /// Its place among the spans: where the message puts the stop of its "copy".
  let at: Int
  let copy: () -> Void

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.codeBlockRadius), side = Sizes.codeBlockPaddingSide
    VStack(alignment: .leading, spacing: 0) {
      HStack(spacing: 0) {
        Text(verbatim: language ?? "").type(Type.codeLanguage).foregroundStyle(look.colors.textQuiet).lineLimit(1).frame(maxWidth: .infinity, alignment: .leading)
        Button {
          copy()
          copied += 1
        } label: {
          Text(verbatim: copied > 0 ? Words.d2ChangeRowCopied() : Words.d2CodeCopy()).type(Type.codeCopy).foregroundStyle(look.colors.accentSign)
            .frame(minWidth: Sizes.codeCopyTarget, minHeight: Sizes.codeCopyTarget).contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilityLabel(Text(said: Words.d2CodeCopyTheCode()))
        .anchorPreference(key: CopyPlaces.self, value: .bounds) { [at: $0] }
      }
      .padding(.leading, side)
      .frame(minHeight: look.step(Sizes.codeBlockHead, smallest: Sizes.codeBlockHeadSmallest, large: Sizes.codeBlockHeadLarge))
      ScrollView(.horizontal) {
        Text(verbatim: code).type(Type.code).foregroundStyle(look.colors.textBody).fixedSize()
          .padding(.horizontal, side).padding(.top, look.step(Sizes.codeBlockPaddingTop, smallest: Sizes.codeBlockPaddingTopSmallest, large: Sizes.codeBlockPaddingTopLarge))
          .padding(.bottom, side)
      }
      .scrollIndicators(.hidden)
      // Only the alpha of the mask counts: the code fades out at the right edge.
      .mask { HStack(spacing: 0) { Rectangle(); LinearGradient(colors: [Colors.ground, Colors.ground.opacity(0)], startPoint: .leading, endPoint: .trailing).frame(width: Sizes.codeFade) } }
    }
    .background(Colors.surface, in: shape).overlay { shape.strokeBorder(look.colors.hairline) }
    .task(id: copied) {
      // "copied" stands for two seconds, then "copy" again.
      guard copied > 0 else { return }
      try? await Task.sleep(for: .seconds(2))
      if !Task.isCancelled { copied = 0 }
    }
  }
}
