import SwiftUI

/// A whole screen to fill in: it fills the phone, and scrolls as soon as the text or the keyboard needs the room. What is in
/// `foot` stands at the bottom, and after the rest when there is no room left.
struct FormScreen<Content: View, Foot: View>: View {
  @ViewBuilder let content: Content
  @ViewBuilder let foot: Foot

  var body: some View {
    GeometryReader { space in
      ScrollView {
        VStack(alignment: .leading, spacing: 0) {
          content
          Spacer(minLength: Sizes.formButtonTop)
          foot.frame(maxWidth: .infinity)
        }
        .padding(.horizontal, Sizes.marginForm).padding(.bottom, Sizes.buttonBelow)
        .frame(maxWidth: .infinity, minHeight: space.size.height, alignment: .topLeading)
      }
      .scrollBounceBehavior(.basedOnSize)
      .scrollDismissesKeyboard(.interactively)
    }
    .background { Glow(token: Colors.glowOnboarding).ignoresSafeArea() }
    .background { Colors.ground.ignoresSafeArea() }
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

/// A step of signing in: where one is, which step, a title, and what it is about.
struct SignInStep<Content: View, Foot: View>: View {
  @Environment(\.look) private var look
  let place: String
  var back: (() -> Void)?
  let step: Int
  let title: String
  let text: String?
  @ViewBuilder let content: Content
  @ViewBuilder let foot: Foot

  var body: some View {
    FormScreen {
      FormHeader(place: place, back: back)
      StepLabel(text: Words.a2Step1SignInStepNOf(n: step), step: step, of: 4).padding(.top, Sizes.formButtonTop)
      Text(verbatim: title).type(Type.heading).foregroundStyle(Colors.text).accessibilityAddTraits(.isHeader).padding(.top, Sizes.formTitleTop)
      if let text { Text(verbatim: text).type(Type.body).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.sheetTitleGap) }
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
          Text(verbatim: text).type(Type.interface).foregroundStyle(Colors.textStrong)
        }
        .multilineTextAlignment(.leading)
      }
      .padding(Sizes.choiceCardPadding).frame(maxWidth: .infinity, alignment: .leading)
      .background(isChosen ? Colors.tintAccent : Colors.surface, in: shape)
      .overlay { shape.strokeBorder(isChosen ? look.colors.accentSign : look.colors.cardEdge) }
      .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .accessibilityElement(children: .ignore).accessibilityAddTraits(.isButton)
    .accessibilityLabel(Text(verbatim: title)).accessibilityHint(Text(verbatim: text))
    .accessibilityAddTraits(isChosen ? .isSelected : [])
  }
}
