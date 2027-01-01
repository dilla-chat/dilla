import ScreenModels
import SwiftUI

// What the pages of signing in, of making an account and of Home share.

/// The two ways to prove at a new device who it is.
struct FactorChoice: View {
  /// What the page says of a passkey.
  let passkey: String
  @Binding var chosen: SecondFactor
  var passkeyPossible = true

  var body: some View {
    VStack(spacing: Sizes.fieldPadding) {
      ChoiceCard(title: Words.factorChooseApp(), text: Words.a3Step4ASixDigitCodeThat(), isChosen: chosen == .authenticatorApp) { chosen = .authenticatorApp }
      if passkeyPossible {
        ChoiceCard(title: Words.factorChoosePasskey(), text: passkey, isChosen: chosen == .passkey) { chosen = .passkey }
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

/// Whether an account was made is not known, as the answer was lost; or with `isMade` it was, and is not finished.
struct AccountUnknown: View {
  let instance: String
  /// Nil where there is nothing to press: while the instance is asked, or has to wait.
  let askAgain: (() -> Void)?
  var isMade = false

  static func words(_ instance: String, isMade: Bool = false) -> String { isMade ? Words.a3AccountIsNotFinished() : Words.a3AccountIsUnknown(instance: instance.isolated) }

  var body: some View { BannerView(kind: .warning, text: Self.words(instance, isMade: isMade), button: askAgain.map { (Words.j1TryAgain(), $0) }) }
}

/// Whether to forget a sign-up. The account may exist, and with `isMade` it does, and then it is lost with this. So Keep is the main
/// answer, and nothing here says that there is no account. The recovery key is not named, as it opens nothing yet: its backup goes to the
/// instance only after the second factor.
struct ForgetSignUp: View {
  let instance: Host
  let forget: Forget
  var isMade = false
  let keep: () -> Void
  let forgetIt: () -> Void

  var body: some View {
    let runs = forget == .running
    Question(
      title: Words.a3ForgetSignUp(), text: isMade ? Words.a3ForgetMadeSignUpText() : Words.a3ForgetSignUpText(), main: SheetAction(title: Words.a3Keep(), action: keep),
      other: SheetAction(title: runs ? Words.factorSettingsRemoveBusy() : forget == .asked ? Words.bootRevokedConfirmAction() : Words.j1TryAgain(), isDanger: true, action: forgetIt),
      wrong: wrong, busy: runs ? .other : nil, onCancel: keep)
  }

  private var wrong: String? {
    switch forget {
    case .asked, .running: nil
    case .connectionDropped: Words.signinErrorNetwork()
    case .keyKept: Words.c3KeyWasNotDeleted(host: instance.shown.isolated)
    case .failed(let code): didNotWork(code) { Words.settingsErrorOther(code: $0) }
    }
  }
}

/// That something failed, with its code in `words`. One that is not our own is a text of somebody else, and is not shown:
/// `unknown` stands there then.
func didNotWork(_ code: String, unknown: String = Words.privateResultFailed(), _ words: (String) -> String) -> String { OwnCodes.own(code).map(words) ?? unknown }

/// How much of the history is here already. `isShort`: over a list, which can be used meanwhile.
struct RestoringCard: View {
  @Environment(\.look) private var look
  let progress: ScreenModels.Progress
  var isShort = false

  var body: some View {
    let isJoining = progress.joining > 0
    let isDone = !isJoining && progress.done >= progress.total
    let share = isDone || isJoining ? 1 : max(Double(progress.done) / Double(progress.total), 0)
    let counted = isJoining ? Words.a4RestoreNConversationsToGo(n: progress.joining) : Words.d5NOfTotal(n: progress.done, total: progress.total)
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusCard)
    VStack(alignment: .leading, spacing: isShort ? Sizes.rowGap : Sizes.fieldPadding) {
      let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: Sizes.rowGap))
      layout {
        title(isDone).type(isShort ? Type.interfaceLarge.semibold : Type.body.bold).foregroundStyle(Colors.text).frame(maxWidth: .infinity, alignment: .leading)
        Text(verbatim: counted).type(Type.interface).foregroundStyle(look.colors.textQuiet)
      }
      .accessibilityElement(children: .ignore)
      .accessibilityLabel(Text(ours: isDone ? Words.restoreDone() : Words.restoreTitle())).accessibilityValue(Text(ours: counted))
      GeometryReader { space in Capsule().fill(Colors.accent).frame(width: space.size.width * share) }
        .frame(height: Sizes.sliderTrack).background(Colors.controlEdge, in: Capsule())
        .frame(height: Sizes.touchTarget).contentShape(Rectangle()) // as high as a finger that explores the screen needs
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(said: Words.b1HistoryRestored())).accessibilityValue(Text(said: Words.voiceVolumeValue(n: Int((share * 100).rounded()))))
        .accessibilityHidden(isDone || isJoining || !isShort) // the words above it say it; while joining the bar is full and says nothing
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
