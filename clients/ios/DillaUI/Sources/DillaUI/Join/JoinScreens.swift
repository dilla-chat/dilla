import ScreenModels
import SwiftUI

// The six steps from an invite to Home, and the sheet for someone who has an account.

private func place(_ instance: Host, _ handle: String) -> String { Words.a4InstanceName(instance: instance.shown.isolated, name: handle.isolated) }

/// A sentence that is there for whoever wants it.
private struct Hint: View {
  @Environment(\.look) private var look
  let text: String

  var body: some View { Text(verbatim: text).type(Type.interface).foregroundStyle(look.colors.textQuiet) }
}

// MARK: Step 1

/// Where the invite leads. Nothing is sent there before the person has seen it.
struct JoinScreen: View {
  @Environment(\.look) private var look
  let state: JoinState
  let send: (JoinAction) -> Void

  var body: some View {
    StepPage(
      place: state.leadsBack ? state.host?.shown.isolated ?? Words.a2Step1Instances() : nil, back: state.leadsBack ? { send(.back) } : nil, step: .join(1, withTerms: state.withTerms),
      title: Words.onboardingConnectTitle(), text: state.host != nil && wrong == nil ? Words.a3Step1YouOpenedAnInviteCheck() : Words.onboardingConnectBody()
    ) {
      if state.keyIsVoid { KeyIsVoid() }
      LabelledField(label: Words.onboardingConnectInvite(), text: state.invite.text, kind: .invite, placeholder: Words.a1StartHttps(), problem: wrong, isOff: state.busy, submit: { send(.connect) }) { send(.edit(Secret($0))) }
        .padding(.top, Sizes.formFieldTop)
      if let host = state.host, !state.known, wrong == nil, state.problem != .noNewAccounts { connect(to: host).padding(.top, Sizes.formTitleTop) }
      if state.problem == .noNewAccounts { BannerView(kind: .warning, text: Words.onboardingClosedTitle(instance: (state.host?.shown ?? "").isolated), detail: Words.a3AskThePersonWhoInvited()).padding(.top, Sizes.formTitleTop) }
      if state.problem == .failed { Dropped(isBusy: state.busy) { send(.connect) }.padding(.top, Sizes.formTitleTop) }
    } foot: {
      if state.problem == .noNewAccounts || state.problem == .accountMayExist {
        WideButton(title: Words.a3Step1AlreadyHaveAnAccountSign(), kind: .secondary, off: state.busy) { send(.signIn) }
        TextButton(title: Words.a3UseAnotherInstance(), quiet: true) { send(.useAnotherInstance) }.padding(.top, Sizes.buttonBelow)
      } else {
        WideButton(title: Words.permConnect(), arrow: !state.busy, busy: state.busy, off: state.host == nil || state.problem != nil) { send(.connect) }
        TextButton(title: Words.a3Step1AlreadyHaveAnAccountSign()) { send(.signIn) }.disabled(state.busy).padding(.top, Sizes.buttonBelow)
      }
    }
  }

  private var wrong: String? {
    switch state.problem {
    case .notAnInvite: Words.a1CouldNotJoinPasteA()
    case .expired: Words.onboardingErrorInviteInvalid()
    case .accountMayExist: state.host.map { AccountUnknown.words($0.shown, isMade: state.accountIsMade) }
    case .noNewAccounts, .failed, nil: nil
    }
  }

  private func connect(to host: Host) -> some View {
    Card {
      VStack(alignment: .leading, spacing: 0) {
        Capitals(text: Words.a3Step1NewInstance()).foregroundStyle(look.colors.textQuiet)
        Text(ours: Words.a3Step1ConnectToInstance(instance: host.shown.isolated)).type(Type.row.bold).foregroundStyle(Colors.text).padding(.top, Sizes.fieldLabelGap)
        Text(verbatim: Words.a3Step1OnlyContinueIfYouRecognize()).type(Type.interfaceLarge).foregroundStyle(Colors.textStrong).padding(.top, Sizes.fieldErrorGap)
      }
    }
  }
}

/// The recovery key that the person saved is over, for certain.
private struct KeyIsVoid: View {
  var body: some View { BannerView(kind: .warning, text: Words.a3NoAccountWasMade()).padding(.top, Sizes.formTitleTop) }
}

// MARK: Step 2

