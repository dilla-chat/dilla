import SwiftUI

/// A sheet over a page that is one button, for a test with a real finger, which is slower than a sheet: this one takes `seconds` to
/// leave.
public struct SheetTrial: View {
  let isOpen: Bool
  let seconds: Double
  let onClose: () -> Void
  let onInside: () -> Void
  let onPage: () -> Void

  public init(isOpen: Bool, leavesIn seconds: Double, onClose: @escaping () -> Void, onInside: @escaping () -> Void, onPage: @escaping () -> Void) {
    self.isOpen = isOpen
    self.seconds = seconds
    self.onClose = onClose
    self.onInside = onInside
    self.onPage = onPage
  }

  public var body: some View {
    Button(action: onPage) { Color.clear.contentShape(Rectangle()) }.buttonStyle(.plain)
      .withSheet(isOpen: isOpen, onClose: onClose) {
        BottomSheet(size: .small, title: Words.a3ForgetSignUp(), onClose: onClose) { WideButton(title: Words.a3Keep(), action: onInside) }
      }
      .environment(\.sheetLeaves, seconds)
  }
}
