import ScreenModels
import SwiftUI

/// An emoji of the phone's, or one of the server's own.
struct SignView: View {
  @Environment(\.pictures) private var pictures
  let emoji: Emoji
  let size: CGFloat

  var body: some View {
    switch emoji {
    case .sign(let text, _): // drawn: a sign is a picture, and who shows it says its name
      Image(size: CGSize(width: size * 1.3, height: size * 1.3)) { room in room.draw(Text(verbatim: text).font(.system(size: size)), at: CGPoint(x: size * 0.65, y: size * 0.65)) }
    case .own(let ref, _): pictures.picture(ref).frame(width: size, height: size).clipShape(RoundedRectangle(cornerRadius: Sizes.radiusTag))
    }
  }
}

/// The reactions under a message. A tap adds this person or takes them out, a long press tells who it was. `canReact`: with a "+" at
/// the end. `all`: also those that have no room at first. `silent`: the message's stop says them and offers them.
struct ReactionChips: View {
  let reactions: [Reaction]
  var canReact = true
  var all = false
  var silent = false
  let onAction: (MessageAction) -> Void

  var body: some View {
    let reactions = reactions.eachOnce(by: \.emoji), shown = reactions.shown(all: all), more = reactions.count - shown.count
    Flow(gap: Sizes.chipRowGap) {
      // each once: they are of those above.
      ForEach(shown, id: \.emoji) { reaction in
        Button { onAction(reaction.tapped(canReact: canReact)) } label: { ReactionChip(reaction: reaction) }.buttonStyle(.plain)
          // no role: a reader has "Who reacted" in the message's list. It takes the finger before the message's own long press.
          .highPriorityGesture(LongPressGesture().onEnded { _ in onAction(.whoReacted(reaction.emoji)) })
          .accessibilityLabel(Text(said: reaction.spoken))
      }
      if more > 0 { Button { onAction(.showReactions) } label: { DashedChip(sign: Words.d4N(n: more)) }.buttonStyle(.plain).accessibilityLabel(Text(said: Words.d4NMore(n: more))) }
      if canReact { Button { onAction(.moreEmoji) } label: { DashedChip(sign: "+") }.buttonStyle(.plain).accessibilityLabel(Text(said: Words.dEAMoreEmoji())) }
    }
    .unheard(if: silent)
  }
}

extension [Reaction] {
  fileprivate func shown(all: Bool) -> [Reaction] { all ? self : Array(prefix(Sizes.reactionsShown)) }
  private func more(all: Bool) -> String? { count > shown(all: all).count ? Words.d4NMore(n: count - shown(all: all).count) : nil }

  /// What a reader hears of them: as many as are drawn.
  func spoken(all: Bool) -> [String] { shown(all: all).map(\.spoken) + [more(all: all)].compactMap(\.self) }

  func parts(canReact: Bool, all: Bool) -> [MessagePart] {
    shown(all: all).map { MessagePart(title: $0.spoken, does: $0.tapped(canReact: canReact)) }
      + [more(all: all).map { MessagePart(title: $0, does: .showReactions) }, canReact && !isEmpty ? MessagePart(title: Words.dEAMoreEmoji(), does: .moreEmoji) : nil].compactMap(\.self)
  }
}

extension Reaction {
  fileprivate func tapped(canReact: Bool) -> MessageAction { canReact ? .react(emoji) : .whoReacted(emoji) }

  /// "Thumbs up, 3 reactions, including yours"
  var spoken: String {
    let name = emoji.name.prefix(1).uppercased() + emoji.name.dropFirst()
    return yours ? Words.dAChannelEmojiNReactionsIncludingYours(emoji: name, n: count) : Words.dAChannelEmojiNReactions(emoji: name, n: count)
  }
}

struct ReactionChip: View {
  @Environment(\.look) private var look
  let reaction: Reaction

  var body: some View {
    HStack(spacing: Sizes.chipGap) {
      SignView(emoji: reaction.emoji, size: Type.interface.at(look.textFactor).size)
      Text(verbatim: "\(reaction.count)").type(reaction.yours ? Type.interface.bold : Type.interface).foregroundStyle(Colors.text)
    }
    .padding(.horizontal, Sizes.chipPadding).frame(minHeight: Sizes.chip)
    .background(reaction.yours ? Colors.tintAccent : Colors.surface, in: Capsule())
    .overlay { Capsule().strokeBorder(reaction.yours ? look.colors.accentSign : look.colors.cardEdge) }
    .chipTarget()
  }
}

/// Something that can be added or shown: "+", "+2".
private struct DashedChip: View {
  @Environment(\.look) private var look
  let sign: String

  var body: some View {
    Text(verbatim: sign).type(Type.interface).foregroundStyle(Colors.textStrong).padding(.horizontal, sign.count > 1 ? Sizes.chipPadding : 0).frame(minWidth: Sizes.chip, minHeight: Sizes.chip)
      .overlay { Capsule().strokeBorder(look.colors.controlEdge, style: .dashes) }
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
    .isOneButton().accessibilityLabel(Text(said: thread.spoken))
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