/// Name and password, and before them the terms where this build has any.
struct AccountScreen: View {
  /// Which field was called for its problem, and how often.
  @State private var calls = (name: 0, password: 0)
  @State private var isAsked = false
  let state: AccountState
  let send: (AccountAction) -> Void

  var body: some View {
    if let terms = state.terms, !terms.done { agree(to: terms) } else { account }
  }

  private var account: some View {
    StepPage(place: state.instance.shown.isolated, back: { send(.back) }, step: .join(2, withTerms: state.terms != nil), title: Words.onboardingIdentityTitle(), text: Words.a3Step2PickAUsernameAndA()) {
      if state.keyIsVoid { KeyIsVoid() }
      LabelledField(label: Words.onboardingIdentityUsername(), text: state.name, kind: .username, problem: nameProblem, isOff: state.busy, called: calls.name, turn: .first) { send(.editName($0)) }
        .padding(.top, Sizes.formFieldTop)
      LabelledField(
        label: Words.onboardingIdentityPassword(), text: state.password.text, kind: .newPassword,
        problem: state.passwordTooShort ? Words.onboardingErrorPasswordShort() : nil, isOff: state.busy, called: calls.password, turn: .after, submit: { if !isOff { create() } }
      ) { send(.editPassword(Secret($0))) }
      .padding(.top, Sizes.formTitleTop)
      if !state.passwordTooShort { Hint(text: Words.a3Step2AtLeast12CharactersYour()).padding(.top, Sizes.fieldLabelGap) }
      if let failure = state.failure { NotMade(failure: failure, instance: state.instance, busy: state.busy, tryAgain: create).padding(.top, Sizes.formTitleTop) }
    } foot: {
      WideButton(title: state.busy ? Words.onboardingKeysPreparing() : Words.onboardingIdentitySubmit(), arrow: !state.busy, busy: state.busy, saysBusy: true, off: isOff, action: create)
      // While something is wrong, the page is about that alone.
      if !isWrong && state.failure == nil { TextButton(title: Words.a3Step1AlreadyHaveAnAccountSign()) { send(.signIn) }.disabled(state.busy).padding(.top, Sizes.buttonBelow) }
    }
    .onChange(of: isWrong) {
      guard isWrong, isAsked else { return }
      isAsked = false
      if state.nameProblem != nil { calls.name += 1 } else { calls.password += 1 }
    }
  }

  private func create() {
    isAsked = true
    send(.create)
  }

  private var isWrong: Bool { state.nameProblem != nil || state.passwordTooShort }
  private var isOff: Bool { !state.isFilled || !state.failure.leavesTheButton }
  private var nameProblem: String? {
    switch state.nameProblem {
    case .taken: Words.onboardingErrorUsernameTaken()
    case .againstTheRule: Words.onboardingErrorUsernameRule()
    case nil: nil
    }
  }

  private func agree(to terms: Terms) -> some View {
    StepPage(place: state.instance.shown.isolated, back: { send(.back) }, step: .join(2, withTerms: true, isTerms: true), title: Words.a3TermsStoreAgreeToTheTerms(), text: Words.a3TermsYouAgreeToThemOnce()) {
      VStack(spacing: Sizes.rowGap) {
        ToRead(title: Words.a3TermsDillasTerms(), about: Words.a3TermsForTheApp()) { send(.readAppTerms) }
        ToRead(title: Words.a3TermsRulesOfInstance(instance: state.instance.shown.isolated), about: Words.a3TermsSetByThePeopleWho()) { send(.readInstanceRules) }
      }
      .padding(.top, Sizes.formFieldTop)
    } foot: {
      Kept(text: Words.a3TermsIAgreeToBoth(), isKept: terms.ticked, isOff: state.busy) { send(.tickTerms(!terms.ticked)) }
      WideButton(title: Words.a5Continue(), arrow: !state.busy, busy: state.busy, off: !terms.ticked) { send(.agree) }
    }
  }
}

