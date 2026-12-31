import SwiftUI
import UIKit

/// How the phone asks to be drawn: its text size, more contrast, less motion.
public struct LookSettings: Equatable, Sendable {
  /// 1 is the normal text size.
  public var textFactor: CGFloat
  public var contrast: Bool
  public var reducedMotion: Bool

  public init(textFactor: CGFloat, contrast: Bool, reducedMotion: Bool) {
    self.textFactor = textFactor
    self.contrast = contrast
    self.reducedMotion = reducedMotion
  }

  public init(system: EnvironmentValues) {
    self.init(textFactor: Self.textFactor(of: system.dynamicTypeSize), contrast: system.colorSchemeContrast == .increased, reducedMotion: system.accessibilityReduceMotion)
  }

  /// How much the system's body text, 17 at the normal size, grows at this step.
  public static func textFactor(of step: DynamicTypeSize) -> CGFloat {
    let body = 17.0
    let asked = UITraitCollection(preferredContentSizeCategory: UIContentSizeCategory(step))
    return UIFontMetrics(forTextStyle: .body).scaledValue(for: body, compatibleWith: asked) / body
  }

  public var colors: Palette { Palette(contrast: contrast) }
  var lengths: Lengths { Lengths(contrast: contrast) }
}

/// The lengths that change when the phone asks for more contrast. A view takes these from here, and all others from Sizes.
struct Lengths: Equatable, Sendable {
  /// Around somebody who speaks.
  let speakingRing: CGFloat
  /// The border of a field that is in use, and of the message field in any case.
  let fieldBorder: CGFloat
  /// Under a name in a text. Without more contrast there is none.
  let mentionUnderline: CGFloat
  /// At the left of a row that is selected.
  let selectedEdge: CGFloat
  /// Around what is selected, beside that edge. Without more contrast there is none.
  let selectedOutline: CGFloat
  /// Around a button that is off. Without more contrast it has no border.
  let offBorder: StrokeStyle?

  init(contrast: Bool) {
    speakingRing = contrast ? Sizes.icSpeakingRing : Sizes.speakingRing
    fieldBorder = contrast ? Sizes.icFieldBorder : 1
    mentionUnderline = contrast ? Sizes.icMentionUnderline : 0
    selectedEdge = contrast ? Sizes.icSelectedEdge : Sizes.activeEdge
    selectedOutline = contrast ? 1 : 0
    offBorder = contrast ? StrokeStyle(lineWidth: Sizes.icOffButtonLine, dash: [Sizes.icOffButtonDash, Sizes.icOffButtonGap]) : nil
  }
}

/// The colours that change when the phone asks for more contrast. A view takes these from here, and all others from Colors.
public struct Palette: Equatable, Sendable {
  /// Hints, times, counts, placeholders.
  public let textQuiet: Color
  /// Message text.
  public let textBody: Color
  /// The border of a button, a field or a chip.
  public let controlEdge: Color
  /// The same on raised ground: a filled control, a toast.
  public let controlEdgeRaised: Color
  /// The border of a card or a sheet.
  public let cardEdge: Color
  /// Lines between rows and bars.
  public let hairline: Color
  /// A sign that is more than decoration, though it is drawn as faintly: a chevron, the ring of someone idle.
  public let faintSign: Color
  /// The accent on links, icons and the back arrow. What is filled with the accent keeps Colors.accent.
  public let accentSign: Color
  /// Behind a sheet.
  public let scrim: Color
  /// The ground of words that lie on a picture, and the line around it.
  public let chipOnPicture: Color
  public let chipOnPictureEdge: Color

  public init(contrast: Bool) {
    textQuiet = contrast ? Colors.icTextQuiet : Colors.text2
    textBody = contrast ? Colors.icTextBody : Colors.textBody
    controlEdge = contrast ? Colors.icControlEdge : Colors.controlEdgePhone
    controlEdgeRaised = contrast ? Colors.icControlEdge : Colors.controlEdgePhoneRaised
    cardEdge = contrast ? Colors.icControlEdge : Colors.hairline2
    hairline = contrast ? Colors.icHairline : Colors.hairline
    faintSign = contrast ? Colors.text2 : Colors.edge
    accentSign = contrast ? Colors.icAccent : Colors.accent
    scrim = contrast ? Colors.icScrim : Colors.scrim
    chipOnPicture = contrast ? Colors.icChipOnPicture : Colors.chipOnPicture
    chipOnPictureEdge = contrast ? Colors.icChipOnPictureOutline : .clear
  }
}

extension MotionToken {
  public func seconds(_ look: LookSettings) -> Double { Double(look.reducedMotion ? reducedMs : ms) / 1000 }

  /// On the design's one curve. No animation when it takes no time: then the change just appears.
  public func animation(_ look: LookSettings) -> Animation? {
    let seconds = seconds(look)
    return seconds > 0 ? .timingCurve(Motion.curve.x1, Motion.curve.y1, Motion.curve.x2, Motion.curve.y2, duration: seconds) : nil
  }
}

extension LookSettings {
  /// From here on a row has no room for anything beside its name, so what stood there goes under it.
  public var isLarge: Bool { textFactor >= 1.5 }

  /// A length the design gives at the smallest, the normal and the large text size of the phone: between them it goes in a straight
  /// line, and past them it stays.
  func step(_ normal: CGFloat, smallest: CGFloat, large: CGFloat) -> CGFloat {
    if textFactor <= 1 { return smallest + (normal - smallest) * max(0, (textFactor - TextSteps.smallest) / (1 - TextSteps.smallest)) }
    return normal + (large - normal) * min(1, (textFactor - 1) / (TextSteps.large - 1))
  }

  /// From the first accessibility size a conversation's rail folds: the avatar goes into the name's line, the words take the width.
  var railFolds: Bool { textFactor >= Self.textFactor(of: .accessibility1) }
}
