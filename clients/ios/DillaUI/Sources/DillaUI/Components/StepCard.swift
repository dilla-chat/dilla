import SwiftUI

/// A whole screen to fill in: it fills the phone, and scrolls as soon as the text or the keyboard needs the room. What is in
/// `foot` stands at the bottom, and after the rest when there is no room left.
///
/// Another `title` is another page: it stands at its top, and a reader is told of it and goes on from its first header.
struct FormScreen<Content: View, Foot: View>: View {
  let title: String
  var back: (() -> Void)?
  @ViewBuilder let content: Content
  @ViewBuilder let foot: Foot

  /// The field that has the keyboard, and the foot, where they stand in the form.
  @State private var inUse: CGRect?
  @State private var footFrame: CGRect?
  @State private var position = ScrollPosition()

  var body: some View {
    GeometryReader { space in
      ScrollView {
        VStack(alignment: .leading, spacing: 0) {
          // Each as high as it wants to be: a page a little higher than the screen would else be pressed into it, and a text cut.
          VStack(alignment: .leading, spacing: 0) { content }.fixedSize(horizontal: false, vertical: true)
          Spacer(minLength: Sizes.formButtonTop)
          VStack(spacing: 0) { foot }.frame(maxWidth: .infinity).fixedSize(horizontal: false, vertical: true)
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(FormSpace.form)) } action: { footFrame = $0 }
        }
        .padding(.horizontal, Sizes.marginForm).padding(.bottom, Sizes.buttonBelow)
        .frame(maxWidth: .infinity, minHeight: space.size.height, alignment: .topLeading)
        .coordinateSpace(.named(FormSpace.form))
      }
      .scrollBounceBehavior(.basedOnSize)
      .scrollDismissesKeyboard(.interactively)
      .scrollPosition($position)
      .onPreferenceChange(FieldInUse.self) { inUse = $0 }
      // The keyboard comes, or another field takes it: as much of what follows the field as there is room for, its foot's button
      // above the keys where that fits, and the field always in sight.
      .onChange(of: Reach(height: space.size.height, field: inUse)) { _, now in
        guard let field = now.field, let footFrame else { return }
        let below = footFrame.maxY + Sizes.buttonBelow - now.height, above = field.minY - Sizes.marginForm
        position.scrollTo(y: max(0, min(below, above)))
      }
    }
    .modifier(PageStart(title: title))
    .id(title)
    .modifier(EdgeBack(back: back))
    .background { Glow(token: Colors.glowOnboarding).ignoresSafeArea() }
    .background { Colors.ground.ignoresSafeArea() }
  }
}

/// The form's own coordinates, where its field in use and its foot stand.
enum FormSpace: Hashable { case form }

extension FormScreen {
  private struct Reach: Equatable {
    let height: CGFloat
    let field: CGRect?
  }
}

/// Where the field that has the keyboard stands in its form (`FormScreen`): nil while none has it.
struct FieldInUse: PreferenceKey {
  static let defaultValue: CGRect? = nil
  static func reduce(value: inout CGRect?, nextValue: () -> CGRect?) { value = value ?? nextValue() }
}

extension View {
  /// Tells the form where this field is while it has the keyboard.
  func tellsTheFormWhenInUse(_ isInUse: Bool) -> some View {
    background {
      GeometryReader { field in Color.clear.preference(key: FieldInUse.self, value: isInUse ? field.frame(in: .named(FormSpace.form)) : nil) }
    }
  }
}

/// Tells whoever hears the screen of a new page, and lets them read on from its title. A phone that is turned keeps the page, and
/// moves nobody.
private struct PageStart: ViewModifier {
  @Environment(\.readerFocus) private var reader
  @Environment(\.isReadOut) private var isReadOut
  @Environment(\.accessibilityVoiceOverEnabled) private var isVoiceOverOn
  @State private var anchor = Anchor()
  let title: String
  /// Any header that says it, not only the screen's first (a part of a page that comes in place of another).
  var anywhere = false

  func body(content: Content) -> some View {
    content.background { AnchorView(anchor: anchor).accessibilityHidden(true) }
      .task {
        guard isReadOut ?? isVoiceOverOn else { return }
        // The tree for the reader follows a little later: until then the page before may be in it, or nothing. It is looked at until
        // the title is there or the page is gone, and less and less often.
        var pause = Duration.milliseconds(16)
        while true {
          try? await Task.sleep(for: pause)
          guard !Task.isCancelled else { return }
          let says = { (header: NSObject) in header.accessibilityLabel?.plain.hasPrefix(title.plain) == true }
          if let found = anchor.view?.window?.firstHeader(where: anywhere ? says : { _ in true }), says(found) { return reader.move(found) }
          pause = min(pause * 1.25, .milliseconds(250))
        }
      }
  }

