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
    let type: XCUIElement.ElementType
    /// Moves with a list. What does not is on every part of the screen.
    let isInList: Bool
    var isBoxed = false
    /// In a row that is moved sideways.
    var isSideways = false
    /// Not `unheard()`.
    var isHeard = true
    /// Over a list, above its rows: see `Floats`.
    var floats = false
  }

  /// Where the screen lies: the whole phone, or the small one drawn inside it.
  let bounds: CGRect
  let stops: [Stop]
  /// Where the rows are that are moved sideways, from the top down.
  let sideways: [CGRect]
  /// The lists in which something is found.
  private let filled: [CGRect]
  /// Whether nothing has moved since those stops were read. A page that springs back is still less than a point off for a while.
  func rests(at old: [Stop]) -> Bool {
    stops.count == old.count && zip(stops, old).allSatisfy { now, old in
      now.name == old.name && now.spoken == old.spoken && now.type == old.type
        && abs(now.frame.minX - old.frame.minX) < 1 && abs(now.frame.minY - old.frame.minY) < 1
        && abs(now.frame.maxX - old.frame.maxX) < 1 && abs(now.frame.maxY - old.frame.maxY) < 1
    }
  }
  func isFilled(_ list: CGRect) -> Bool { filled.contains { $0.insetBy(dx: -0.5, dy: -0.5).contains(list) } }

  init(_ screen: XCUIElementSnapshot, in bounds: CGRect) {
    self.bounds = bounds
    var stops: [Stop] = [], filled: [CGRect] = [], sideways: [CGRect] = []
    // A page may be a list and nothing else: then all of it moves.
    let isList = Page.lists.contains(screen.elementType)
    Page.collect(screen.children, inList: isList, into: &stops, &filled, &sideways)
    if isList && !stops.isEmpty { filled.append(screen.frame) }
    (self.stops, self.filled, self.sideways) = (stops, filled, sideways)
  }

  private static let controls: Set<XCUIElement.ElementType> = [
    .button, .link, .textField, .secureTextField, .searchField, .textView, .switch, .toggle, .slider, .checkBox, .radioButton, .tab, .menuButton, .segmentedControl, .stepper, .picker,
  ]

  private static let lists: Set<XCUIElement.ElementType> = [.scrollView, .collectionView, .table]

  /// A test sees a switch as 1 or 0; a person hears a word.
  private static func spokenValue(of node: XCUIElementSnapshot) -> String {
    var value = (node.value as? String) ?? ""
    // An empty field says what it is for, and the test has that by itself.
    if value.isEmpty, node.elementType == .textField { value = node.placeholderValue ?? "" }
    return [.switch, .toggle].contains(node.elementType) ? ["1": "On", "0": "Off"][value] ?? value : value
  }

  /// A control is one stop, whatever is inside it, and so is anything that says something itself: the test also sees the parts of
  /// a text that a screen reader hears as one. A `NamedGroup` is none.
  private static func collect(_ nodes: [XCUIElementSnapshot], inList: Bool, isSideways: Bool = false, into found: inout [Stop], _ filled: inout [CGRect], _ sideways: inout [CGRect]) {
    for node in nodes {
      let isControl = controls.contains(node.elementType)
      if node.label.hasPrefix("Vertical scroll bar") || node.label.hasPrefix("Horizontal scroll bar") || node.identifier == OutOfReach.identifier { continue }
      let value = spokenValue(of: node)
      let parts = [node.label, value].filter { !$0.isEmpty }
      if isControl || (!lists.contains(node.elementType) && node.identifier != NamedGroup.identifier && !parts.isEmpty) {
        found.append(Stop(spoken: parts.joined(separator: " · "), isControl: isControl, name: node.label, frame: node.frame, type: node.elementType, isInList: inList, isBoxed: node.identifier == BoxedField.identifier, isSideways: isSideways, isHeard: node.identifier != Unheard.identifier, floats: node.identifier == Floats.identifier))
      } else {
        let isList = lists.contains(node.elementType), before = found.count
        let isRow = isList && node.identifier == Sideways.identifier
        if isRow { sideways.append(node.frame) }
        collect(node.children, inList: inList || isList, isSideways: isSideways || isRow, into: &found, &filled, &sideways)
        if isList && found.count > before { filled.append(node.frame) }
      }
    }
  }
}

/// What is wrong with a page. Each check says it in words that find the place; no word: nothing is wrong.
@MainActor extension Page {
  /// A field that says it is `BoxedField` takes a tap anywhere in its box. The system tells only the size of its text;
  /// `TouchUITests` taps beside the text.
  var tooSmall: [String] {
    let least = Sizes.touchTarget - 0.5 // half a pixel of rounding
    return stops.filter { $0.isControl && !$0.isBoxed && ($0.frame.width < least || $0.frame.height < least) }
      .map { "\($0.name): \(Int($0.frame.width.rounded())) x \(Int($0.frame.height.rounded()))" }
  }

