import SwiftUI

/// The wide button of a form. One main button per screen.
struct WideButton: View {
  /// `aside`: the way to begin a step whose end is the main one.
  enum Kind { case main, secondary, aside, danger, join }

  @Environment(\.look) private var look
  let title: String
  var kind = Kind.main
  /// Drawn after the title; not said.
  var arrow = false
  /// A way beside the others: lower, and in regular letters.
  var isLight = false
  /// The instance is asked, so it is off. A reader is told, unless the title says so itself.
  var busy = false
  var saysBusy = false
  var off = false
  let action: () -> Void

  /// An arrow is a drawing, wherever it stands.
  private var spokenTitle: String { (title.hasSuffix(" →") ? String(title.dropLast(2)) : title).replacing(" → ", with: ", ") }

  var body: some View {
    Button(action: action) {
      HStack(spacing: Sizes.buttonGap) {
        if busy { Spinner() }
        Text(verbatim: arrow ? "\(title) →" : title).type(isLight ? kind == .aside ? Type.body.semibold : Type.body : Type.row.bold).multilineTextAlignment(.center)
      }
      .foregroundStyle(ink)
      .padding(.vertical, Sizes.buttonPaddingVertical).padding(.horizontal, Sizes.buttonPaddingHorizontal)
      .frame(maxWidth: .infinity, minHeight: isLight ? Sizes.touchTarget : Sizes.button)
      .background(ground, in: shape)
      .overlay { if isOff { if let border = look.lengths.offBorder { shape.strokeBorder(look.colors.controlEdge, style: border) } } else if kind == .secondary { shape.strokeBorder(look.colors.controlEdge) } else if kind == .aside { shape.strokeBorder(look.colors.accentSign) } }
      .contentShape(Rectangle())
      .accessibilityElement(children: .ignore) // else the spinner makes another element of the button, and a reader loses its place
    }
    .buttonStyle(WordsStyle(busy: busy))
    .disabled(isOff)
    .accessibilityLabel(Text(said: spokenTitle.plain)).accessibilityValue(Text(said: busy && !saysBusy ? Words.s41CheckingWithTheServer() : ""))
  }

  private var isOff: Bool { off || busy }
  private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: Sizes.radiusButton) }

  private var ink: Color {
    if isOff { return look.colors.textQuiet }
    return switch kind {
    case .secondary: Colors.text
    case .aside: look.colors.accentSign
    default: Colors.inkOnAccent
    }
  }

  private var ground: Color {
    if isOff { return Colors.surfaceHigh }
    return switch kind {
    case .main: Colors.accent
    case .secondary, .aside: .clear
    case .danger: Colors.danger
    case .join: Colors.live
    }
  }
}

/// A smaller outlined button: beside a field, under it, or in a banner.
struct SmallButton: View {
  @Environment(\.look) private var look
  let title: String
  var wide = false
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      Text(ours: title).type(Type.interfaceLarge.semibold).foregroundStyle(Colors.text).multilineTextAlignment(.center)
        .fixedSize(horizontal: wide, vertical: false) // the longest of a row takes from the others what it needs
        .padding(.horizontal, wide ? 0 : Sizes.bannerButtonPadding)
        .frame(maxWidth: wide ? .infinity : nil, minHeight: Sizes.buttonSmall)
        .overlay { RoundedRectangle(cornerRadius: Sizes.radiusButton).strokeBorder(look.colors.controlEdge) }
        .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
  }
}

/// A button that is only a text: a way on in the accent, a way out in grey.
struct TextButton: View {
  @Environment(\.look) private var look
  let title: String
  var quiet = false
  /// It cannot be undone.
  var isDanger = false
  /// It is under way, and the title says so.
  var busy = false
  var off = false
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      HStack(spacing: Sizes.buttonGap) {
        if busy { Spinner() }
        Text(ours: title).type(Type.body).foregroundStyle(busy || off ? look.colors.textQuiet : isDanger ? Colors.danger : quiet ? Colors.textStrong : look.colors.accentSign).multilineTextAlignment(.center)
      }
      .frame(minHeight: Sizes.buttonSmall).contentShape(Rectangle())
      .accessibilityElement(children: .ignore) // as on `WideButton`
    }
    .buttonStyle(WordsStyle(busy: busy)).disabled(busy || off)
    .accessibilityLabel(Text(ours: title))
  }
}

/// Turns while something is under way; stands still with reduced motion. The text beside it says what.
struct Spinner: View {
  @Environment(\.look) private var look
  @State private var turning = false
  var ink = Colors.accent2

  var body: some View {
    Circle().stroke(look.colors.controlEdge, lineWidth: Sizes.spinnerEdge)
      .overlay { Circle().trim(from: 0, to: 0.25).stroke(ink, lineWidth: Sizes.spinnerEdge) }
      .padding(Sizes.spinnerEdge / 2)
      .frame(width: Sizes.spinner, height: Sizes.spinner)
      .rotationEffect(.degrees(turning ? 360 : 0))
      .onChange(of: look.reducedMotion, initial: true) {
        let seconds = Motion.loadingSweep.seconds(look)
        withAnimation(seconds > 0 ? .linear(duration: seconds).repeatForever(autoreverses: false) : .linear(duration: 0)) { turning = seconds > 0 }
      }
      .accessibilityHidden(true)
  }
}

/// As the plain style, which dims what is off once more. But where the words say what is under way, they are there to be read.
private struct WordsStyle: ButtonStyle {
  @Environment(\.isEnabled) private var isOn
  let busy: Bool

  func makeBody(configuration: Configuration) -> some View {
    configuration.label.opacity(busy ? 1 : !isOn ? 1 / 2 : configuration.isPressed ? 3 / 4 : 1)
  }
}

/// A row takes the raised ground while a finger is on it.
struct RowStyle: ButtonStyle {
  func makeBody(configuration: Configuration) -> some View {
    configuration.label.contentShape(Rectangle())
      .background(configuration.isPressed ? Colors.surfaceHigh : .clear, in: RoundedRectangle(cornerRadius: Sizes.radiusRow))
  }
}
