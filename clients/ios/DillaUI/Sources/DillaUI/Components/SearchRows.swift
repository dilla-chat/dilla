import ScreenModels
import SwiftUI

/// One of a few to choose, side by side. Where they do not fit, they take another line.
struct Filters<Choice: Hashable>: View {
  @Environment(\.look) private var look
  let choices: [Choice]
  let chosen: Choice
  let word: (Choice) -> String
  let choose: (Choice) -> Void

  var body: some View {
    Flow(gap: Sizes.chipGap) {
      ForEach(choices.eachOnce(by: \.self), id: \.self) { choice in
        let isChosen = choice == chosen, shape = RoundedRectangle(cornerRadius: Sizes.searchChip / 2)
        Button { choose(choice) } label: {
          Text(verbatim: word(choice)).type(isChosen ? Type.interface.semibold : Type.interface).foregroundStyle(isChosen ? Colors.accent2 : Colors.textStrong)
            .padding(.horizontal, Sizes.fieldPadding).frame(minHeight: Sizes.searchChip)
            .background(isChosen ? Colors.tintAccent : .clear, in: shape).overlay { shape.strokeBorder(isChosen ? look.colors.accentSign : look.colors.controlEdge) }
            .frame(minHeight: Sizes.touchTarget).contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilityLabel(Text(said: word(choice))).accessibilityAddTraits(isChosen ? .isSelected : [])
      }
    }
  }
}

/// A channel or a person that was found, with what is beside it. The "#" is a drawing.
struct FoundRow: View {
  @Environment(\.look) private var look
  let name: String
  let beside: String
  let query: String
  var hasSign = false
  let open: () -> Void

  var body: some View {
    let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(TwoEnds(gap: Sizes.foundRowGap))
    Button(action: open) {
      HStack(spacing: Sizes.foundRowGap) {
        layout {
          HStack(spacing: 0) {
            if hasSign { Text(verbatim: "# ").type(Type.body).foregroundStyle(look.colors.textQuiet) }
            Found(text: name, query: query, type: Type.body, color: Colors.text).lineLimit(look.isLarge ? 2 : 1).mayShorten()
          }
          Text(verbatim: beside).type(Type.interface).foregroundStyle(look.colors.textQuiet).lineLimit(look.isLarge ? 2 : 1).mayShorten()
        }
        .multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
        Text(verbatim: "›").type(Type.interface).foregroundStyle(look.colors.faintSign)
      }
      .padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.fieldGap).frame(minHeight: Sizes.foundRow)
    }
    .buttonStyle(RowStyle()).isOneButton().accessibilityLabel(Text(said: "\(name.isolated) · \(beside.isolated)"))
    .overlay(alignment: .bottom) { look.colors.hairline.frame(height: 1) }
  }
}

/// A message that was found. Without its words it is not there any more, and leads nowhere.
struct HitRow: View {
  @Environment(\.look) private var look
  let hit: Hit
  let query: String
  let open: () -> Void

  var body: some View {
    Group {
      if hit.excerpt == nil { row.accessibilityElement(children: .ignore) } else { Button(action: open) { row }.buttonStyle(RowStyle()).isOneButton() }
    }
    .accessibilityLabel(Text(said: [author.isolated, place.isolated, text.isolated, hit.time].joined(separator: " · ")))
    .overlay(alignment: .bottom) { look.colors.hairline.frame(height: 1) }
  }

  private var author: String {
    switch hit.author {
    case .you: Words.workspaceGroupYou()
    case .named(let name): name.plain
    case .unknown: Words.mentionUnknownUser()
    }
  }
  private var place: String {
    switch hit.place {
    case .channel(let name), .group(let name): name.plain
    case .direct: Words.activityDm()
    }
  }
  private var text: String { hit.excerpt?.words ?? Words.searchUnavailable() }

  private var row: some View {
    VStack(alignment: .leading, spacing: Sizes.rowPreviewGap) {
      let isChannel = if case .channel = hit.place { true } else { false }
      let who = Text(verbatim: author).type(Type.interface.bold).foregroundStyle(Colors.text)
      let spot = Text(verbatim: isChannel ? "#\(place.isolated)" : place).type(Type.interface).foregroundStyle(look.colors.textQuiet)
      let time = Text(verbatim: hit.time).type(Type.interface).foregroundStyle(look.colors.textQuiet)
      if look.isLarge {
        who.lineLimit(2).mayShorten()
        spot
        time
      } else {
        NameLine(gap: Sizes.fieldGap) {
          who.lineLimit(1).mayShorten()
          spot.lineLimit(1).mayShorten()
          time.lineLimit(1)
        }
      }
      if case .text(let words) = hit.excerpt?.kind { Found(text: words, query: query, type: Type.interfaceLarge, color: Colors.textStrong) } else { Text(verbatim: text).type(Type.interfaceLarge).foregroundStyle(look.colors.textQuiet) }
    }
    .multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
    .padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.foundRowGap).frame(minHeight: Sizes.touchTarget)
  }
}

/// What somebody wrote, and in it what the search found: on a ground, and with more contrast underlined as well.
private struct Found: View {
  @Environment(\.look) private var look
  let text: String
  let query: String
  let type: TypeToken
  let color: Color

  var body: some View {
    var whole = AttributedString(), at = text.startIndex
    for match in matches(text, query) {
      whole += AttributedString(text[at..<match.lowerBound])
      var piece = AttributedString(text[match])
      (piece.backgroundColor, piece.foregroundColor) = (Colors.tintFound, Colors.text)
      if look.contrast { piece.underlineStyle = .single }
      whole += piece
      at = match.upperBound
    }
    whole += AttributedString(text[at...])
    return Text(whole).type(type).foregroundStyle(color)
  }
}

/// One at the left with what the other leaves, and one at the right edge that takes less than half of the line.
private struct TwoEnds: Layout {
  static let most = 0.46
  let gap: CGFloat

  private func widths(_ width: CGFloat, _ subviews: Subviews) -> [CGFloat] {
    let right = min(subviews[1].sizeThatFits(.unspecified).width, width * Self.most)
    return [max(width - right - gap, 0), right]
  }
  func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
    guard subviews.count == 2 else { return .zero }
    let width = proposal.width ?? subviews.map { $0.sizeThatFits(.unspecified).width }.reduce(gap, +)
    let heights = zip(subviews, widths(width, subviews)).map { $0.sizeThatFits(ProposedViewSize(width: $1, height: nil)).height }
    return CGSize(width: width, height: heights.max() ?? 0)
  }
  func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
    guard subviews.count == 2 else { return }
    let widths = widths(bounds.width, subviews)
    subviews[0].place(at: CGPoint(x: bounds.minX, y: bounds.midY), anchor: .leading, proposal: ProposedViewSize(width: widths[0], height: nil))
    subviews[1].place(at: CGPoint(x: bounds.maxX, y: bounds.midY), anchor: .trailing, proposal: ProposedViewSize(width: widths[1], height: nil))
  }
}
