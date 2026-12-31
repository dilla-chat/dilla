import CoreText
import ScreenModels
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
  /// The style at the phone's text size. A style with steps is the design's at the smallest text size (xSmall), the normal one
  /// (large) and the large one (xxxLarge), and between them it moves along; past the large one it grows to its largest at the
  /// largest accessibility size. A style without steps grows with the phone's text up to its largest, and the line moves along
  /// between its two ends; the small ones never go under their design size.
  public func at(_ factor: CGFloat) -> ScaledType {
    if let steps { return stepped(steps, factor) }
    let isSmall = size <= Type.extraSmall.size
    let scaled = min(size * (isSmall ? max(factor, 1) : factor), largestSize)
    guard scaled > size else { return ScaledType(size: scaled, line: line * scaled / size) }
    return ScaledType(size: scaled, line: line + (largestLine - line) * (scaled - size) / (largestSize - size))
  }

  private func stepped(_ steps: TypeSteps, _ factor: CGFloat) -> ScaledType {
    let points: [(at: CGFloat, size: CGFloat, line: CGFloat)] = [
      (TextSteps.smallest, steps.smallestSize, steps.smallestLine), (1, size, line),
      (TextSteps.large, steps.largeSize, steps.largeLine), (TextSteps.largest, largestSize, largestLine),
    ]
    if factor <= points[0].at { return ScaledType(size: points[0].size, line: points[0].line) }
    for (low, high) in zip(points, points.dropFirst()) where factor <= high.at {
      let share = (factor - low.at) / (high.at - low.at)
      return ScaledType(size: low.size + (high.size - low.size) * share, line: low.line + (high.line - low.line) * share)
    }
    return ScaledType(size: largestSize, line: largestLine)
  }

  /// The family's face in this weight; for the phone's own face, the system's.
  func uiFont(_ size: CGFloat) -> UIFont {
    if family == .system { return .systemFont(ofSize: size, weight: Self.systemWeight(weight)) }
    return UIFont(name: typeface, size: size) ?? .systemFont(ofSize: size)
  }

  /// The same as a font of SwiftUI, at a size that has grown already.
  func font(_ size: CGFloat) -> Font {
    if family == .system { return .system(size: size, weight: Font.Weight(Self.systemWeight(weight))) }
    return .custom(typeface, fixedSize: size)
  }

  private static func systemWeight(_ weight: Int) -> UIFont.Weight {
    switch weight {
    case ..<350: .light
    case ..<500: .regular
    case ..<650: .semibold
    case ..<750: .bold
    default: .heavy
    }
  }

  var typeface: String {
    guard family != .system else { return UIFont.systemFont(ofSize: size).fontName }
    let font = Fonts.all.first { $0.family == family && $0.weight == weight }
    assert(font != nil) // a weight that the family does not have would be drawn in the system's font
    return font?.name ?? ""
  }
}

/// The phone's text sizes where the design draws its styles with steps: as factors of the normal size, as `LookSettings` has them.
enum TextSteps {
  static let smallest = LookSettings.textFactor(of: .xSmall)
  static let large = LookSettings.textFactor(of: .xxxLarge)
  static let largest = LookSettings.textFactor(of: .accessibility5)
}

extension Font.Weight {
  init(_ weight: UIFont.Weight) {
    self = switch weight {
    case .light: .light
    case .semibold: .semibold
    case .bold: .bold
    case .heavy: .heavy
    default: .regular
    }
  }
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
  public func type(_ token: TypeToken) -> some View { modifier(TypeStyle(token: token, isSlanted: false)) }

  /// The same, leaning. The family has no italics, and SwiftUI's `italic()` does nothing for a font without them.
  func slanted(_ token: TypeToken) -> some View { modifier(TypeStyle(token: token, isSlanted: true)) }
}

/// A text that the design draws in capitals. A screen reader gets it as it is written: it may spell out capitals.
struct Capitals: View {
  let text: String
  var isBold = false

  /// A label on the text would become capitals along with it, so a plain text stands in for it.
  var body: some View { Text(verbatim: text).type(isBold ? Type.micro.bold : Type.micro).accessibilityRepresentation { Text(verbatim: text).type(Type.micro.asWritten) } }
}

