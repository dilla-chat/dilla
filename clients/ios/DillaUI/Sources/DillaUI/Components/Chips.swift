import ScreenModels
import SwiftUI

/// An emoji of the phone's, or one of the server's own.
struct SignView: View {
  @Environment(\.pictures) private var pictures
  let sign: Reaction.Sign
  let size: CGFloat

  var body: some View {
    switch sign {
    case .text(let text): // drawn: a sign is a picture, and who shows it says its name
      Image(size: CGSize(width: size * 1.3, height: size * 1.3)) { room in room.draw(Text(verbatim: text).font(.system(size: size)), at: CGPoint(x: size * 0.65, y: size * 0.65)) }
    case .picture(let ref): pictures.picture(ref).frame(width: size, height: size).clipShape(RoundedRectangle(cornerRadius: Sizes.radiusTag))
    }
  }
}

/// The reactions under a message, and "+" for another one.
struct ReactionChips: View {
  let reactions: [Reaction]
  let react: (String) -> Void
  let more: () -> Void

  var body: some View {
    Flow(gap: Sizes.chipRowGap) {
      ForEach(reactions) { reaction in
        Button { react(reaction.id) } label: { ReactionChip(reaction: reaction) }.buttonStyle(.plain).accessibilityLabel(Text(verbatim: reaction.spoken))
      }
      Button(action: more) { AddChip() }.buttonStyle(.plain).accessibilityLabel(Text(verbatim: Words.dEAMoreEmoji()))
    }
  }
}

struct ReactionChip: View {
  @Environment(\.look) private var look
  let reaction: Reaction

  var body: some View {
    HStack(spacing: Sizes.chipGap) {
      SignView(sign: reaction.sign, size: Type.interface.at(look.textFactor).size)
      Text(verbatim: "\(reaction.count)").type(reaction.yours ? Type.interface.bold : Type.interface).foregroundStyle(Colors.text)
    }
    .padding(.horizontal, Sizes.chipPadding).frame(minHeight: Sizes.chip)
    .background(reaction.yours ? Colors.tintAccent : Colors.surface, in: Capsule())
    .overlay { Capsule().strokeBorder(reaction.yours ? look.colors.accentSign : look.colors.cardEdge) }
    .chipTarget()
  }
}

private struct AddChip: View {
  @Environment(\.look) private var look

  var body: some View {
    Text(verbatim: "+").type(Type.body).foregroundStyle(Colors.textStrong).frame(minWidth: Sizes.chip, minHeight: Sizes.chip)
      .overlay { Capsule().strokeBorder(look.colors.controlEdge, style: StrokeStyle(lineWidth: 1, dash: [Sizes.previewEdge])) }
      .chipTarget()
  }
}

extension View {
  /// A chip is lower than a finger needs, so what is around it takes the tap too.
  fileprivate func chipTarget() -> some View { padding(.vertical, (Sizes.touchTarget - Sizes.chip) / 2).frame(minWidth: Sizes.touchTarget, alignment: .leading).contentShape(Rectangle()) }
}

/// "2 replies · last 20:14": opens the thread.
struct ThreadChipView: View {
  @Environment(\.look) private var look
  let thread: ThreadChip
  let open: () -> Void

  var body: some View {
    let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(spacing: Sizes.chipGap))
    Button(action: open) {
      layout {
        Text(verbatim: Words.threadSummaryOther(count: thread.replies)).type(Type.interface.bold).foregroundStyle(look.colors.accentSign)
        Text(verbatim: look.isLarge ? Words.threadSummaryLast(time: thread.last) : "· \(Words.threadSummaryLast(time: thread.last))").type(Type.interface).foregroundStyle(look.colors.textQuiet)
      }
      .padding(.horizontal, Sizes.threadChipPadding).padding(.vertical, look.isLarge ? Sizes.dropdownPadding : 0).frame(minHeight: Sizes.threadChip)
      .overlay { RoundedRectangle(cornerRadius: Sizes.radiusRow).strokeBorder(look.colors.controlEdge) }
      .padding(.vertical, (Sizes.touchTarget - Sizes.threadChip) / 2).contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .isOneButton().accessibilityLabel(Text(verbatim: thread.spoken))
  }
}

/// Puts views beside each other and goes on in the next line when there is no room.
struct Flow: Layout {
  let gap: CGFloat
  /// Between two lines. What is as high as a finger needs has its room already.
  var lineGap: CGFloat = 0

  func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Void) -> CGSize {
    let places = places(in: proposal.width ?? .infinity, of: subviews)
    return CGSize(width: places.map(\.maxX).max() ?? 0, height: places.map(\.maxY).max() ?? 0)
  }

  func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Void) {
    for (view, place) in zip(subviews, places(in: bounds.width, of: subviews)) {
      view.place(at: CGPoint(x: bounds.minX + place.minX, y: bounds.minY + place.minY), proposal: ProposedViewSize(place.size))
    }
  }

  private func places(in width: CGFloat, of subviews: Subviews) -> [CGRect] {
    var at = CGPoint.zero, line: CGFloat = 0
    return subviews.map { view in
      let size = view.sizeThatFits(ProposedViewSize(width: width.isFinite ? width : nil, height: nil))
      if at.x > 0, at.x + size.width > width { (at, line) = (CGPoint(x: 0, y: at.y + line + lineGap), 0) }
      defer { (at.x, line) = (at.x + size.width + gap, max(line, size.height)) }
      return CGRect(origin: at, size: size)
    }
  }
}

extension ThreadChip {
  /// "2 replies · last 20:14"
  var spoken: String { "\(Words.threadSummaryOther(count: replies)) · \(Words.threadSummaryLast(time: last))" }
}
