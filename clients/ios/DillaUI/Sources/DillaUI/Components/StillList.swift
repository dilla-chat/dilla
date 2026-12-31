import ScreenModels
import SwiftUI

/// For a list whose rows change places by themselves, the latest first. While a finger is on it, it stays as the finger found it: a press
/// opens the row that it began on. Whoever is at the top sees what comes there. Whoever has gone down stays where they are.
struct StillList<Row: Identifiable & Equatable, Content: View>: View where Row.ID: Sendable {
  let rows: [Row]
  let padding: CGFloat
  /// What the rows are about. Those about something else begin at the top.
  var about = ""
  @ViewBuilder let content: (Row) -> Content
  /// What the finger found, and what it was about.
  @State private var held: (rows: [Row], about: String)?
  @State private var place = ScrollPosition(idType: Row.ID.self)
  @State private var isAtTop = true
  @State private var seen = SeenRows<Row.ID>()

  var body: some View {
    let shown = shown.eachOnce(), _ = seen.begin(shown.map(\.id))
    ScrollView {
      LazyVStack(spacing: 0) {
        ForEach(shown) { each in
          Group {
            switch each {
            case .row(let row): content(row)
            // Gone under the finger: it keeps its height, and nothing is there.
            case .gone(let id): Color.clear.frame(height: seen.rows[id]?.height ?? 0).accessibilityHidden(true).allowsHitTesting(false)
            }
          }
          .onGeometryChange(for: CGRect.self) { $0.frame(in: .scrollView) } action: { seen.rows[each.id] = $0 }.onDisappear { seen.rows[each.id] = nil }
        }
      }
      .scrollTargetLayout().padding(.vertical, padding)
    }
    .scrollPosition($place, anchor: .top)
    .onScrollGeometryChange(for: Bool.self) { $0.contentOffset.y + $0.contentInsets.top <= 1 } action: { isAtTop = $1 }
    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { seen.height = $0 }
    .onChange(of: Order(about: held?.about ?? about, ids: shown.map(\.id))) { old, new in
      if old.about != new.about { place.scrollTo(edge: .top) } else if !isAtTop { keep(from: old.ids, to: new.ids) }
    }
    .gesture(Finger { isDown in held = isDown ? (rows, about) : nil })
  }

  /// The rows that the finger found, as they are now: what is removed meanwhile keeps its height, empty. Those about something else are not there any
  /// more, and the old ones stay until it is up.
  private var shown: [Still<Row>] {
    guard let held else { return rows.map(Still.row) }
    guard held.about == about else { return held.rows.map(Still.row) }
    return rows.still(held.rows.map(\.id))
  }

  private struct Order: Equatable {
    let about: String
    let ids: [Row.ID]
  }

  /// The list hangs on one of its topmost rows. Where one in sight has gone to the front, or is gone, the first that stays keeps its place.
  /// Else the list does so by itself, and a scroll under way goes on.
  private func keep(from old: [Row.ID], to new: [Row.ID]) {
    let places = Dictionary(uniqueKeysWithValues: new.enumerated().map { ($1, $0) })
    var above = -1, staying: Row.ID?, hasLeft = false
    for id in old {
      let isSeen = seen.before[id].map { $0.maxY > 0 && $0.minY < seen.height } ?? false
      // It went past one that was above it.
      let stays = places[id].map { $0 > above } ?? false
      if isSeen, stays, staying == nil { staying = id }
      if isSeen, !stays { hasLeft = true }
      above = max(above, places[id] ?? above)
    }
    guard hasLeft, let staying, let row = seen.before[staying], seen.height > row.height else { return }
    place.scrollTo(id: staying, anchor: UnitPoint(x: 0, y: row.minY / (seen.height - row.height)))
  }
}

/// Where the rows of a list stand, and where they stood until their order changed: when a change is told, they stand in their new places already.
/// Nothing is drawn by it.
final class SeenRows<ID: Hashable> {
  var rows: [ID: CGRect] = [:]
  private(set) var before: [ID: CGRect] = [:]
  private var order: [ID] = []
  var height: CGFloat = 0

  func begin(_ order: [ID]) { if order != self.order { (self.order, before) = (order, rows) } }

  /// Where a row has to be put to stand `y` below the top.
  func anchor(of row: CGRect, at y: CGFloat) -> UnitPoint? { abs(height - row.height) > 1 ? UnitPoint(x: 0, y: y / (height - row.height)) : nil }
}

/// Tells when a finger comes and when the last one is gone, and takes nothing away from anybody.
struct Finger: UIGestureRecognizerRepresentable {
  let isDown: (Bool) -> Void

  func makeCoordinator(converter: CoordinateSpaceConverter) -> Beside { Beside() }
  func makeUIGestureRecognizer(context: Context) -> Watch {
    let watch = Watch()
    (watch.cancelsTouchesInView, watch.delaysTouchesEnded, watch.delegate) = (false, false, context.coordinator)
    return watch
  }
  func handleUIGestureRecognizerAction(_ watch: Watch, context: Context) {
    switch watch.state {
    case .began: isDown(true)
    case .ended, .cancelled, .failed: isDown(false)
    default: break
    }
  }

  final class Watch: UIGestureRecognizer {
    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) { if state == .possible { state = .began } }
    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) { if isLast(touches, event) { state = .ended } }
    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) { if isLast(touches, event) { state = .cancelled } }
    override func canPrevent(_ other: UIGestureRecognizer) -> Bool { false }
    override func canBePrevented(by other: UIGestureRecognizer) -> Bool { false }
    private func isLast(_ gone: Set<UITouch>, _ event: UIEvent) -> Bool { (event.touches(for: self) ?? []).allSatisfy { gone.contains($0) || $0.phase == .ended || $0.phase == .cancelled } }
  }

  @MainActor final class Beside: NSObject, UIGestureRecognizerDelegate {
    func gestureRecognizer(_ recognizer: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool { true }
  }
}
