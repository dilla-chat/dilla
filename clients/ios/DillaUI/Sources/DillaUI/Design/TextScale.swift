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

/// The package's fonts, known to the app from the first theme or styled text on.
public enum Typefaces {
  private static let registered: Void = {
    for file in Fonts.all {
      var problem: Unmanaged<CFError>?
      let done = file.url.map { CTFontManagerRegisterFontsForURL($0 as CFURL, .process, &problem) } ?? false
      let isKnown = problem.map { CFErrorGetCode($0.takeRetainedValue()) == CTFontManagerError.alreadyRegistered.rawValue } ?? false
      assert(done || isKnown) // else the package was built without its fonts
    }
  }()

  public static func register() { registered }
}

extension View {
  /// Draws text in a style of the design, at the size the look asks for.
  public func type(_ token: TypeToken) -> some View { modifier(TypeStyle(token: token)) }
}

/// A text that the design draws in capitals. A screen reader gets it as it is written: it may spell out capitals.
struct Capitals: View {
  let text: String

  var body: some View { Text(verbatim: text).type(Type.micro).accessibilityLabel(Text(verbatim: text)) }
}

extension TypeToken {
  /// The same size in another of the family's weights.
  func weight(_ weight: Int) -> TypeToken {
    TypeToken(size: size, line: line, weight: weight, tracking: tracking, largestSize: largestSize, largestLine: largestLine, family: family, capitals: capitals)
  }
  var bold: TypeToken { weight(700) }
  var semibold: TypeToken { weight(600) }
  var regular: TypeToken { weight(400) }
}

extension View {
  /// For an element whose text the design lets end in "…". The sweep takes a cut text only from elements that carry this.
  public func mayShorten() -> some View { accessibilityIdentifier(Shortening.identifier) }
}
public enum Shortening { public static let identifier = String(describing: Shortening.self) }

private struct TypeStyle: ViewModifier {
  @Environment(\.look) private var look
  let token: TypeToken

  init(token: TypeToken) {
    Typefaces.register() // a preview or a test may have no theme
    self.token = token
  }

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
