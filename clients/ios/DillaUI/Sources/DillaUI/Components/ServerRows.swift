import ScreenModels
import SwiftUI

/// The servers of this person under the header of Home, by instance when there is more than one: most people have no other.
struct ServersDropdown<Below: View>: View {
  @Environment(\.look) private var look
  let state: ServersState
  let open: (RemoteId) -> Void
  let actions: (RemoteId) -> Void
  let remove: (Host) -> Void
  /// What follows the servers, and scrolls with them.
  @ViewBuilder let below: Below

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusDropdown), groups = state.groups.eachOnce()
    AtMost(height: .infinity, fills: false) {
      ScrollView {
        LazyVStack(alignment: .leading, spacing: 0) {
          ForEach(groups) { group in
            if groups.count > 1 { InstanceHeading(group: group) { remove(group.instance) } }
            ForEach(group.servers.eachOnce(), id: \.id.key) { server in ServerRowView(row: server, isReachable: group.reachable) { open(server.id) } actions: { actions(server.id) } }
          }
          below
        }
        .padding(Sizes.dropdownPadding)
      }
      .scrollBounceBehavior(.basedOnSize)
    }
    .background(Colors.surface2, in: shape).clipShape(shape).overlay { shape.strokeBorder(look.colors.cardEdge) }
    .padding(.horizontal, Sizes.dropdownMargin).padding(.vertical, Sizes.dropdownRowPadding)
  }
}

/// Whose servers come next, and as whom this phone is there. Held, it asks whether to remove the instance.
struct InstanceHeading: View {
  @Environment(\.look) private var look
  let group: InstanceGroup
  let remove: () -> Void

  var body: some View {
    VStack(alignment: .leading, spacing: 0) {
      NamesOfPlace(gap: Sizes.dropdownLineGap, least: Sizes.dropdownInstance) {
        Text(verbatim: group.instance.shown).type(Type.micro.regular)
        Text(verbatim: "@\(group.handle)").type(Type.micro.regular.asWritten)
        look.colors.cardEdge.frame(height: 1)
      }
      .foregroundStyle(look.colors.textQuiet).padding(.horizontal, Sizes.dropdownRowPadding)
      .modifier(Held(action: remove))
      .accessibilityElement(children: .ignore)
      .accessibilityLabel(Text(said: line.plain)).accessibilityAddTraits(.isHeader)
      .offers([ReaderAction(Words.c3Remove(), remove)])
      if !group.reachable {
        Text(verbatim: group.lastSeen.map { Words.c3CantBeReachedRightNow(time: $0) } ?? Words.c3CantBeReached()).type(Type.interface).foregroundStyle(Colors.warn)
          .fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, Sizes.dropdownRowPadding).padding(.bottom, Sizes.rowPreviewGap)
          .modifier(Held(action: remove))
      }
    }
  }

  /// Each part takes the finger itself. Around both, the system would find that a finger does not reach what a reader names.
  private struct Held: ViewModifier {
    let action: () -> Void
    // no role: a heading is nothing to press. A reader has "Remove" in its list.
    func body(content: Content) -> some View { content.contentShape(Rectangle()).onLongPressGesture(perform: action) }
  }

  /// "midgard.example · @ada"
  var line: String { "\(group.instance.shown.isolated) · \("@\(group.handle)".isolated)" }
}

/// The instance at the left, the handle at the right, and a line between them. Neither name is ever cut: where they do not fit beside
/// each other, the handle goes below.
private struct NamesOfPlace: Layout {
  let gap: CGFloat
  let least: CGFloat

  private func sizes(_ width: CGFloat, _ parts: Subviews) -> (place: CGSize, who: CGSize, fits: Bool) {
    let one = parts.prefix(2).map { $0.sizeThatFits(.unspecified) }
    if one[0].width + one[1].width + 2 * gap <= width { return (one[0], one[1], true) }
    let two = parts.prefix(2).map { $0.sizeThatFits(ProposedViewSize(width: width, height: nil)) }
    return (two[0], two[1], false)
  }

