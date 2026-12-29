import ScreenModels
import SwiftUI

// What the pages of signing in, of making an account and of Home share.

/// The two ways to prove at a new device who it is.
struct FactorChoice: View {
  /// Isolated.
  let instance: String
  @Binding var chosen: SecondFactor
  var passkeyPossible = true

  var body: some View {
    VStack(spacing: Sizes.fieldPadding) {
      ChoiceCard(title: Words.factorChooseApp(), text: Words.a3Step4ASixDigitCodeThat(), isChosen: chosen == .authenticatorApp) { chosen = .authenticatorApp }
      if passkeyPossible {
        ChoiceCard(title: Words.factorChoosePasskey(), text: Words.a3Step4FaceIdTouchIdOr(instance: instance), isChosen: chosen == .passkey) { chosen = .passkey }
      }
    }
  }
}

/// The connection was lost on the way. What was typed is still there.
struct Dropped: View {
  var isBusy = false
  /// Nil where a banner below this one has the button.
  let tryAgain: (() -> Void)?

  var body: some View { BannerView(kind: .warning, text: Words.signinErrorNetwork(), button: tryAgain.map { (Words.j1TryAgain(), $0) }, isBusy: isBusy) }
}

/// Whether an account was made is not known: the answer was lost. `asking`: the instance is asked again.
struct AccountUnknown: View {
  let instance: String
  /// Nil where there is nothing to press: while the instance is asked, or has to wait.
  let askAgain: (() -> Void)?

  static func words(_ instance: String) -> String { Words.a3AccountIsUnknown(instance: instance.isolated) }

  var body: some View { BannerView(kind: .warning, text: Self.words(instance), button: askAgain.map { (Words.j1TryAgain(), $0) }) }
}

/// How much of the history is here already. `isShort`: over a list, which can be used meanwhile.
struct RestoringCard: View {
  @Environment(\.look) private var look
  let progress: ScreenModels.Progress
  var isShort = false

  var body: some View {
    let isDone = progress.done >= progress.total, share = isDone ? 1 : max(Double(progress.done) / Double(progress.total), 0)
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusCard)
    VStack(alignment: .leading, spacing: isShort ? Sizes.rowGap : Sizes.fieldPadding) {
      let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: Sizes.rowGap))
      layout {
        title(isDone).type(isShort ? Type.interfaceLarge.semibold : Type.body.bold).foregroundStyle(Colors.text).frame(maxWidth: .infinity, alignment: .leading)
        Text(verbatim: Words.d5NOfTotal(n: progress.done, total: progress.total)).type(Type.interface).foregroundStyle(look.colors.textQuiet)
      }
      .accessibilityElement(children: .ignore)
      .accessibilityLabel(Text(ours: isDone ? Words.restoreDone() : Words.restoreTitle())).accessibilityValue(Text(ours: Words.d5NOfTotal(n: progress.done, total: progress.total)))
      GeometryReader { space in Capsule().fill(Colors.accent).frame(width: space.size.width * share) }
        .frame(height: Sizes.sliderTrack).background(Colors.controlEdge, in: Capsule())
        .frame(height: Sizes.touchTarget).contentShape(Rectangle()) // as high as a finger that explores the screen needs
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(said: Words.b1HistoryRestored())).accessibilityValue(Text(said: Words.voiceVolumeValue(n: Int((share * 100).rounded()))))
        .accessibilityHidden(isDone || !isShort) // the words above it say it
        .padding(.vertical, (Sizes.sliderTrack - Sizes.touchTarget) / 2)
      if !isShort && !isDone { Text(verbatim: Words.b3YouCanStartNowOlder()).type(Type.interfaceLarge).foregroundStyle(Colors.textStrong) }
    }
    .padding(.horizontal, isShort ? Sizes.fieldBelow : Sizes.cardPadding).padding(.vertical, isShort ? Sizes.fieldPadding : Sizes.cardPadding)
    .frame(maxWidth: .infinity, alignment: .leading)
    .background(Colors.surface, in: shape).overlay { shape.strokeBorder(look.colors.cardEdge) }
  }

  /// That it goes on is seen; that all is there is told.
  @ViewBuilder private func title(_ isDone: Bool) -> some View {
    if isDone { Text(verbatim: Words.restoreDone()).announced(Words.restoreDone()) } else { Text(verbatim: Words.restoreTitle()) }
  }
}
