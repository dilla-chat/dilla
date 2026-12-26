import SwiftUI

/// Dilla's sign: a D and a caret on a tile. The app's icon is made from this drawing, in its three versions.
public struct BrandMark: View {
  public enum Version: Sendable, CaseIterable { case usual, dark, tinted }

  let version: Version
  let size: CGFloat
  /// The system rounds the corners of an icon itself.
  let isRounded: Bool

  public init(_ version: Version, size: CGFloat, isRounded: Bool = true) {
    Typefaces.register()
    self.version = version
    self.size = size
    self.isRounded = isRounded
  }

  public var body: some View {
    // As drawn, in a tile of 84.
    let part = size / 84
    ground
      .overlay { Text(verbatim: String(Words.settingsRedesignAboutGroupDilla().prefix(1))).font(.custom(Type.heading.typeface, fixedSize: part * 50)).foregroundStyle(ink).padding(.trailing, part * 12) }
      .overlay(alignment: .bottomTrailing) { RoundedRectangle(cornerRadius: part * 2).fill(caret).frame(width: part * 15, height: part * 6).padding(.trailing, part * 15).padding(.bottom, part * 23) }
      .frame(width: size, height: size).clipShape(RoundedRectangle(cornerRadius: isRounded ? size * 22 / 100 : 0))
      .accessibilityHidden(true)
  }

  private var ground: Color {
    switch version {
    case .usual: Colors.brandIcon
    case .dark: Colors.ground2
    case .tinted: Colors.surfaceHigh
    }
  }
  private var ink: Color {
    switch version {
    case .usual: Colors.avatarInitials
    case .dark: Colors.accent
    case .tinted: Colors.text
    }
  }
  private var caret: Color { version == .tinted ? Colors.text : Colors.accent2 }
}

/// What shows until the app is ready.
struct LaunchView: View {
  @Environment(\.look) private var look

  var body: some View {
    VStack(spacing: Sizes.composerNoticePadding) {
      BrandMark(.usual, size: Sizes.serverTile)
      Text(verbatim: Words.bootLoadingStatus()).type(Type.interface).foregroundStyle(look.colors.textQuiet)
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .background { Glow(token: Colors.glowOnboarding).ignoresSafeArea() }.background { Colors.ground.ignoresSafeArea() }
  }
}