  func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Void) -> CGSize {
    let width = proposal.replacingUnspecifiedDimensions(by: CGSize(width: Sizes.screenWidth, height: 0)).width, of = sizes(width, subviews)
    return CGSize(width: width, height: max(least, of.fits ? max(of.place.height, of.who.height) : of.place.height + of.who.height))
  }

  func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Void) {
    let of = sizes(bounds.width, subviews)
    if of.fits {
      subviews[0].place(at: CGPoint(x: bounds.minX, y: bounds.midY), anchor: .leading, proposal: ProposedViewSize(of.place))
      subviews[1].place(at: CGPoint(x: bounds.maxX, y: bounds.midY), anchor: .trailing, proposal: ProposedViewSize(of.who))
      subviews[2].place(at: CGPoint(x: bounds.minX + of.place.width + gap, y: bounds.midY), anchor: .leading, proposal: ProposedViewSize(width: bounds.width - of.place.width - of.who.width - 2 * gap, height: 1))
    } else {
      let top = bounds.midY - (of.place.height + of.who.height) / 2
      subviews[0].place(at: CGPoint(x: bounds.minX, y: top), proposal: ProposedViewSize(of.place))
      subviews[1].place(at: CGPoint(x: bounds.minX, y: top + of.place.height), proposal: ProposedViewSize(of.who))
      subviews[2].place(at: CGPoint(x: bounds.minX, y: top), proposal: .zero)
    }
  }
}

/// One more server or instance, and by which way.
struct AddRow: View {
  @Environment(\.look) private var look
  let title: String
  let hint: String
  let isRound: Bool
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      HStack(spacing: Sizes.dropdownRowGap) {
        Text(verbatim: "+").type(Type.large.regular).foregroundStyle(Colors.textStrong).fixedSize().frame(width: side, height: side)
          .overlay { RoundedRectangle(cornerRadius: isRound ? side / 2 : Sizes.radiusDropdown).strokeBorder(look.colors.controlEdge, style: .dashes) }
        let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(spacing: Sizes.dropdownRowGap))
        layout {
          Text(verbatim: title).type(Type.body).foregroundStyle(Colors.text).frame(maxWidth: .infinity, alignment: .leading)
          Text(verbatim: hint).type(Type.interface).foregroundStyle(look.colors.textQuiet)
        }
        .multilineTextAlignment(.leading)
      }
      .padding(.horizontal, Sizes.dropdownRowPadding).padding(.vertical, Sizes.rowPreviewGap).frame(minHeight: Sizes.dropdownAdd)
    }
    .buttonStyle(RowStyle())
    .isOneButton()
    .accessibilityLabel(Text(said: title)).accessibilityValue(Text(said: hint))
  }

  private var side: CGFloat { look.isLarge ? Sizes.touchTarget : Sizes.serverTile }
}

struct ServerRowView: View {
  @Environment(\.look) private var look
  @Environment(\.pictures) private var pictures
  let row: ServerRow
  /// Where its instance does not answer, the direct messages are still here.
  var isReachable = true
  let open: () -> Void
  let actions: () -> Void

