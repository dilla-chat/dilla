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
  private let look: LookSettings?
  private let pictures: any PictureSource
  private let content: Content

  public init(look: LookSettings? = nil, pictures: any PictureSource, @ViewBuilder content: () -> Content) {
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
      .environment(\.colorScheme, .dark)
      .tint(look.colors.accentSign)
  }
}

extension EnvironmentValues {
  @Entry public var look = LookSettings(textFactor: 1, contrast: false, reducedMotion: false)
  @Entry public var pictures: any PictureSource = NoPictures()
}

/// Where no theme is: a plain tile.
private struct NoPictures: PictureSource {
  nonisolated init() {}
  func picture(_ ref: PictureRef) -> AnyView { AnyView(Colors.stageTile) }
}