extension TypeToken {
  /// The same size in another of the family's weights.
  func weight(_ weight: Int) -> TypeToken {
    TypeToken(size: size, line: line, weight: weight, tracking: tracking, largestSize: largestSize, largestLine: largestLine, family: family, capitals: capitals, steps: steps)
  }
  var bold: TypeToken { weight(700) }
  var semibold: TypeToken { weight(600) }
  var regular: TypeToken { weight(400) }

  /// The same style in capitals, as far apart as the small labels'.
  var inCapitals: TypeToken {
    TypeToken(size: size, line: line, weight: weight, tracking: Type.micro.tracking, largestSize: largestSize, largestLine: largestLine, family: family, capitals: true, steps: steps)
  }

  /// The same style without its capitals.
  var asWritten: TypeToken {
    TypeToken(size: size, line: line, weight: weight, tracking: tracking, largestSize: largestSize, largestLine: largestLine, family: family, capitals: false, steps: steps)
  }

  /// The style at a share of its size, for a name that is made smaller before it is cut.
  func smaller(_ share: CGFloat) -> TypeToken {
    TypeToken(
      size: size * share, line: line * share, weight: weight, tracking: tracking, largestSize: largestSize * share, largestLine: largestLine * share,
      family: family, capitals: capitals,
      steps: steps.map { TypeSteps(smallestSize: $0.smallestSize * share, smallestLine: $0.smallestLine * share, largeSize: $0.largeSize * share, largeLine: $0.largeLine * share) })
  }
}

extension View {
  /// For an element whose text the design lets end in "…". The sweep takes a cut text only from elements that carry this.
  /// A mark on what holds the text does not excuse it. The tests ask every other text whether it was cut.
  public func mayShorten() -> some View { accessibilityIdentifier(Shortening.identifier).transformPreference(Text.LayoutKey.self) { $0 = [] } }

  /// Hidden from the reader, because another stop says or offers it. A test sees it all the same; by this the sweep leaves it out of
  /// what is read, and still looks at its size and its place.
  public func unheard() -> some View { accessibilityHidden(true).accessibilityIdentifier(Unheard.identifier) }

  /// The same for a part that is a stop of its own elsewhere.
  @ViewBuilder func unheard(if isPart: Bool) -> some View { if isPart { unheard() } else { self } }

  /// Under something that has to be closed first, and so neither read nor pressed. The sweep passes it over.
  @ViewBuilder func outOfReach(if isCovered: Bool) -> some View { if isCovered { accessibilityHidden(true).accessibilityIdentifier(OutOfReach.identifier) } else { self } }

  /// A line that is read by itself but is lower than a finger: whoever hears it finds it over the height of a touch, and it is drawn
  /// as it was.
  func heardOverATouch() -> some View { contentShape(.accessibility, AtLeastATouch()) }

  /// For a button with a label of its own: one stop for the reader, whose texts the system's audit still sees. Under a label alone
  /// it would not look at them, and with its children left out the button could not be pressed without a finger.
  func isOneButton() -> some View { accessibilityElement(children: .combine) }
}
/// As wide as what it is around, and as high as a touch where that is lower.
private struct AtLeastATouch: Shape {
  func path(in rect: CGRect) -> Path { Path(rect.insetBy(dx: 0, dy: -max(0, (Sizes.touchTarget - rect.height) / 2))) }
}

public enum Shortening { public static let identifier = String(describing: Shortening.self) }

/// The mark of a field that takes a tap anywhere in the box around its text.
public enum BoxedField { public static let identifier = String(describing: BoxedField.self) }

/// The mark of a row that is moved sideways: what is in it may pass the sides of the screen, and the sweep brings it there.
public enum Sideways { public static let identifier = String(describing: Sideways.self) }

/// The mark of what a test sees and a reader does not hear: see `unheard()`.
public enum Unheard { public static let identifier = String(describing: Unheard.self) }

/// The mark of what lies under something that has to be closed first: see `outOfReach(if:)`.
public enum OutOfReach { public static let identifier = String(describing: OutOfReach.self) }