  var body: some View {
    // What is muted counts nothing but mentions, as a channel does.
    let mark = row.mark.of(muted: row.muted), weight = row.isOpen ? 700 : mark.weight
    Button(action: open) {
      HStack(alignment: look.isLarge ? .top : .center, spacing: Sizes.dropdownRowGap) {
        tile
        let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: Sizes.rowPreviewGap)) : AnyLayout(HStackLayout(spacing: Sizes.rowGap))
        layout {
          VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
            Text(verbatim: row.name).type(Type.body.weight(weight)).foregroundStyle(row.isOpen ? Colors.text : row.muted ? look.colors.textQuiet : Colors.textStrong).lineLimit(look.isLarge ? 2 : 1).mayShorten()
            if let count { Text(verbatim: count).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet) }
          }
          .frame(maxWidth: .infinity, alignment: .leading)
          if row.isOpen { Icons.checkSelected.resizable().frame(width: Sizes.callBarIcon, height: Sizes.callBarIcon).foregroundStyle(look.colors.accentSign) }
          if row.muted { Text(verbatim: Words.cMuted()).type(Type.interface).foregroundStyle(look.colors.textQuiet) }
          if mark != .none { MarkTag(mark: mark) }
        }
        .multilineTextAlignment(.leading)
      }
      .padding(.horizontal, Sizes.dropdownRowPadding).padding(.vertical, look.isLarge ? Sizes.largestRowPadding : 0).frame(minHeight: Sizes.dropdownRow)
      .selectedRow(row.isOpen, edge: look.lengths.selectedEdge)
    }
    .buttonStyle(RowStyle())
    // no role: "Server actions" in the list of the row.
    .highPriorityGesture(LongPressGesture().onEnded { _ in actions() })
    .isOneButton()
    .accessibilityLabel(Text(said: row.name)).accessibilityValue(Text(said: [count ?? "", mark.spoken, row.muted ? Words.cMuted() : "", row.isOpen ? Words.c1C3ServerOpenNow() : ""].filter { !$0.isEmpty }.joined(separator: " · ")))
    .offers([ReaderAction(Words.createActions(), actions)])
  }

  private var count: String? { isReachable ? row.count?.words : Words.c3DirectMessagesStayReadable() }

  private var tile: some View {
    let shape = RoundedRectangle(cornerRadius: row.isOpen ? Sizes.radiusDropdown : Sizes.serverTile / 2)
    return Group {
      if let picture = row.picture { pictures.picture(picture) } else {
        (row.isOpen ? Colors.accent : Colors.hover).overlay { Text(verbatim: row.initials).font(.custom(Type.interface.bold.typeface, fixedSize: Type.interface.size)).foregroundStyle(row.isOpen ? Colors.inkOnAccent : Colors.textStrong) }
      }
    }
    .frame(width: Sizes.serverTile, height: Sizes.serverTile).clipShape(shape)
    .opacity(isReachable ? 1 : Double(Sizes.unreachableTileOpacity) / 100)
    .overlay { if row.isOpen { RoundedRectangle(cornerRadius: Sizes.radiusDropdown + Sizes.serverTileRingGap + Sizes.serverTileRing).strokeBorder(look.colors.accentSign, lineWidth: Sizes.serverTileRing).padding(-(Sizes.serverTileRingGap + Sizes.serverTileRing)) } }
    .accessibilityHidden(true)
  }
}

extension Mark {
  /// How much the name of a row stands out by what is unread there.
  fileprivate var weight: Int {
    switch self {
    case .none: 400
    case .new: 600
    case .mention: 700
    }
  }
}

extension ServerCount {
  /// "1 online · 3 in voice"; nobody in voice is not counted.
  var words: String { [Words.layoutSidebarOnline(n: online), inVoice > 0 ? Words.layoutSidebarInVoice(n: inVoice) : nil].compactMap(\.self).joined(separator: " · ") }
}

extension View {
  /// The row that is open now. With more contrast its edge is broader and it has an outline.
  func selectedRow(_ isSelected: Bool, edge: CGFloat = 0) -> some View { modifier(SelectedRow(isSelected: isSelected, edge: edge)) }
}

private struct SelectedRow: ViewModifier {
  @Environment(\.look) private var look
  let isSelected: Bool
  let edge: CGFloat

  func body(content: Content) -> some View {
    if isSelected {
      let shape = RoundedRectangle(cornerRadius: Sizes.radiusCard)
      content.background(Colors.surfaceHigh)
        .overlay(alignment: .leading) { look.colors.accentSign.frame(width: edge) }
        .clipShape(shape).overlay { if look.lengths.selectedOutline > 0 { shape.strokeBorder(look.colors.cardEdge, lineWidth: look.lengths.selectedOutline) } }
    } else {
      content
    }
  }
}
