import ScreenModels
import SwiftUI

/// The thin line under the status bar while the phone is not in step with the instance.
struct ConnectionLineView: View {
  @Environment(\.look) private var look
  let line: ConnectionLine

  var body: some View {
    HStack(spacing: Sizes.connectionGap) {
      Circle().fill(Colors.warn).frame(width: Sizes.connectionDot, height: Sizes.connectionDot)
      Text(verbatim: text).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet).multilineTextAlignment(.center)
    }
    .frame(maxWidth: .infinity, minHeight: Sizes.connectionLine)
    .background(Colors.ground2)
    .overlay(alignment: .bottom) { look.colors.hairline.frame(height: 1) }
    .accessibilityElement(children: .combine)
    .accessibilityAddTraits(.updatesFrequently)
  }

  private var text: String {
    switch line {
    case .offline: Words.navLinkOffline()
    case .connecting(let node): Words.navLinkConnecting(node: node)
    case .catchingUp: Words.s42CatchingUp()
    }
  }
}
