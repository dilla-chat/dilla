import UIKit

/// A page that is longer than the screen, moved part by part.
@MainActor enum LongPage {
  /// Moves the list in front to its n-th part, and tells whether it goes on below. Each part starts a little above the end of the
  /// one before, so that no line is cut in both.
  static func show(_ part: Int) async -> Bool {
    guard let list = inFront() else { return false }
    let overlap: CGFloat = 40, step = list.bounds.inset(by: list.adjustedContentInset).height - overlap
    guard step > 0 else { return false }
    // A list that builds its rows late knows only on the way how long it is.
    for _ in 1..<max(part, 1) {
      list.contentOffset.y = min(list.contentOffset.y + step, end(of: list))
      await Frames.wait(3)
    }
    return list.contentOffset.y < end(of: list) - 1
  }

  private static func end(of list: UIScrollView) -> CGFloat { max(list.contentSize.height + list.adjustedContentInset.bottom - list.bounds.height, -list.adjustedContentInset.top) }

  /// The largest that a finger in its middle would move. A text of many lines is a list of its own to the system.
  private static func inFront() -> UIScrollView? {
    guard let window = UIApplication.shared.connectedScenes.compactMap({ ($0 as? UIWindowScene)?.keyWindow }).first else { return nil }
    func lists(_ view: UIView) -> [UIScrollView] { (view is UITextView ? [] : [view as? UIScrollView].compactMap(\.self)) + view.subviews.flatMap(lists) }
    return lists(window)
      .filter { $0.contentSize.height > $0.bounds.height + 1 && window.hitTest($0.convert(CGPoint(x: $0.bounds.midX, y: $0.bounds.midY), to: window), with: nil)?.isDescendant(of: $0) == true }
      .max { $0.bounds.width * $0.bounds.height < $1.bounds.width * $1.bounds.height }
  }
}
