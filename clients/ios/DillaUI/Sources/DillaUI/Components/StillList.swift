import SwiftUI

/// For a list whose rows change places by themselves, the latest first. While a finger is on it, it stays as the finger found it: a press
/// opens the row that it began on. Whoever is at the top sees what comes there. Whoever has gone down stays where they are.
struct StillList<Row: Identifiable & Equatable, Content: View>: View where Row.ID: Sendable {
  let rows: [Row]
  let padding: CGFloat
  @ViewBuilder let content: (Row) -> Content
  /// What the finger found.
  @State private var held: [Row]?
  @State private var place = ScrollPosition(idType: Row.ID.self)
  @State private var isAtTop = true

  var body: some View {
    let shown = held ?? rows
    ScrollView {
      LazyVStack(spacing: 0) { ForEach(shown, content: content) }.scrollTargetLayout().padding(.vertical, padding)
    }
    .scrollPosition($place, anchor: .top)
    .onScrollGeometryChange(for: Bool.self) { $0.contentOffset.y + $0.contentInsets.top <= 1 } action: {
      isAtTop = $1
      // Sent to the top once, the list would go there again with every new row, unless it was a finger that led away.
      if !$1, !place.isPositionedByUser { place = ScrollPosition(idType: Row.ID.self) }
    }
    // By itself the list would keep the row that was the first in its place, and what came above it out of sight.
    .onChange(of: shown.first?.id) { if isAtTop { place.scrollTo(edge: .top) } }
    .gesture(Finger { isDown in held = isDown ? rows : nil })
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
