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

  /// A control is one stop, whatever is inside it. Anything else is one when it says something itself.
  private static func collect(_ nodes: [XCUIElementSnapshot], into found: inout [Stop]) {
    for node in nodes {
      let isControl = controls.contains(node.elementType)
      let value = (node.value as? String) ?? ""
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

  var beyondTheSides: [String] {
    stops.filter { $0.frame.minX < bounds.minX - 0.5 || $0.frame.maxX > bounds.maxX + 0.5 }
      .map { "\($0.spoken): \(Int($0.frame.minX - bounds.minX)) to \(Int($0.frame.maxX - bounds.minX)) of \(Int(bounds.width))" }
  }
}

/// The stops of a screen that is longer than the phone, in one order. A list builds only the rows near the screen, so the
/// parts overlap, and what stays (a header, the tabs) is on each of them.
struct ReadingOrder {
  private(set) var spoken: [String] = []

  mutating func add(_ page: [String]) {
    var after = 0
    for text in page {
      if let at = spoken.firstIndex(of: text) {
        after = at + 1
      } else {
        spoken.insert(text, at: after)
        after += 1
      }
    }
  }
}
