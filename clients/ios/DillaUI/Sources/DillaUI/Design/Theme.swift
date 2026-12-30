import ScreenModels
import SwiftUI

/// Paints the pictures that the view-models name. The client brings one that loads them, the gallery one that draws stand-ins.
@MainActor public protocol PictureSource {
  func picture(_ ref: PictureRef) -> AnyView
}

/// Around every screen: the fonts, the look and the pictures. The look follows the phone unless one is given. The design is dark
/// only: an app that uses this also needs UIUserInterfaceStyle = Dark, for what the system draws itself (alerts, menus, the keyboard).
public struct DillaTheme<Content: View>: View {
  @Environment(\.self) private var system
  @State private var isLow = false
  private let look: LookSettings?
  private let pictures: any PictureSource
  private let content: Content

  public init(look: LookSettings? = nil, pictures: any PictureSource = NoPictures(), @ViewBuilder content: () -> Content) {
    Typefaces.register()
    self.look = look
    self.pictures = pictures
    self.content = content()
  }

  public var body: some View {
    let look = look ?? LookSettings(system: system)
    content
      .environment(\.look, look)
      .environment(\.pictures, pictures)
      .environment(\.isLowWindow, isLow && !look.isLarge)
      // All of the window: the keyboard does not make it low.
      .background { Color.clear.onGeometryChange(for: Bool.self) { $0.size.height < Sizes.lowWindow } action: { isLow = $0 }.ignoresSafeArea() }
      .environment(\.colorScheme, .dark)
      .tint(look.colors.accentSign)
  }
}

extension EnvironmentValues {
  @Entry public var look = LookSettings(textFactor: 1, contrast: false, reducedMotion: false)
  @Entry public var pictures: any PictureSource = NoPictures()
  /// A split window, or a phone on its side: the header and the bar of a call leave more of it to what is between them. Not with large text, which needs the room.
  @Entry var isLowWindow = false
}

/// Where no theme is: a plain tile.
/// Pictures not loaded yet: a plain tile where each would be.
public struct NoPictures: PictureSource {
  public nonisolated init() {}
  public func picture(_ ref: PictureRef) -> AnyView { AnyView(Colors.stageTile) }
}
