import SwiftUI
import UIKit

/// A swipe over a row does the first thing of its long-press sheet. It never takes the way back from the left edge, nor a scroll.
struct Swipe: Equatable {
  let toTheRight: Bool

  func begins(at x: CGFloat, moving: CGSize) -> Bool {
    guard abs(moving.width) > abs(moving.height), (moving.width > 0) == toTheRight else { return false }
    return !toTheRight || x >= Sizes.backSwipeEdge
  }

  /// How far the row goes along with the finger. Let go there, it is done.
  func most(of width: CGFloat) -> CGFloat { width * CGFloat(toTheRight ? Sizes.swipeToReply : Sizes.swipeToRead) / 100 }
  func isDone(at moved: CGFloat, most: CGFloat) -> Bool { most > 0 && (toTheRight ? moved : -moved) >= most }
  func offset(for moved: CGFloat, most: CGFloat) -> CGFloat { toTheRight ? min(max(moved, 0), most) : max(min(moved, 0), -most) }
}

extension View {
  /// The row moves with the finger and shows what the swipe does behind it. A screen reader has the same as an action of the row.
  func swipe(_ swipe: Swipe, title: String, held: Bool = false, action: (() -> Void)?) -> some View { modifier(Swiped(swipe: swipe, title: title, held: held, action: action)) }
}

private struct Swiped: ViewModifier {
  @Environment(\.look) private var look
  @State private var moved: CGFloat = 0
  @State private var width: CGFloat = 0
  let swipe: Swipe
  let title: String
  /// Drawn as if a finger held it open, for the page that shows it.
  let held: Bool
  let action: (() -> Void)?

  func body(content: Content) -> some View {
    let most = swipe.most(of: width)
    let offset = held ? (swipe.toTheRight ? most : -most) : look.reducedMotion ? 0 : swipe.offset(for: moved, most: most)
    content
      .background { if offset != 0 { Colors.ground } }
      .offset(x: offset)
      .background(alignment: swipe.toTheRight ? .leading : .trailing) { if offset != 0 { behind(most).accessibilityHidden(true) } }
      .clipped()
      .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
      .gesture(SidewaysPan(begins: swipe.begins, isOn: action != nil, moved: { moved = $1 }, ended: { at in
        withAnimation(Motion.swipeToReplyBack.animation(look)) { moved = 0 }
        if swipe.isDone(at: at, most: most) { action?() }
      }))
  }

  @ViewBuilder private func behind(_ width: CGFloat) -> some View {
    if swipe.toTheRight {
      Label { Text(verbatim: title).type(Type.interface) } icon: { Icons.reply.resizable().frame(width: Sizes.rowIcon, height: Sizes.rowIcon) }
        .foregroundStyle(look.colors.accentSign).padding(.leading, Sizes.rowPaddingHorizontal)
    } else {
      Text(verbatim: title).type(Type.interface.bold).foregroundStyle(Colors.inkOnAccent).multilineTextAlignment(.center)
        .frame(width: width).frame(maxHeight: .infinity).background(Colors.accent)
    }
  }
}

/// A pan that begins only sideways, where `begins` says so. SwiftUI's own drag cannot refuse to begin, and would hold up the list
/// and the way back.
struct SidewaysPan: UIGestureRecognizerRepresentable {
  /// By where the finger went down on the screen, and which way it goes.
  let begins: (_ x: CGFloat, _ moving: CGSize) -> Bool
  var isOn = true
  /// Where the finger is in the view, and how far it went.
  let moved: (_ at: CGFloat, _ way: CGFloat) -> Void
  let ended: (_ way: CGFloat) -> Void

  func makeCoordinator(converter: CoordinateSpaceConverter) -> Judge { Judge(begins) }

  func makeUIGestureRecognizer(context: Context) -> UIPanGestureRecognizer {
    let pan = UIPanGestureRecognizer()
    pan.maximumNumberOfTouches = 1
    pan.delegate = context.coordinator
    return pan
  }

  func updateUIGestureRecognizer(_ pan: UIPanGestureRecognizer, context: Context) {
    context.coordinator.begins = begins
    pan.isEnabled = isOn
  }

  func handleUIGestureRecognizerAction(_ pan: UIPanGestureRecognizer, context: Context) {
    let way = pan.translation(in: pan.view).x
    switch pan.state {
    case .began, .changed: moved(context.converter.localLocation.x, way)
    case .ended: ended(way)
    case .cancelled, .failed: ended(0)
    default: break
    }
  }

  @MainActor final class Judge: NSObject, UIGestureRecognizerDelegate {
    var begins: (CGFloat, CGSize) -> Bool
    init(_ begins: @escaping (CGFloat, CGSize) -> Bool) { self.begins = begins }

    func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
      guard let pan = recognizer as? UIPanGestureRecognizer else { return true }
      let moving = pan.translation(in: pan.view), start = pan.location(in: pan.view?.window).x - moving.x
      return begins(start, CGSize(width: moving.x, height: moving.y))
    }

    /// Since iOS 26 a swipe anywhere on a page goes back too. Where a view has a pan of its own, that one waits for it.
    func gestureRecognizer(_ recognizer: UIGestureRecognizer, shouldBeRequiredToFailBy other: UIGestureRecognizer) -> Bool {
      other is UIPanGestureRecognizer && !(other is UIScreenEdgePanGestureRecognizer) && !(other.view is UIScrollView)
    }
  }
}
