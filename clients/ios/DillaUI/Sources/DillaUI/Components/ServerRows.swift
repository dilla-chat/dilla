import ScreenModels
import SwiftUI

/// The servers of this person under the header of Home, by account when there is more than one.
struct ServersDropdown: View {
  @Environment(\.look) private var look
  let state: ServersState
  let open: (String) -> Void
  let actions: (String) -> Void

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusDropdown)
    VStack(alignment: .leading, spacing: 0) {
      ForEach(state.groups) { group in
        if state.groups.count > 1 { instance(group) }
        ForEach(group.servers) { server in ServerRowView(row: server) { open(server.id) } actions: { actions(server.id) } }
      }
    }
    .padding(Sizes.dropdownPadding).background(Colors.surface2, in: shape).overlay { shape.strokeBorder(look.colors.cardEdge) }
    .padding(.horizontal, Sizes.dropdownMargin).padding(.vertical, Sizes.dropdownRowPadding)
  }

  /// "midgard.example · @ada"
  static func line(of group: InstanceGroup) -> String { "\(group.host.isolated) · \("@\(group.handle)".isolated)" }

  private func instance(_ group: InstanceGroup) -> some View {
    VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
      Text(ours: Self.line(of: group))
      if !group.reachable { Text(verbatim: Words.c3CantBeReachedRightNow(time: group.lastSeen ?? "")).foregroundStyle(Colors.warn) }
    }
    .type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
    .padding(.horizontal, Sizes.dropdownRowPadding).padding(.vertical, Sizes.dropdownRowPadding).frame(maxWidth: .infinity, alignment: .leading)
    .accessibilityElement(children: .combine)
  }
}

struct ServerRowView: View {
  @Environment(\.look) private var look
  @Environment(\.pictures) private var pictures
  let row: ServerRow
  let open: () -> Void
  let actions: () -> Void

  var body: some View {
    Button(action: open) {
      HStack(alignment: look.isLarge ? .top : .center, spacing: Sizes.dropdownRowGap) {
        tile
        let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: Sizes.rowPreviewGap)) : AnyLayout(HStackLayout(spacing: Sizes.rowGap))
        layout {
          VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
            Text(verbatim: row.name).type(row.isOpen ? Type.body.bold : Type.body).foregroundStyle(row.isOpen ? Colors.text : Colors.textStrong).lineLimit(look.isLarge ? 2 : 1).mayShorten()
            if let count { Text(verbatim: count).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet) }
          }
          .frame(maxWidth: .infinity, alignment: .leading)
          if row.isOpen { Icons.checkSelected.resizable().frame(width: Sizes.callBarIcon, height: Sizes.callBarIcon).foregroundStyle(look.colors.accentSign) }
          if row.mark != .none { MarkTag(mark: row.mark) }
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
    .accessibilityLabel(Text(said: row.name)).accessibilityValue(Text(said: [row.isOpen ? Words.c1C3ServerOpenNow() : "", row.mark.spoken, count ?? ""].filter { !$0.isEmpty }.joined(separator: " · ")))
    .offers([ReaderAction(Words.createActions(), actions)])
  }

  /// "1 online · 3 in voice"
  private var count: String? {
    row.count.map { [Words.layoutSidebarOnline(n: $0.online), $0.inVoice > 0 ? Words.layoutSidebarInVoice(n: $0.inVoice) : nil].compactMap(\.self).joined(separator: " · ") }
  }

  private var tile: some View {
    let shape = RoundedRectangle(cornerRadius: row.isOpen ? Sizes.radiusDropdown : Sizes.serverTile / 2)
    return Group {
      if let picture = row.picture { pictures.picture(picture) } else {
        (row.isOpen ? Colors.accent : Colors.hover).overlay { Text(verbatim: row.initials).font(.custom(Type.interface.bold.typeface, fixedSize: Type.interface.size)).foregroundStyle(row.isOpen ? Colors.inkOnAccent : Colors.textStrong) }
      }
    }
    .frame(width: Sizes.serverTile, height: Sizes.serverTile).clipShape(shape)
    .overlay { if row.isOpen { RoundedRectangle(cornerRadius: Sizes.radiusDropdown + Sizes.serverTileRingGap + Sizes.serverTileRing).strokeBorder(look.colors.accentSign, lineWidth: Sizes.serverTileRing).padding(-(Sizes.serverTileRingGap + Sizes.serverTileRing)) } }
    .accessibilityHidden(true)
  }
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
        .clipShape(shape).overlay { if look.contrast { shape.strokeBorder(look.colors.cardEdge) } }
    } else {
      content
    }
  }
}