/// A text that opens on a page of its own.
private struct ToRead: View {
  @Environment(\.look) private var look
  let title: String
  let about: String
  let read: () -> Void

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusCard)
    let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(spacing: Sizes.rowGap))
    layout {
      VStack(alignment: .leading, spacing: 0) {
        Text(ours: title).type(Type.body.semibold).foregroundStyle(Colors.text)
        Hint(text: about)
      }
      .frame(maxWidth: .infinity, alignment: .leading).accessibilityElement(children: .combine)
      Button(action: read) {
        Text(verbatim: "\(Words.a3TermsRead()) ›").type(Type.interfaceLarge.semibold).foregroundStyle(look.colors.accentSign).fixedSize()
          .frame(minWidth: Sizes.touchTarget, minHeight: Sizes.touchTarget, alignment: look.isLarge ? .leading : .trailing).contentShape(Rectangle())
      }
      .buttonStyle(.plain).accessibilityLabel(Text(said: "\(Words.a3TermsRead()), \(title.plain)"))
    }
    .padding(.horizontal, Sizes.fieldBelow).padding(.vertical, Sizes.settingsRowPadding).frame(minHeight: Sizes.settingsRowTwoLines)
    .background(Colors.surface, in: shape).overlay { shape.strokeBorder(look.colors.cardEdge) }
  }
}

/// Why the last try came to nothing.
struct NotMade: View {
  let failure: AccountFailure
  let instance: Host
  var busy = false
  /// Then nobody knows that no account was made.
  var mayExist = false
  /// Nil where a banner below this one has the button.
  let tryAgain: (() -> Void)?

  var body: some View {
    switch failure {
    case .connectionDropped: Dropped(isBusy: busy, tryAgain: tryAgain)
    case .tooManyTries(let seconds): BannerView(kind: .warning, text: seconds.map { Words.onboardingErrorRateLimited(seconds: $0) } ?? Words.onboardingErrorRateLimitedNoWait(), isCountdown: seconds != nil)
    case .detailsRefused: BannerView(kind: .error, text: Words.onboardingErrorDetailsRefused(instance: instance.shown.isolated))
    case .otherInstance: BannerView(kind: .error, text: mayExist ? Words.a3OtherInstanceForget() : Words.onboardingErrorOtherInstance())
    case .failed(let code): BannerView(kind: .error, text: didNotWork(code) { mayExist ? Words.settingsErrorOther(code: $0) : Words.onboardingErrorOther(code: $0) })
    }
  }
}

/// What a person says that they have done, before the way on.
private struct Kept: View {
  let text: String
  let isKept: Bool
  var isOff = false
  let toggle: () -> Void

  var body: some View { TickRow(title: text, isTicked: isKept, isInForm: true, isOff: isOff, toggle: toggle).padding(.bottom, Sizes.fieldPadding) }
}

// MARK: Step 3

/// No way leads back: this is the one time that the key is shown. The account is made with the way on, and not before.
struct RecoveryKeyScreen: View {
  let state: RecoveryKeyState
  let send: (RecoveryKeyAction) -> Void

  var body: some View {
    page.withSheet(isOpen: state.forget != nil, onClose: { if state.forget.isOpen { send(.keepSignUp) } }) {
      if let forget = state.forget { ForgetSignUp(instance: state.instance, forget: forget, isMade: state.held == .unfinished, keep: { send(.keepSignUp) }, forgetIt: { send(.forgetSignUp) }) }
    }
  }

  private var page: some View {
    let isMade = state.busy && !state.mayExist && state.failure == nil, tryAgain = { send(.continue) }
    return StepPage(place: place(state.instance, state.handle), step: .join(3, withTerms: state.withTerms), title: Words.onboardingKeysTitle(), text: Words.onboardingKeysBody()) {
      KeyCard(groups: state.groups).padding(.top, Sizes.formButtonTop)
      Beside(first: Words.a3Step3SaveToFiles(), second: Words.onboardingKeysPrint(), doFirst: { send(.saveToFiles) }, doSecond: { send(.print) }).padding(.top, Sizes.fieldPadding)
      Hint(text: Words.a3Step3DillaNeverKeepsThisKey()).padding(.top, Sizes.fieldPadding)
      if let failure = state.failure { NotMade(failure: failure, instance: state.instance, mayExist: state.mayExist, tryAgain: state.mayExist || state.busy ? nil : tryAgain).padding(.top, Sizes.formTitleTop) }
      // Said until the instance has answered, whatever went wrong since. Then the way on is in its banner, and the way out below it.
      if state.mayExist {
        if let refusal = state.refusal, state.failure == nil { BannerView(kind: .error, text: words(refusal)).padding(.top, Sizes.formTitleTop) }
        AccountUnknown(instance: state.instance.shown, askAgain: state.offersToTryAgain ? tryAgain : nil, isMade: state.held == .unfinished).padding(.top, Sizes.formTitleTop)
        TextButton(title: Words.bootRevokedAction(), quiet: true) { send(.forgetDevice) }.frame(maxWidth: .infinity)
      } else if state.failure != nil {
        // No account has these keys, so they go without a question.
        TextButton(title: Words.onboardingStartOverConfirm(), quiet: true) { send(.startOver) }.disabled(state.busy).frame(maxWidth: .infinity)
      }
    } foot: {
      Kept(text: Words.onboardingKeysAcknowledge(), isKept: state.saved, isOff: state.isAsked) { send(.tick(!state.saved)) }
      WideButton(title: isMade ? Words.onboardingKeysSubmitting() : Words.a3Step3ISavedIt(), arrow: !state.busy, busy: state.busy, saysBusy: isMade, off: !state.saved || state.mayExist || !state.failure.leavesTheButton) { send(.continue) }
    }
    .secret()
  }

