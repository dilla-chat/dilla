import DillaUI
import SwiftUI

/// Pages for the sweep's own test: each is wrong in one way, and one is right.
enum Probe: String, View {
  case cut = "probe-cut", small = "probe-small", unnamed = "probe-unnamed", wide = "probe-wide", order = "probe-order", right = "probe-right"

  var body: some View {
    switch self {
    case .cut:
      Text(verbatim: "A sentence that is far too long to stand on one single line of a phone").type(DillaUI.`Type`.body).lineLimit(1)
    case .small:
      Button {} label: { Text(verbatim: "Small").type(DillaUI.`Type`.tabLabel).fixedSize().frame(width: 30, height: 30).contentShape(Rectangle()) }.buttonStyle(.plain)
    case .unnamed:
      Button {} label: { Icons.bell.frame(width: 60, height: 60).contentShape(Rectangle()) }
    case .wide:
      Text(verbatim: "One line that is wider than the small phone").type(DillaUI.`Type`.body).fixedSize()
    case .order:
      VStack {
        Text(verbatim: "First").accessibilitySortPriority(1)
        Text(verbatim: "Second").accessibilitySortPriority(2)
      }
      .accessibilityElement(children: .contain)
    case .right:
      VStack(spacing: 0) {
        Text(verbatim: "Right").type(DillaUI.`Type`.medium).foregroundStyle(Colors.text)
        ScrollView {
          LazyVStack(alignment: .leading, spacing: 0) {
            ForEach(1...30, id: \.self) { row in
              Button {} label: {
                Text(verbatim: "Row \(row)").type(DillaUI.`Type`.row).foregroundStyle(Colors.text).frame(maxWidth: .infinity, minHeight: Sizes.channelRow, alignment: .leading).contentShape(Rectangle())
              }
              .buttonStyle(.plain).accessibilityValue(Text(verbatim: row == 1 ? "1 new" : ""))
            }
          }
        }
        Button {} label: { Text(verbatim: "Send").type(DillaUI.`Type`.row).foregroundStyle(Colors.text).frame(maxWidth: .infinity, minHeight: Sizes.touchTarget).contentShape(Rectangle()) }.buttonStyle(.plain)
      }
    }
  }
}
