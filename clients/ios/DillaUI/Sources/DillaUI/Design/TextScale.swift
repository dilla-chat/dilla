import CoreText
import SwiftUI
import UIKit

/// A style's size and line at one text size of the phone.
public struct ScaledType: Equatable, Sendable {
  public let size: CGFloat
  public let line: CGFloat

  public init(size: CGFloat, line: CGFloat) {
    self.size = size
    self.line = line
  }
}

extension TypeToken {
  /// The size grows with the phone's text up to the style's largest, and the line moves along between its two ends. The small
  /// styles never go under their design size.
  public func at(_ factor: CGFloat) -> ScaledType {
    let isSmall = size <= Type.extraSmall.size
    let scaled = min(size * (isSmall ? max(factor, 1) : factor), largestSize)
    guard scaled > size else { return ScaledType(size: scaled, line: line * scaled / size) }
    return ScaledType(size: scaled, line: line + (largestLine - line) * (scaled - size) / (largestSize - size))
  }

  var typeface: String { Fonts.all.first { $0.family == family && $0.weight == weight }?.name ?? "" }
}

/// The package's fonts, known to the app from the first theme on.
public enum Typefaces {
  private static let registered: Void = {
    for case let url? in Fonts.all.map(\.url) { CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil) }
  }()

  public static func register() { registered }
}

extension View {
  /// Draws text in a style of the design, at the size the look asks for.
  public func type(_ token: TypeToken) -> some View { modifier(TypeStyle(token: token)) }
}

private struct TypeStyle: ViewModifier {
  @Environment(\.look) private var look
  let token: TypeToken

  func body(content: Content) -> some View {
    let scaled = token.at(look.textFactor)
    content
      .font(Font.custom(token.typeface, fixedSize: scaled.size)) // fixed: the size has grown already
      .tracking(token.tracking * scaled.size)
      .textCase(token.capitals ? .uppercase : nil)
      .modifier(LineBox(typeface: token.typeface, scaled: scaled))
  }
}

/// Makes a line as high as the design says. Most of its lines are lower than the font's own.
private struct LineBox: ViewModifier {
  let typeface: String
  let scaled: ScaledType

  func body(content: Content) -> some View {
    if #available(iOS 26, *) {
      content.lineHeight(.exact(points: scaled.line))
    } else {
      // Before iOS 26 lines cannot be moved closer than the font sets them: one line is right, more are a little too far apart.
      let more = scaled.line - (UIFont(name: typeface, size: scaled.size)?.lineHeight ?? scaled.line)
      content.lineSpacing(max(more, 0)).padding(.vertical, more / 2)
    }
  }
}