  /// Not in the words of the pages before, which say what to do in a field that is not here.
  private func words(_ refusal: Refusal) -> String {
    let instance = state.instance.shown.isolated
    return switch refusal {
    case .nameTaken: Words.a3NameIsTaken(name: state.handle.isolated, instance: instance)
    case .detailsRefused: Words.a3DetailsNotAccepted(instance: instance)
    case .inviteInvalid: Words.joinErrorInvalid()
    case .noNewAccounts: Words.onboardingClosedTitle(instance: instance)
    }
  }
}

/// The key, four groups in a row. Each group is a stop of its own. One before them reads all of them out in one go: it lies under them
/// and not around them, as a reader takes what stands in a button for a part of it.
private struct KeyCard: View {
  @Environment(\.look) private var look
  @Environment(\.announce) private var announce
  @Environment(\.isReadOut) private var isReadOut
  @Environment(\.accessibilityVoiceOverEnabled) private var isVoiceOverOn
  let groups: [Secret]

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Sizes.radiusCard), columns = 4
    ZStack {
      if isReadOut ?? isVoiceOverOn {
        Button { announce(groups.map { $0.text.map(String.init).joined(separator: " ") }.joined(separator: ". "), .usual) } label: { Color.clear.contentShape(Rectangle()) }
          .buttonStyle(.plain).accessibilityLabel(Text(said: Words.readAloudRecoveryKey())).accessibilitySortPriority(1)
      }
      // Not a lazy grid: a key may hold a group twice.
      Grid(horizontalSpacing: 0, verticalSpacing: Sizes.keyLineGap) {
        ForEach(Array(stride(from: 0, to: groups.count, by: columns)), id: \.self) { first in
          GridRow {
            ForEach(first..<min(first + columns, groups.count), id: \.self) { at in
              Text(verbatim: groups[at].text).type(Type.key).foregroundStyle(Colors.text).lineLimit(1).fixedSize().frame(maxWidth: .infinity)
                .accessibilityLabel(Text(said: groups[at].text).speechSpellsOutCharacters())
            }
          }
        }
      }
      .padding(.horizontal, Sizes.keyPaddingHorizontal).padding(.vertical, Sizes.keyPaddingVertical).allowsHitTesting(false)
    }
    .fixedSize(horizontal: false, vertical: true)
    .background(Colors.surface, in: shape).overlay { shape.strokeBorder(look.colors.cardEdge) }
    .accessibilityElement(children: .contain)
  }
}

/// Two ways to keep what is shown. With large text they stand under each other.
private struct Beside: View {
  @Environment(\.look) private var look
  let first: String
  let second: String
  let doFirst: () -> Void
  let doSecond: () -> Void

  var body: some View {
    let layout = look.isLarge ? AnyLayout(VStackLayout(spacing: Sizes.buttonGap)) : AnyLayout(HStackLayout(spacing: Sizes.buttonGap))
    layout {
      WideButton(title: first, kind: .secondary, isLight: true, action: doFirst)
      WideButton(title: second, kind: .secondary, isLight: true, action: doSecond)
    }
  }
}

// MARK: Step 4

/// From here on the account is there, and nothing leads back to before it.
struct FactorScreen: View {
  @State private var chosen = SecondFactor.authenticatorApp
  let state: FactorState
  let send: (FactorAction) -> Void

