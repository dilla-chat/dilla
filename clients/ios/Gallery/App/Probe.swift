import DillaUI
import SwiftUI

/// Pages for the sweep's own test: each is wrong in one way, and one is right.
enum Probe: String, View {
  case cut = "probe-cut", small = "probe-small", unnamed = "probe-unnamed", wide = "probe-wide", order = "probe-order", right = "probe-right"
  case untouchable = "probe-untouchable", under = "probe-under", end = "probe-end", shortens = "probe-shortens", fixed = "probe-fixed", field = "probe-field"
  case onTop = "probe-on-top", last = "probe-last", sheet = "probe-sheet", stuck = "probe-stuck", inside = "probe-inside", header = "probe-header", away = "probe-away"
  case swiped = "probe-swiped", pulled = "probe-pulled", onlyList = "probe-only-list", unheard = "probe-unheard", sideways = "probe-sideways"
  case sidewaysWide = "probe-sideways-wide", sidewaysStill = "probe-sideways-still", leaving = "probe-leaving", servers = "probe-servers"
  case home = "probe-home", stillActivity = "probe-still-activity", stillMessages = "probe-still-messages", stillRemoved = "probe-still-removed", messageTouch = "probe-message-touch", still = "probe-still", stillHeld = "probe-still-held"

  var body: some View {
    switch self {
    case .sideways: // a row that goes on beyond the side, wrong at its end
      VStack {
        Text(verbatim: "Above").type(DillaUI.`Type`.row).foregroundStyle(Colors.text)
        ScrollView(.horizontal) {
          HStack {
            ForEach(1...8, id: \.self) { at in Button {} label: { Text(verbatim: "Tile \(at)").type(DillaUI.`Type`.row).frame(width: 100, height: 60).contentShape(Rectangle()) }.buttonStyle(.plain) }
            Button {} label: { Text(verbatim: "Tiny").type(DillaUI.`Type`.tabLabel).fixedSize().frame(width: 30, height: 30).contentShape(Rectangle()) }.buttonStyle(.plain)
          }
        }
        .accessibilityIdentifier(Sideways.identifier)
      }
    case .home: ConnectedHome()
    case .stillActivity: StillActivity()
    case .stillMessages: StillMessages()
    case .stillRemoved: StillMessages(removesHeld: true)
    case .messageTouch: MessageTouch()
    case .still: StillConversations(movesUnderAFinger: false)
    case .stillHeld: StillConversations(movesUnderAFinger: true)
    case .leaving:
      LeavingSheet()
    case .sidewaysWide: // a row that is moved, with a tile that no place of it shows whole
      row([100, 500, 100])
    case .sidewaysStill: // says that it is moved, and is not
      row(Array(repeating: 100, count: 8)).scrollDisabled(true)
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
    case .unheard:
      VStack {
        Text(verbatim: "Heard").type(DillaUI.`Type`.row).foregroundStyle(Colors.text)
        Button {} label: { Text(verbatim: "Tiny").type(DillaUI.`Type`.tabLabel).fixedSize().frame(width: 30, height: 30).contentShape(Rectangle()) }.buttonStyle(.plain).unheard()
      }
    case .onlyList:
      ScrollView {
        VStack(spacing: 0) {
          ForEach(1...30, id: \.self) { Text(verbatim: "Line \($0)").type(DillaUI.`Type`.row).foregroundStyle(Colors.text).frame(height: 60) }
          Button {} label: { Text(verbatim: "Tiny").type(DillaUI.`Type`.tabLabel).fixedSize().frame(width: 30, height: 30).contentShape(Rectangle()) }.buttonStyle(.plain)
        }
      }
    case .shortens:
      Text(verbatim: "A sentence that is far too long to stand on one single line of a phone").type(DillaUI.`Type`.body).lineLimit(1).mayShorten()
    case .fixed: // cut by its height, without a sign that it goes on
      Text(verbatim: "Three lines of text that are given the height of only one of them, so that the rest of it is gone").type(DillaUI.`Type`.body).frame(height: 24).clipped()
    case .field:
      TextField(text: .constant("")) { Text(verbatim: "Only a placeholder") }.frame(height: 60)
    case .onTop: // right: the small button lies on the large one, and both take a tap
      ZStack(alignment: .topTrailing) {
        button("Large", width: 300, height: 300)
        button("On top", width: 60, height: 60)
      }
    case .last: // the list ends behind the bar, so its last row is never free
      ZStack(alignment: .bottom) {
        ScrollView { VStack(spacing: 0) { ForEach(1...30, id: \.self) { button("Row \($0)", width: 300, height: 60) } } }
        button("Bar", width: 300, height: 60)
      }
    case .sheet: PulledSheet()
    case .swiped: SwipedMessage()
    case .pulled: PulledAway()
    case .servers: OpenServers()
    case .away:
      VStack {
        Text(verbatim: "Nothing here scrolls").type(DillaUI.`Type`.row).foregroundStyle(Colors.text)
        button("Below the edge", width: 200, height: 60).offset(y: 600)
      }
    case .stuck:
      ZStack {
        ScrollView { Text(verbatim: "Behind").type(DillaUI.`Type`.row).foregroundStyle(Colors.text) }
        button("In front", width: 400, height: 800)
      }
    case .inside: // the button may not shorten, its second text may
      Button {} label: {
        VStack {
          Text(verbatim: "The first sentence is far too long to stand on one single line of a phone").type(DillaUI.`Type`.body).lineLimit(1)
          Text(verbatim: "The second sentence is far too long to stand on one single line of a phone").type(DillaUI.`Type`.body).lineLimit(1).mayShorten()
        }
        .contentShape(Rectangle())
      }
      .buttonStyle(.plain)
    case .header: // the whole header is marked, which should not excuse the parts of it
      HStack {
        Text(verbatim: "A title that is far too long to stand on one single line of a phone").type(DillaUI.`Type`.body).lineLimit(1)
        button("Search", width: 60, height: 60)
      }
      .accessibilityElement(children: .contain)
      .mayShorten()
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

  /// A row that says it is moved sideways, below a text.
  private func row(_ widths: [CGFloat]) -> some View {
    VStack {
      Text(verbatim: "Above").type(DillaUI.`Type`.row).foregroundStyle(Colors.text)
      ScrollView(.horizontal) { HStack { ForEach(widths.indices, id: \.self) { button("Tile \($0 + 1)", width: widths[$0], height: 60) } } }.accessibilityIdentifier(Sideways.identifier)
    }
  }

  private func button(_ name: String, width: CGFloat, height: CGFloat) -> some View {
    Button {} label: { Text(verbatim: name).type(DillaUI.`Type`.row).foregroundStyle(Colors.text).frame(width: width, height: height).background(Colors.surfaceHigh).contentShape(Rectangle()) }.buttonStyle(.plain)
  }
}

/// A sheet over a list, that goes away when it is pulled down.
private struct PulledSheet: View {
  @State private var isOpen = true

  var body: some View {
    ZStack(alignment: .bottom) {
      rows("Behind").accessibilityHidden(isOpen)
      if isOpen {
        VStack {
          Text(verbatim: "Sheet").type(DillaUI.`Type`.medium).foregroundStyle(Colors.text)
          rows("Row")
        }
        .frame(height: 500).background(Colors.surfaceHigh)
        .simultaneousGesture(DragGesture().onEnded { if $0.translation.height > 100 { isOpen = false } })
      }
    }
  }

  private func rows(_ name: String) -> some View {
    ScrollView { VStack(spacing: 0) { ForEach(1...30, id: \.self) { Text(verbatim: "\(name) \($0)").type(DillaUI.`Type`.row).foregroundStyle(Colors.text).frame(maxWidth: .infinity).frame(height: 60) } } }
  }
}
