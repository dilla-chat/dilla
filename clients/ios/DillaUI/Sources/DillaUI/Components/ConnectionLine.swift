import ScreenModels
import SwiftUI

/// The thin line under the status bar while the phone is not in step with the instance.
struct ConnectionLineView: View {
  @Environment(\.look) private var look
  let line: ConnectionLine

  var body: some View {
    HStack(spacing: Sizes.connectionGap) {
      Circle().fill(Colors.warn).frame(width: Sizes.connectionDot, height: Sizes.connectionDot)
      Text(ours: text).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet).multilineTextAlignment(.center)
    }
    .frame(maxWidth: .infinity, minHeight: Sizes.connectionLine)
    .background(Colors.ground2)
    .overlay(alignment: .bottom) { look.colors.hairline.frame(height: 1) }
    .accessibilityElement(children: .combine)
    .accessibilityAddTraits(.updatesFrequently)
  }

  private var text: String { line.text }
}

extension ConnectionLine {
  fileprivate var text: String {
    switch self {
    case .offline: Words.navLinkOffline()
    case .connecting(let node): Words.navLinkConnecting(node: node.isolated)
    case .catchingUp: Words.s42CatchingUp()
    }
  }
}

extension View {
  /// Says that the connection went, and that it is back. What happens in between is only shown.
  func announced(_ line: ConnectionLine?) -> some View { modifier(ConnectionAnnounced(line: line)) }
}

private struct ConnectionAnnounced: ViewModifier {
  @Environment(\.announce) private var announce
  let line: ConnectionLine?

  func body(content: Content) -> some View {
    content.onChange(of: line, initial: true) { before, now in
      if now == .offline { announce(ConnectionLine.offline.text, .usual) }
      if now == nil && before != nil { announce(Words.s413Connected(), .usual) }
    }
  }
}