  var body: some View {
    page.withSheet(isOpen: state.forget != nil, onClose: { if state.forget.isOpen { send(.keepSignUp) } }) {
      if let forget = state.forget { ForgetSignUp(instance: state.instance, forget: forget, isMade: true, keep: { send(.keepSignUp) }, forgetIt: { send(.forgetSignUp) }) }
    }
  }

  private var page: some View {
    StepPage(place: place(state.instance, state.handle), step: .join(4, withTerms: state.withTerms), title: Words.factorChooseTitle(), text: Words.a3Step4RequiredForSigningInOn()) {
      FactorChoice(passkey: Words.a3Step4FaceIdTouchIdOr(instance: state.instance.shown.isolated), chosen: $chosen, passkeyPossible: state.passkeyPossible).padding(.top, Sizes.formFieldTop)
    } foot: {
      WideButton(title: Words.a5Continue(), arrow: !state.busy, busy: state.busy) { send(.continue(state.passkeyPossible ? chosen : .authenticatorApp)) }
      TextButton(title: Words.bootRevokedAction()) { send(.forgetDevice) }.disabled(state.busy).padding(.top, Sizes.buttonBelow)
    }
  }
}

// MARK: Step 5

/// The setup key for the authenticator, and the first code that it shows.
struct AuthenticatorScreen: View {
  let state: AuthenticatorState
  let send: (AuthenticatorAction) -> Void

  var body: some View {
    let isDropped = state.problem == .connectionDropped
    StepPage(
      place: place(state.instance, state.handle), back: { send(.back) }, isBackOff: state.busy, step: .join(5, withTerms: state.withTerms), title: Words.signinTotpTitle(),
      text: isDropped ? Words.signinTotpBody() : Words.a3Step5AddDillaToYourAuthenticator()
    ) {
      // With the digits typed the key is in the app already, and the page is about the connection.
      if !isDropped {
        if state.replacesEarlier { BannerView(kind: .warning, text: Words.a3EarlierEntryIsOver(name: state.handle.isolated, instance: state.instance.name.isolated)).padding(.top, Sizes.formTitleTop) }
        SetupKey(key: state.setupGroups, isOff: state.busy, open: { send(.openApp) }, copy: { send(.copySetupKey) }).padding(.top, Sizes.formButtonTop)
        Hint(text: Words.a3Step5SixDigitsTheAppShows()).padding(.top, Sizes.formFieldTop)
      }
      CodeField(label: Words.a2Step2SixDigitCode(), digits: state.digits.text, length: CodeState.length, isWrong: state.problem == .wrong, isOff: state.busy, clean: CodeState.digits) { send(.edit(Secret($0))) }
        .padding(.top, isDropped ? Sizes.formFieldTop : Sizes.rowGap)
      if state.problem == .wrong { ProblemLine(text: Words.a2CodeStepThatCodeDidNotWork()).padding(.top, Sizes.fieldErrorGap) }
      if isDropped { Dropped(isBusy: state.busy) { send(.verify) }.padding(.top, Sizes.formTitleTop) }
      Hint(text: isDropped ? Words.a3NothingIsLostYourName() : Words.a3Step5ThisStepWaitsForYou()).padding(.top, Sizes.pickRowGap)
    } foot: {
      WideButton(title: Words.signinTotpSubmit(), arrow: !state.busy, busy: state.busy, off: isDropped || state.digits.text.count < CodeState.length) { send(.verify) }
    }
    .secret()
  }
}

private struct SetupKey: View {
  @Environment(\.look) private var look
  let key: String
  let isOff: Bool
  let open: () -> Void
  let copy: () -> Void

  var body: some View {
    Card {
      VStack(alignment: .leading, spacing: 0) {
        WideButton(title: Words.a3Step5OpenAuthenticatorApp(), kind: .aside, isLight: true, off: isOff, action: open)
        Hint(text: Words.a3Step5OrAddItByHand()).padding(.top, Sizes.cardPadding)
        let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: Sizes.buttonGap)) : AnyLayout(HStackLayout(spacing: Sizes.pickRowGap))
        layout {
          SpelledOut(text: key)
          SmallButton(title: Words.factorCodesCopy(), action: copy).disabled(isOff)
        }
        .padding(.top, Sizes.fieldErrorGap)
      }
    }
  }
}

/// A key or a code, which a reader says sign by sign: "0123" is no number.
private struct SpelledOut: View {
  let text: String