  var unnamed: [String] {
    stops.filter { $0.isControl && $0.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }.map { "a control at \($0.frame.origin)" }
  }

  enum Reach: Equatable { case free, away, under(String) }

  /// Whether a finger gets to the middle of each control, by its place among the stops: it may be off the screen, or covered.
  ///
  /// Two stops may share a point, and the system does not say which is on top: its tree is sorted by place, and `isHittable` says
  /// yes to both of two buttons that lie on each other. So: what stays lies over what moves with a list, and a stop that is wholly
  /// inside another lies on it. A control wholly under a larger one that stays is therefore not found.
  var reach: [(place: Int, reach: Reach)] {
    stops.indices.filter { stops[$0].isControl }.map { at in
      let stop = stops[at], middle = CGPoint(x: stop.frame.midX, y: stop.frame.midY)
      guard bounds.contains(middle) else { return (at, .away) }
      let cover = stops.indices.first { other in
        other != at && stops[other].frame.contains(middle) && (stop.isInList && !stops[other].isInList || !stops[other].frame.insetBy(dx: -0.5, dy: -0.5).contains(stop.frame))
          // What stays lies over what moves, and what floats over a list is drawn above its rows. A text that lies wholly in a field
          // is what the empty field is for, drawn behind it.
          && !(!stop.isInList && stops[other].isInList)
          && !(stop.floats && stops[other].isInList && !stops[other].floats)
          && !([.textField, .textView].contains(stop.type) && stops[other].type == .staticText && stop.frame.insetBy(dx: -0.5, dy: -0.5).contains(stops[other].frame))
      }
      return (at, cover.map { .under(stops[$0].name) } ?? .free)
    }
  }

  /// Whether a finger can take hold of the list, near its top or near its end: something that stays may lie on it.
  func isFree(_ list: CGRect) -> Bool {
    [0.25, 0.85].contains { height in
      let point = CGPoint(x: list.midX, y: list.minY + list.height * height)
      return !stops.contains { !$0.isInList && $0.frame.contains(point) }
    }
  }

  /// What stays when a list is moved.
  var fixed: Set<String> { Set(stops.filter { !$0.isInList }.map(\.name)) }

  /// A field that has left the screen in a list has no place and no size: it is not beyond anything.
  var beyondTheSides: [String] {
    stops.filter { !$0.frame.isEmpty && !$0.isSideways && ($0.frame.minX < bounds.minX - 0.5 || $0.frame.maxX > bounds.maxX + 0.5) }
      .map { "\($0.spoken): \(Int($0.frame.minX - bounds.minX)) to \(Int($0.frame.maxX - bounds.minX)) of \(Int(bounds.width))" }
  }
}

/// The stops of a screen that is longer than the phone, in one order. A list builds only the rows near the screen, so the
/// parts overlap, and what stays (a header, the tabs) is on each of them. The parts are given from the top down.
struct ReadingOrder {
  /// A number of its own, because a text may stand on a screen twice.
  private var known: [(number: Int, text: String)] = []
  private var next = 0

  /// Put before a text that only the test sees: it keeps its place among the others and is left out of what is spoken.
  static let unheard = "\u{0}"

  var spoken: [String] { known.map(\.text).filter { !$0.hasPrefix(ReadingOrder.unheard) } }

  /// Lays the part over what is known where most of it fits; of equal fits the lowest one counts. Returns the number of each stop.
  @discardableResult mutating func add(_ page: [String]) -> [Int] {
    var fits = Array(repeating: Array(repeating: 0, count: page.count + 1), count: known.count + 1)
    for (i, stop) in known.enumerated() {
      for (j, text) in page.enumerated() { fits[i + 1][j + 1] = stop.text == text ? fits[i][j] + 1 : max(fits[i][j + 1], fits[i + 1][j]) }
    }
    var merged: [(number: Int, text: String)] = []
    var numbers = Array(repeating: 0, count: page.count)
    var (i, j) = (known.count, page.count)
    while i > 0 || j > 0 {
      if i > 0, j > 0, known[i - 1].text == page[j - 1] {
        merged.append(known[i - 1])
        numbers[j - 1] = known[i - 1].number
        (i, j) = (i - 1, j - 1)
      } else if j > 0, i == 0 || fits[i][j - 1] >= fits[i - 1][j] {
        merged.append((next, page[j - 1]))
        numbers[j - 1] = next
        (next, j) = (next + 1, j - 1)
      } else {
        merged.append(known[i - 1])
        i -= 1
      }
    }
    known = merged.reversed()
    return numbers
  }
}
