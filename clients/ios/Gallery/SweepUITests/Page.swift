import DillaUI
import XCTest

/// What a screen reader and a finger find on the screen, read from the system's tree.
@MainActor struct Page {
  struct Stop: Equatable {
    /// Label and value, in the way the list writes them.
    let spoken: String
    let isControl: Bool
    let name: String
    let frame: CGRect
  }

  /// Where the screen lies: the whole phone, or the small one drawn inside it.
  let bounds: CGRect
  let stops: [Stop]

  init(_ screen: XCUIElementSnapshot, in bounds: CGRect) {
    self.bounds = bounds
    var found: [Stop] = []
    Page.collect(screen.children, into: &found)
    stops = found
  }

  private static let controls: Set<XCUIElement.ElementType> = [
    .button, .link, .textField, .secureTextField, .searchField, .textView, .switch, .toggle, .slider, .checkBox, .radioButton, .tab, .menuButton, .segmentedControl, .stepper, .picker,
  ]

  /// A test sees a switch as 1 or 0; a person hears a word.
  private static func spokenValue(of node: XCUIElementSnapshot) -> String {
    let value = (node.value as? String) ?? ""
    return [.switch, .toggle].contains(node.elementType) ? ["1": "On", "0": "Off"][value] ?? value : value
  }

  /// A control is one stop, whatever is inside it. Anything else is one when it says something itself.
  private static func collect(_ nodes: [XCUIElementSnapshot], into found: inout [Stop]) {
    for node in nodes {
      let isControl = controls.contains(node.elementType)
      let value = spokenValue(of: node)
      let parts = [node.label, value].filter { !$0.isEmpty }
      if isControl || (node.children.isEmpty && !parts.isEmpty) {
        found.append(Stop(spoken: parts.joined(separator: " · "), isControl: isControl, name: node.label, frame: node.frame))
      } else {
        collect(node.children, into: &found)
      }
    }
  }
}

/// What is wrong with a page. Each check says it in words that find the place; no word: nothing is wrong.
@MainActor extension Page {
  var tooSmall: [String] {
    let least = Sizes.touchTarget - 0.5 // half a pixel of rounding
    return stops.filter { $0.isControl && ($0.frame.width < least || $0.frame.height < least) }
      .map { "\($0.name): \(Int($0.frame.width.rounded())) x \(Int($0.frame.height.rounded()))" }
  }

  var unnamed: [String] {
    stops.filter { $0.isControl && $0.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }.map { "a control at \($0.frame.origin)" }
  }

  /// Controls whose middle lies under another stop, and those that are free. A row on its way behind a bar is covered on one part
  /// of the screen and free on the next.
  var covered: (covered: Set<String>, free: Set<String>) {
    var found: (covered: Set<String>, free: Set<String>) = ([], [])
    for (at, stop) in stops.enumerated() where stop.isControl {
      let middle = CGPoint(x: stop.frame.midX, y: stop.frame.midY)
      let above = stops.indices.first { $0 != at && stops[$0].frame.contains(middle) }
      if let above { found.covered.insert("\(stop.name) under \(stops[above].name)") } else { found.free.insert(stop.name) }
    }
    return found
  }

  var beyondTheSides: [String] {
    stops.filter { $0.frame.minX < bounds.minX - 0.5 || $0.frame.maxX > bounds.maxX + 0.5 }
      .map { "\($0.spoken): \(Int($0.frame.minX - bounds.minX)) to \(Int($0.frame.maxX - bounds.minX)) of \(Int(bounds.width))" }
  }
}

/// The stops of a screen that is longer than the phone, in one order. A list builds only the rows near the screen, so the
/// parts overlap, and what stays (a header, the tabs) is on each of them. The parts are given from the top down.
struct ReadingOrder {
  private(set) var spoken: [String] = []

  /// Lays the part over what is known where most of it fits. A text may stand on a screen twice, so of equal fits the lowest one counts.
  mutating func add(_ page: [String]) {
    var fits = Array(repeating: Array(repeating: 0, count: page.count + 1), count: spoken.count + 1)
    for (i, known) in spoken.enumerated() {
      for (j, text) in page.enumerated() { fits[i + 1][j + 1] = known == text ? fits[i][j] + 1 : max(fits[i][j + 1], fits[i + 1][j]) }
    }
    var merged: [String] = []
    var (i, j) = (spoken.count, page.count)
    while i > 0 || j > 0 {
      if i > 0, j > 0, spoken[i - 1] == page[j - 1] {
        merged.append(page[j - 1])
        (i, j) = (i - 1, j - 1)
      } else if j > 0, i == 0 || fits[i][j - 1] >= fits[i - 1][j] {
        merged.append(page[j - 1])
        j -= 1
      } else {
        merged.append(spoken[i - 1])
        i -= 1
      }
    }
    spoken = merged.reversed()
  }
}