  var body: some View {
    Text(verbatim: text).type(Type.body.semibold).foregroundStyle(Colors.text).frame(maxWidth: .infinity, alignment: .leading)
      .accessibilityLabel(Text(said: text).speechSpellsOutCharacters())
  }
}

// MARK: Step 6

/// The backup codes, shown once.
struct BackupCodesScreen: View {
  let state: BackupCodesState
  let send: (BackupCodesAction) -> Void

  var body: some View {
    StepPage(place: place(state.instance, state.handle), step: .join(6, withTerms: state.withTerms), title: Words.onboardingDoneTitle(), text: Words.onboardingDoneBody()) {
      if state.replacesEarlier { BannerView(kind: .warning, text: Words.a3EarlierCodesAreOver()).padding(.top, Sizes.formTitleTop) }
      Text(verbatim: Words.a3Step6EachBackupCodeSignsYou()).type(Type.interfaceLarge).foregroundStyle(Colors.textStrong).padding(.top, Sizes.formButtonTop)
      Card { VStack(alignment: .leading, spacing: Sizes.textGapSmall) { ForEach(state.codes.indices, id: \.self) { SpelledOut(text: state.codes[$0].text) } } }.padding(.top, Sizes.pickRowGap)
      Beside(first: Words.a3Step3SaveToFiles(), second: Words.factorCodesCopy(), doFirst: { send(.saveToFiles) }, doSecond: { send(.copy) }).padding(.top, Sizes.fieldPadding)
    } foot: {
      Kept(text: Words.onboardingDoneCodesAck(), isKept: state.saved) { send(.tick(!state.saved)) }
      WideButton(title: Words.onboardingDoneNext(), arrow: true, off: !state.saved) { send(.openDilla) }
    }
    .secret()
  }
}

// MARK: With an account

/// Over the page on which the invite was opened.
struct JoinServerSheet: View {
  @Environment(\.look) private var look
  let state: JoinServerState
  let send: (JoinServerAction) -> Void

  var body: some View {
    let isSignedOut = state.problem == .signedOut
    BottomSheet(size: .small, title: Words.joinTitle(), mayGrow: true, onClose: { send(.cancel) }) {
      VStack(alignment: .leading, spacing: 0) {
        // The keyboard's Go does what the button does, also where that is to try again after a lost connection.
        LabelledField(label: Words.joinInviteHint(), text: state.invite.text, kind: .invite, problem: wrong, isOff: state.busy, submit: { send(isSignedOut ? .signIn : .join) }) { send(.edit(Secret($0))) }
        whoJoins(isSignedOut)
          .type(Type.interface).foregroundStyle(Colors.textStrong).frame(maxWidth: .infinity, alignment: .leading)
          .padding(.horizontal, Sizes.fieldPadding).padding(.vertical, Sizes.rowGap)
          .overlay { RoundedRectangle(cornerRadius: Sizes.radiusButton).strokeBorder(look.colors.cardEdge) }
          .padding(.top, Sizes.pickRowGap).padding(.bottom, Sizes.cardPadding)
        if isSignedOut {
          WideButton(title: Words.c4SignIn(), busy: state.busy) { send(.signIn) }
        } else {
          WideButton(title: state.busy ? Words.joinJoining() : Words.joinSubmit(), busy: state.busy, saysBusy: true, off: !state.takes(.join)) { send(.join) }
        }
        TextButton(title: Words.adminCancel(), quiet: true) { send(.cancel) }.frame(maxWidth: .infinity).padding(.top, Sizes.rowPreviewGap)
      }
      .padding(.horizontal, Sizes.sheetRowPadding).padding(.top, Sizes.fieldPadding)
    }
  }

  @ViewBuilder private func whoJoins(_ isSignedOut: Bool) -> some View {
    let instance = state.instance.shown.isolated
    if isSignedOut {
      let words = Words.cSignInToInstanceTo(instance: instance)
      Text(ours: words).announced(words)
    } else {
      Text(ours: Words.c4YouJoinAsNameOn(name: state.handle.isolated, instance: instance))
    }
  }

  private var wrong: String? {
    switch state.problem {
    case .expired: Words.joinErrorInvalid()
    case .notAnInvite: Words.joinErrorMalformed()
    case .notForAServer: Words.joinErrorNotCommunity()
    case .notAccepted: Words.joinErrorForbidden()
    case .failed(let code): didNotWork(code) { Words.joinErrorOther(code: $0) }
    case .signedOut, nil: nil
    }
  }
}
