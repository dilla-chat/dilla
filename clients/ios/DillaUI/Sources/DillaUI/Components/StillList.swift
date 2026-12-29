import SwiftUI

/// For a list whose rows change places by themselves, the latest first. While a finger is on it, it stays as the finger found it: a press
/// opens the row that it began on. Whoever is at the top sees what comes there. Whoever has gone down stays where they are.
struct StillList<Row: Identifiable & Equatable, Content: View>: View where Row.ID: Sendable {
  let rows: [Row]
  let padding: CGFloat
  /// What the rows are about. Those about something else begin at the top.
  var about = ""
  @ViewBuilder let content: (Row) -> Content
  /// What the finger found.
  @State private var held: [Row]?
  @State private var place = ScrollPosition(idType: Row.ID.self)
  @State private var isAtTop = true
  @State private var seen = Seen()

  var body: some View {
    let shown = Self.once(held ?? rows), _ = seen.begin(shown.map(\.id))
    ScrollView {
      LazyVStack(spacing: 0) {
        ForEach(shown) { row in
          content(row).onGeometryChange(for: CGRect.self) { $0.frame(in: .scrollView) } action: { seen.rows[row.id] = $0 }.onDisappear { seen.rows[row.id] = nil }
        }
      }
      .scrollTargetLayout().padding(.vertical, padding)
    }
    .scrollPosition($place, anchor: .top)
    .onScrollGeometryChange(for: Bool.self) { $0.contentOffset.y + $0.contentInsets.top <= 1 } action: { isAtTop = $1 }
    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { seen.height = $0 }
    .onChange(of: Order(about: about, ids: shown.map(\.id))) { old, new in
      if old.about != new.about { place.scrollTo(edge: .top) } else if !isAtTop { keep(from: old.ids, to: new.ids) }
    }
    .gesture(Finger { isDown in held = isDown ? rows : nil })
  }

  private struct Order: Equatable {
    let about: String
    let ids: [Row.ID]
  }

  /// A row that comes twice is shown in its first place.
  private static func once(_ rows: [Row]) -> [Row] {
    var known: Set<Row.ID> = []
    return rows.filter { known.insert($0.id).inserted }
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

  /// Where the rows stand, and where they stood until their order changed: when a change is told, they stand in their new places already.
  /// Nothing is drawn by it.
  private final class Seen {
    var rows: [Row.ID: CGRect] = [:]
    private(set) var before: [Row.ID: CGRect] = [:]
    private var order: [Row.ID] = []
    var height: CGFloat = 0

    func begin(_ order: [Row.ID]) { if order != self.order { (self.order, before) = (order, rows) } }
  }
}

/// Tells when a finger comes and when the last one is gone, and takes nothing away from anybody.
private struct Finger: UIGestureRecognizerRepresentable {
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