/// The mark of a button that floats over a list: it is drawn above the rows, and they pass under it.
public enum Floats { public static let identifier = String(describing: Floats.self) }

/// The mark of a group with a name: what is in it are the stops, and the group itself is none.
public enum NamedGroup { public static let identifier = String(describing: NamedGroup.self) }

private struct TypeStyle: ViewModifier {
  @Environment(\.look) private var look
  let token: TypeToken
  let isSlanted: Bool

  init(token: TypeToken, isSlanted: Bool) {
    Typefaces.register() // a preview or a test may have no theme
    self.token = token
    self.isSlanted = isSlanted
  }

  func body(content: Content) -> some View {
    let scaled = token.at(look.textFactor)
    content
      .font(isSlanted ? slanted(scaled.size) : token.font(scaled.size)) // fixed: the size has grown already
      .tracking(token.tracking * scaled.size)
      .textCase(token.capitals ? .uppercase : nil)
      .modifier(LineBox(token: token, scaled: scaled))
  }

  /// As far as a browser leans it, a quarter to the side.
  private func slanted(_ size: CGFloat) -> Font {
    var lean = CGAffineTransform(a: 1, b: 0, c: 1 / 4, d: 1, tx: 0, ty: 0)
    return Font(CTFontCreateCopyWithAttributes(token.uiFont(size) as CTFont, size, &lean, nil))
  }
}

extension EnvironmentValues {
  /// No line lower than the font's own. Only for the sweep: the system's audit measures a text with the font's own lines, and takes
  /// the design's lower ones for cut. What is whole with the higher lines is whole with the design's.
  @Entry public var hasLooseLines = false
}

/// Makes a line as high as the design says. Most of its lines are lower than the font's own.
private struct LineBox: ViewModifier {
  @Environment(\.hasLooseLines) private var hasLooseLines
  let token: TypeToken
  let scaled: ScaledType

  func body(content: Content) -> some View {
    if hasLooseLines, let own = Optional(token.uiFont(scaled.size).lineHeight), own > scaled.line {
      content
    } else if #available(iOS 26, *) {
      content.lineHeight(.exact(points: scaled.line))
    } else {
      // Before iOS 26 lines cannot be moved closer than the font sets them: one line is right, more are a little too far apart.
      let more = scaled.line - token.uiFont(scaled.size).lineHeight
      content.lineSpacing(max(more, 0)).padding(.vertical, more / 2)
    }
  }
}

extension Text {
  /// A line of ours with something in it that somebody has written, each such piece `isolated`. A reader hears it without those signs.
  init(ours line: String) { self = Text(verbatim: line).accessibilityLabel(Text(said: line)) }

  /// What only a reader hears. Every label, value and action is made with this: the system itself puts signs around a name that
  /// runs from right to left when it stands in one of our words.
  init(said line: String) { self = Text(verbatim: line.plain) }
}

/// What somebody wrote, with who it was in front: each runs in its own direction.
func written(by author: String?, _ text: String) -> String { author.map { "\($0.isolated): \(text.isolated)" } ?? text.isolated }

extension Excerpt {
  /// What is hidden or from a blocked person is said to be so, and nothing else of it.
  var words: String {
    switch kind {
    case .text(let text): text
    case .hidden: Words.d2HiddenText()
    case .blocked: Words.shellMessageReplyBlocked()
    case .holds(.pictures(let count)): Words.g1NPictures(n: count)
    case .holds(.gif): Words.shellAttachmentGif()
    case .holds(.files(let count)): count == 1 ? Words.activityFile() : Words.s48NFiles(n: count)
    case .holds(.poll): Words.activityPoll()
    case .holds(.other): Words.g1SomethingThisAppCannotShow()
    }
  }
  /// With who wrote it in front, but for a blocked person, who is not named.
  func written(by author: String?) -> String { DillaUI.written(by: kind == .blocked ? nil : author, words) }
}

extension String {
  /// The name of a file as it may be shown.
  var fileName: String { safeName(unnamed: Words.shellAttachmentUnnamed()) }
}