  @MainActor final class Anchor { weak var view: UIView? }

  private struct AnchorView: UIViewRepresentable {
    let anchor: Anchor
    func makeUIView(context: Context) -> UIView {
      let view = UIView()
      anchor.view = view
      return view
    }
    func updateUIView(_ view: UIView, context: Context) {}
  }
}

extension NSObject {
  /// The first header below this in the order of the reader, of those that `pass`.
  @MainActor fileprivate func firstHeader(where pass: (NSObject) -> Bool) -> NSObject? {
    if accessibilityElementsHidden || (self as? UIView)?.isHidden == true { return nil }
    if isAccessibilityElement { return accessibilityTraits.contains(.header) && pass(self) ? self : nil }
    let count = accessibilityElementCount()
    let below = count != NSNotFound && count > 0 ? (0..<count).compactMap { accessibilityElement(at: $0) as? NSObject } : (self as? UIView)?.subviews ?? []
    for element in below { if let found = element.firstHeader(where: pass) { return found } }
    return nil
  }
}

extension View {
  /// Takes whoever hears the screen to the header that says `title` when this comes, once that header is there.
  func readerGoes(toHeader title: String) -> some View { modifier(PageStart(title: title, anywhere: true)) }
}

/// A swipe from the left edge does what the way back in the header does. Where nothing leads back it does nothing, and
/// it is taken all the same: it would else press a button that it ends on.
private struct EdgeBack: ViewModifier {
  let back: (() -> Void)?

  func body(content: Content) -> some View { content.gesture(EdgePan(back: back)) }

  private struct EdgePan: UIGestureRecognizerRepresentable {
    let back: (() -> Void)?

    func makeUIGestureRecognizer(context: Context) -> UIScreenEdgePanGestureRecognizer {
      let pan = UIScreenEdgePanGestureRecognizer()
      pan.edges = .left
      return pan
    }

    func handleUIGestureRecognizerAction(_ pan: UIScreenEdgePanGestureRecognizer, context: Context) {
      guard pan.state == .ended, let page = pan.view else { return }
      // Pulled or thrown over a third of the page; one that is taken back leaves it.
      let way = pan.translation(in: page).x, speed = pan.velocity(in: page).x
      if speed >= 0 && way + speed / 5 > page.bounds.width / 3 { back?() }
    }
  }
}

/// Light from the edge of the screen.
struct Glow: View {
  let token: GlowToken

  var body: some View {
    GeometryReader { space in
      let size = CGSize(width: 2 * token.width * space.size.width, height: 2 * token.height * space.size.height)
      EllipticalGradient(stops: [.init(color: token.color, location: 0), .init(color: token.edge, location: token.end)], center: .center, startRadiusFraction: 0, endRadiusFraction: 0.5)
        .frame(width: size.width, height: size.height)
        .position(x: token.x * space.size.width, y: token.y * space.size.height)
    }
    .clipped().allowsHitTesting(false).accessibilityHidden(true)
  }
}

/// Which step of how many this is, in words and in marks.
struct Step {
  let text: String
  let at: Int
  let of: Int

  static func signIn(_ at: Int) -> Step { Step(text: Words.a2Step1SignInStepNOf(n: at), at: at, of: 4) }

  /// `at` is counted without the terms, which come after the first step where there are any.
  static func join(_ at: Int, withTerms: Bool, isTerms: Bool = false) -> Step {
    let all = withTerms ? 7 : 6, at = withTerms && at > 1 && !isTerms ? at + 1 : at
    return Step(text: Words.onboardingStep(n: at, total: all), at: at, of: all)
  }
}

/// A step of signing in or of joining: where one is, which step, a title, and what it is about. Without a `place` the app's own name
/// stands there.
struct StepPage<Content: View, Foot: View>: View {
  @Environment(\.look) private var look
  let place: String?
  var back: (() -> Void)?
  /// The way back is there, and has to wait.
  var isBackOff = false
  let step: Step
  let title: String
  let text: String?
  @ViewBuilder let content: Content
  @ViewBuilder let foot: Foot

