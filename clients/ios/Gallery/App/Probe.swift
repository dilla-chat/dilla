import DillaUI
import SwiftUI

/// Pages for the sweep's own test: each is wrong in one way, and one is right.
enum Probe: String, View {
  case cut = "probe-cut", small = "probe-small", unnamed = "probe-unnamed", wide = "probe-wide", order = "probe-order", right = "probe-right"
  case untouchable = "probe-untouchable", under = "probe-under", end = "probe-end", shortens = "probe-shortens", fixed = "probe-fixed", field = "probe-field"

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
    case .untouchable: // looks 44 high, but only the letters take a tap
      Button {} label: { Text(verbatim: "Letters only").type(DillaUI.`Type`.tabLabel).frame(width: 200, height: 44) }.buttonStyle(.plain)
    case .under:
      ZStack {
        Button {} label: { Text(verbatim: "Below").type(DillaUI.`Type`.row).frame(width: 200, height: 60).contentShape(Rectangle()) }.buttonStyle(.plain)
        Text(verbatim: "Above").type(DillaUI.`Type`.row).foregroundStyle(Colors.text).background(Colors.surfaceHigh)
      }
    case .end: // opens at its last row, as a conversation does
      ScrollView {
        VStack(spacing: 0) {
          Button {} label: { Text(verbatim: "Tiny").type(DillaUI.`Type`.tabLabel).fixedSize().frame(width: 30, height: 30).contentShape(Rectangle()) }.buttonStyle(.plain)
          ForEach(1...30, id: \.self) { Text(verbatim: "Line \($0)").type(DillaUI.`Type`.row).foregroundStyle(Colors.text).frame(height: 60) }
        }
      }
      .defaultScrollAnchor(.bottom)
    case .shortens:
      Text(verbatim: "A sentence that is far too long to stand on one single line of a phone").type(DillaUI.`Type`.body).lineLimit(1).mayShorten()
    case .fixed: // cut by its height, without a sign that it goes on
      Text(verbatim: "Three lines of text that are given the height of only one of them, so that the rest of it is gone").type(DillaUI.`Type`.body).frame(height: 24).clipped()
    case .field:
      TextField(text: .constant("")) { Text(verbatim: "Only a placeholder") }.frame(height: 60)
    case .right:
      VStack(spacing: 0) {
        Text(verbatim: "Right").type(DillaUI.`Type`.medium).foregroundStyle(Colors.text)
        ScrollView {
          LazyVStack(alignment: .leading, spacing: 0) {
            ForEach(1...30, id: \.self) { row in
              Button {} label: {
                Text(verbatim: row == 20 ? "Row 19" : "Row \(row)").type(DillaUI.`Type`.row).foregroundStyle(Colors.text).frame(maxWidth: .infinity, minHeight: Sizes.channelRow, alignment: .leading).contentShape(Rectangle())
              }
              .buttonStyle(.plain).accessibilityValue(Text(verbatim: row == 1 ? "1 new" : ""))
            }
          }
        }
        Toggle(isOn: .constant(true)) { Text(verbatim: "Sounds").type(DillaUI.`Type`.row).foregroundStyle(Colors.text) }
          .frame(minHeight: Sizes.touchTarget).contentShape(.accessibility, Rectangle())
        Button {} label: { Text(verbatim: "Send").type(DillaUI.`Type`.row).foregroundStyle(Colors.text).frame(maxWidth: .infinity, minHeight: Sizes.touchTarget).contentShape(Rectangle()) }.buttonStyle(.plain)
      }
    }
  }
}