  var body: some View {
    FormScreen(title: title, back: back) {
      if let place { FormHeader(place: place, back: back).disabled(isBackOff) } else { BrandHeader(withCaret: true) }
      StepLabel(text: step.text, step: step.at, of: step.of).padding(.top, Sizes.formButtonTop)
      Text(ours: title).type(Type.heading).foregroundStyle(Colors.text).accessibilityAddTraits(.isHeader).padding(.top, Sizes.formTitleTop)
      if let text { Text(ours: text).type(Type.body).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.sheetTitleGap) }
      content
    } foot: {
      foot
    }
  }
}

/// "SIGN IN · STEP 2 OF 4" with a mark for each step: dots for those done, a bar for this one, grey for what comes.
struct StepLabel: View {
  @Environment(\.look) private var look
  let text: String
  let step: Int
  let of: Int

  var body: some View {
    HStack(spacing: Sizes.stepGap) {
      Capitals(text: text).foregroundStyle(look.colors.textQuiet).frame(maxWidth: .infinity, alignment: .leading)
      HStack(spacing: Sizes.stepGap) {
        ForEach(1...of, id: \.self) { each in
          Capsule().fill(each <= step ? look.colors.accentSign : Colors.controlEdge)
            .frame(width: each == step ? Sizes.stepMarkActive : Sizes.stepMark, height: Sizes.stepMarkHeight)
        }
      }
      .accessibilityHidden(true)
    }
  }
}

/// What a form shows in a box of its own.
struct Card<Content: View>: View {
  @Environment(\.look) private var look
  @ViewBuilder let content: Content

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusCard)
    content.padding(Sizes.cardPadding).frame(maxWidth: .infinity, alignment: .leading)
      .background(Colors.surface, in: shape).overlay { shape.strokeBorder(look.colors.cardEdge) }
  }
}

/// Something is missing, and it stays said until the person closes it. The way to close it is read after its first line.
struct WarningCard: View {
  @Environment(\.look) private var look
  let title: String
  let text: String
  /// With a yellow edge; without it, a card that only tells.
  var isWarning = true
  let close: () -> Void

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusCard), line = Type.body.at(look.textFactor).line
    VStack(alignment: .leading, spacing: Sizes.fieldGap) {
      HStack(alignment: .top, spacing: 0) {
        Text(verbatim: title).type(Type.body.bold).foregroundStyle(Colors.text).frame(maxWidth: .infinity, alignment: .leading).announced(title)
        Button(action: close) {
          Icons.close.resizable().frame(width: Sizes.searchIcon, height: Sizes.searchIcon).foregroundStyle(Colors.textStrong).frame(width: Sizes.touchTarget, height: Sizes.touchTarget).contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilityLabel(Text(said: Words.shellLightboxClose()))
        .padding(.vertical, (line - Sizes.touchTarget) / 2).padding(.trailing, -Sizes.cardPadding) // it stands at the height of the first line
      }
      Text(verbatim: text).type(Type.interfaceLarge).foregroundStyle(Colors.textStrong)
    }
    .padding(Sizes.cardPadding).frame(maxWidth: .infinity, alignment: .leading)
    .background(Colors.surface)
    .overlay(alignment: .leading) { if isWarning { Colors.warn.frame(width: Sizes.bannerEdge) } }
    .clipShape(shape).overlay { shape.strokeBorder(look.colors.cardEdge) }
  }
}

/// One of a few ways, with what it means.
struct ChoiceCard: View {
  @Environment(\.look) private var look
  let title: String
  let text: String
  let isChosen: Bool
  let choose: () -> Void

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusCard)
    Button(action: choose) {
      HStack(alignment: .top, spacing: Sizes.pickRowGap) {
        Circle().strokeBorder(isChosen ? look.colors.accentSign : look.colors.controlEdge, lineWidth: isChosen ? Sizes.radioRing : 1).frame(width: Sizes.radio, height: Sizes.radio)
        VStack(alignment: .leading, spacing: Sizes.rowPreviewGap) {
          Text(verbatim: title).type(Type.body.semibold).foregroundStyle(Colors.text)
          Text(ours: text).type(Type.interface).foregroundStyle(Colors.textStrong)
        }
        .multilineTextAlignment(.leading)
      }
      .padding(Sizes.choiceCardPadding).frame(maxWidth: .infinity, alignment: .leading)
      .background(isChosen ? Colors.tintAccent.opacity(1 / 2) : Colors.surface, in: shape)
      .overlay { shape.strokeBorder(isChosen ? look.colors.accentSign : look.colors.cardEdge) }
      .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .isOneButton()
    .accessibilityLabel(Text(said: title)).accessibilityValue(Text(said: text))
    .accessibilityAddTraits(isChosen ? .isSelected : [])
  }
}
