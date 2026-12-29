import ScreenModels
import SwiftUI

/// The first start: which instance?
struct StartScreen: View {
  @Environment(\.look) private var look
  let state: StartState
  let send: (StartAction) -> Void

  var body: some View {
    let doubt: (instance: Host, forget: Forget?, isMade: Bool)? = if case .unknown(let instance, _, let forget, let isMade, _) = state.unfinished { (instance, forget, isMade) } else { nil }
    page.withSheet(isOpen: doubt?.forget != nil, onClose: { if doubt?.forget.isOpen == true { send(.keepSignUp) } }) {
      if let doubt, let forget = doubt.forget { ForgetSignUp(instance: doubt.instance, forget: forget, isMade: doubt.isMade, keep: { send(.keepSignUp) }, forgetIt: { send(.forgetSignUp) }) }
    }
  }

  /// While something is checked or wrong, the page is about that alone.
  private var isAtRest: Bool { !state.checking && state.problem == nil }

  private var page: some View {
    FormScreen(title: Words.a1StartYourPeople()) {
      BrandHeader()
      VStack(alignment: .leading, spacing: 0) {
        Text(verbatim: Words.a1StartYourPeople()).type(Type.welcome)
        HStack(alignment: .center, spacing: Sizes.fieldGap) {
          Text(verbatim: Words.a1StartYourInstance()).type(Type.welcome)
          if !look.isLarge && isAtRest { Caret() } // no room beside the largest text
        }
      }
      .foregroundStyle(Colors.text).padding(.top, Sizes.startTitleTop)
      .accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
      switch state.unfinished {
      case .noAccount: BannerView(kind: .warning, text: Words.a3NoAccountStartOver()).padding(.top, Sizes.fieldBelow)
      case .unknown(let instance, let asking, _, let isMade, let failure):
        if let failure { NotMade(failure: failure, instance: instance, mayExist: true, tryAgain: nil).padding(.top, Sizes.fieldBelow) }
        AccountUnknown(instance: instance.shown, askAgain: asking || failure?.isWait == true ? nil : { send(.askAgain) }, isMade: isMade).padding(.top, Sizes.fieldBelow)
        // Off while an address is checked: the answer would come to a page that is gone.
        TextButton(title: Words.bootRevokedAction(), quiet: true) { send(.forgetDevice) }.disabled(state.checking).frame(maxWidth: .infinity)
      case nil: EmptyView()
      }
      if isAtRest { Text(verbatim: Words.a1StartConnectToTheDillaAddress()).type(Type.body).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.fieldBelow) }

      LabelledField(
        label: Words.onboardingConnectInvite(), text: state.invite.text, kind: .invite, placeholder: Words.a1StartHttps(),
        problem: inviteProblem, isOff: state.checking,
        helper: (Words.a1StartPaste(), { send(.pasteInvite) }), submit: { send(.connect) }
      ) { send(.editInvite(Secret($0))) }
      .padding(.top, Sizes.formFieldTop)
      if isAtRest { Text(verbatim: Words.a1StartTheQuickestWayInTap()).type(Type.interface).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.fieldLabelGap) }

      GroupLabel(text: Words.keyboardOr(), centered: true).padding(.vertical, Sizes.groupLabelPaddingTop)
      LabelledField(
        label: Words.a1StartInstanceAddress(), text: state.address, kind: .address,
        problem: state.problem == .couldNotConnect ? Words.a1CouldNotConnectEnterA() : nil, isOff: state.checking, submit: { send(.connect) }
      ) { send(.editAddress($0)) }
    } foot: {
      VStack(alignment: .leading, spacing: 0) {
        if isAtRest || !state.instances.isEmpty { GroupLabel(text: Words.a1StartYourInstances()) }
        if isAtRest && state.instances.isEmpty {
          Text(verbatim: Words.a1StartAnInstanceYouConnectTo()).type(Type.interface).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.fieldLabelGap)
        }
        ForEach(state.instances.eachOnce()) { instance in
          Button { send(.open(instanceId: instance.id)) } label: {
            VStack(alignment: .leading, spacing: 0) {
              Text(verbatim: instance.host).type(Type.row).foregroundStyle(Colors.text)
              Text(ours: "@\(instance.handle)".isolated).type(Type.interface).foregroundStyle(look.colors.textQuiet)
            }
            .multilineTextAlignment(.leading).frame(maxWidth: .infinity, minHeight: Sizes.settingsRowTwoLines, alignment: .leading)
          }
          .buttonStyle(RowStyle()).disabled(state.checking)
        }
        WideButton(title: state.checking ? Words.a1CheckingHost(host: (state.checkedHost ?? state.address).isolated) : Words.permConnect(), arrow: !state.checking, busy: state.checking, saysBusy: true, off: state.isRefused) { send(.connect) }
          .padding(.top, Sizes.groupLabelPaddingTop)
      }
    }
  }

  private var inviteProblem: String? {
    if state.isRefused, let host = state.inviteHost {
      let isMade = if case .unknown(_, _, _, let isMade, _) = state.unfinished { isMade } else { false }
      return AccountUnknown.words(host.shown, isMade: isMade)
    }
    return state.problem == .badInvite ? Words.a1CouldNotJoinPasteA() : nil
  }
}

/// Blinks after the welcome, as in a terminal.
struct Caret: View {
  @Environment(\.look) private var look
  /// Beside the app's name it is half as large.
  var isSmall = false
  @State private var start = Date.now // it begins with the caret shown

  var body: some View {
    let turn = Motion.caretBlink.seconds(look)
    TimelineView(.periodic(from: start, by: turn > 0 ? turn / 2 : .greatestFiniteMagnitude)) { time in
      let isShown = turn == 0 || time.date.timeIntervalSince(start).truncatingRemainder(dividingBy: turn) < turn / 2
      let part = isSmall ? 0.5 : 1
      Colors.brand.opacity(isShown ? 1 : 0).frame(width: Sizes.startCaretWidth * part, height: Sizes.startCaretHeight * part)
    }
    .accessibilityHidden(true)
  }
}

/// Name and password, a passkey, and what may stand in the way of both.
struct SignInScreen: View {
  @Environment(\.look) private var look
  @State private var factor = SecondFactor.authenticatorApp
  let state: SignInState
  let send: (SignInAction) -> Void

  var body: some View {
    switch state.problem {
    case .noSecondFactor: secondFactor
    case .noRecoveryData: noRecoveryData
    case .passkeyClosed, .passkeyUnknown, .passkeyOfAnotherAccount: passkeyFailed
    default: if state.atProvider || state.passkey == .waiting { pageIsOpen } else { password }
    }
  }

  private var instance: String { state.instance.isolated }

  private var password: some View {
    StepPage(place: Words.a2Step1Instances(), back: { send(.back) }, step: .signIn(1), title: state.title, text: Words.signinLoginBody()) {
      LabelledField(label: Words.onboardingIdentityUsername(), text: state.name, kind: .username, isOff: state.busy) { send(.editName($0)) }
        .padding(.top, Sizes.formFieldTop)
      LabelledField(
        label: Words.onboardingIdentityPassword(), text: state.password.text, kind: .password,
        problem: state.problem == .wrongPassword ? Words.signinErrorLoginFailed() : nil, isOff: state.busy, submit: { send(.signIn) }
      ) { send(.editPassword(Secret($0))) }
      .padding(.top, Sizes.fieldBelow)
      switch state.problem {
      case .tooManyTries(let seconds): BannerView(kind: .warning, text: Words.signinErrorTooMany(seconds: seconds), isCountdown: true).padding(.top, Sizes.formTitleTop)
      case .connectionDropped: BannerView(kind: .warning, text: Words.signinErrorNetwork(), button: (Words.j1TryAgain(), { send(.signIn) }), isBusy: state.busy).padding(.top, Sizes.formTitleTop)
      case .accountMayExist: AccountUnknown(instance: state.instance, askAgain: nil, isMade: state.accountIsMade).padding(.top, Sizes.formTitleTop)
      default: EmptyView()
      }
      Group {
        if case .tooManyTries(let seconds) = state.problem {
          WideButton(title: Words.a2ContinueInSecondsS(seconds: seconds), off: true) {}
        } else {
          WideButton(title: Words.a5Continue(), arrow: !state.busy, busy: state.busy) { send(.signIn) }
        }
      }
      .padding(.top, Sizes.formButtonTop)

      if isOpen { otherWays }
    } foot: {
      if state.problem == nil && !state.accountMayExist { TextButton(title: Words.a2Step1HaveAnInviteCreateAn()) { send(.createAccount) }.disabled(state.busy) }
    }
  }

  /// While something is wrong with this way, the page is about that alone. An account that may exist is nothing wrong with it.
  private var isOpen: Bool { state.problem == nil || state.problem == .accountMayExist }

  @ViewBuilder private var otherWays: some View {
    GroupLabel(text: Words.a2Step1OtherWays()).padding(.top, Sizes.formFieldTop).padding(.bottom, Sizes.fieldBelow)
    if state.passkey == .notPossibleHere {
      Text(verbatim: Words.aPasskeysCantBeUsedWith()).type(Type.interface).foregroundStyle(look.colors.textQuiet).padding(.bottom, Sizes.buttonGap)
    } else {
      WideButton(title: Words.factorSigninUsePasskey(), kind: .secondary, off: state.busy) { send(.usePasskey) }.padding(.bottom, Sizes.buttonGap)
    }
    WideButton(title: Words.factorSigninOidcSubmit(), kind: .secondary, isLight: true, off: state.busy) { send(.useIdentityProvider) }
    Text(ours: Words.a2Step1BothOpenInstanceInA(instance: instance)).type(Type.interface).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.rowGap)
  }

  /// While the instance's page lies over the app.
  private var pageIsOpen: some View {
    StepPage(place: Words.a2Step1Instances(), back: { send(.back) }, step: .signIn(1), title: state.title, text: state.atProvider ? Words.a2WithYourIdentityProvider() : Words.a2WithAPasskey()) {
      Card {
        VStack(alignment: .leading, spacing: Sizes.rowGap) {
          HStack(spacing: Sizes.rowGap) {
            Spinner()
            Text(verbatim: state.atProvider ? Words.factorSigninOidcWorking() : Words.factorPasskeyWorking()).type(Type.body.semibold).foregroundStyle(Colors.text)
          }
          Text(ours: Words.a2TheSignInPageOf(instance: instance)).type(Type.interface).foregroundStyle(look.colors.textQuiet)
        }
      }
      .padding(.top, Sizes.formButtonTop)
    } foot: {
      WideButton(title: Words.a2OpenTheSignInPage(), kind: .secondary) { send(.openPageAgain) }
      TextButton(title: Words.adminCancel(), quiet: true) { send(state.atProvider ? .cancelProvider : .cancelPasskey) }
    }
  }

  private var passkeyFailed: some View {
    StepPage(place: Words.a2Step1Instances(), back: { send(.back) }, step: .signIn(1), title: state.title, text: Words.a2WithAPasskey()) {
      BannerView(kind: state.problem == .passkeyClosed ? .news : .error, text: whyNoPasskey).padding(.top, Sizes.formButtonTop)
      WideButton(title: Words.factorSigninUsePasskey(), busy: state.busy) { send(.usePasskey) }.padding(.top, Sizes.formTitleTop)
      WideButton(title: Words.a2UseUsernameAndPassword(), kind: .secondary, off: state.busy) { send(.usePassword) }.padding(.top, Sizes.buttonGap)
    } foot: {
      EmptyView()
    }
  }

  private var whyNoPasskey: String {
    switch state.problem {
    case .passkeyUnknown: Words.factorSigninPasskeyUnknown(instance: instance)
    case .passkeyOfAnotherAccount: Words.factorSigninPasskeyOtherAccount()
    default: Words.a2YouClosedTheSignIn()
    }
  }

  private var secondFactor: some View {
    StepPage(place: state.place, step: .signIn(2), title: Words.factorChooseTitle(), text: Words.factorChooseRequired(instance: instance)) {
      FactorChoice(passkey: Words.a2FaceIdTouchIdOrA(), chosen: $factor).padding(.top, Sizes.fieldPadding)
    } foot: {
      WideButton(title: Words.a5Continue(), arrow: !state.busy, busy: state.busy) { send(.addSecondFactor(factor)) }
    }
  }

  private var noRecoveryData: some View {
    StepPage(place: state.place, back: { send(.back) }, step: .signIn(3), title: Words.a2ThisAccountCantBeAdded(), text: Words.a2HandleOnInstance(handle: "@\(state.handle ?? state.name)".isolated, instance: instance)) {
      BannerView(kind: .warning, text: Words.signinErrorNoBackup(instance: instance)).padding(.top, Sizes.formButtonTop)
      Text(verbatim: Words.a2NothingOnThisPhoneCan()).type(Type.interface).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.fieldBelow)
    } foot: {
      WideButton(title: Words.a2SignInWithAnotherAccount(), kind: .secondary) { send(.useAnotherAccount) }
      TextButton(title: Words.a2BackToInstances(), quiet: true) { send(.backToInstances) }
    }
  }
}

/// The six digits of the authenticator, or a backup code in their place.
struct CodeScreen: View {
  @Environment(\.look) private var look
  let state: CodeState
  let send: (CodeAction) -> Void

  var body: some View {
    let isBackup = state.kind == .backup
    StepPage(
      place: Words.a4InstanceName(instance: state.instance.isolated, name: state.handle.isolated), back: { send(.back) }, step: .signIn(2),
      title: isBackup ? Words.factorSigninUseBackup() : Words.signinTotpTitle(), text: isBackup ? Words.a2BackupCodeTypeOneOfTheBackup() : Words.signinTotpBody()
    ) {
      if isBackup { backupCode } else { digits }
    } foot: {
      // "Try again" stands in the banner after a lost connection.
      WideButton(title: Words.signinTotpSubmit(), arrow: !state.busy, busy: state.busy, off: !state.takes(.verify) || state.problem == .connectionDropped) { send(.verify) }
    }
    .secret()
  }

  @ViewBuilder private var digits: some View {
    CodeField(label: Words.a2Step2SixDigitCode(), digits: state.code.text, length: CodeState.length, isWrong: state.problem == .wrong, isOff: state.busy, clean: CodeState.digits) { send(.edit(Secret($0))) }
      .padding(.top, Sizes.formFieldTop)
    if state.problem == .wrong { ProblemLine(text: Words.a2CodeStepThatCodeDidNotWork()).padding(.top, Sizes.fieldErrorGap) }
    banner
    switch state.problem {
    case nil: hint(Words.a2Step2YourPhoneCanFillThe())
    case .connectionDropped: hint(Words.a2CodeStepYourDigitsAreStillHere())
    case .wrong, .tooManyTries: EmptyView()
    }
    TextButton(title: Words.factorSigninUseBackup()) { send(.useBackupCode) }.disabled(state.busy).padding(.top, Sizes.buttonGap)
  }

  @ViewBuilder private var backupCode: some View {
    LabelledField(
      label: Words.a2BackupCodeBackupCode(), text: state.code.text, kind: .backupCode, problem: state.problem == .wrong ? Words.a2BackupCodeThatBackupCodeDidNot() : nil, before: state.mayHaveArrived ? Words.a2CodeMayBeUsed() : nil, isOff: state.busy,
      submit: { if state.takes(.verify) { send(.verify) } }
    ) { send(.edit(Secret($0))) }
    .padding(.top, Sizes.formFieldTop)
    banner
    hint(Words.a2BackupCodeABackupCodeHas26())
    TextButton(title: Words.a2BackupCodeUseYourAuthenticatorAppInstead()) { send(.useAuthenticatorApp) }.disabled(state.busy).padding(.top, Sizes.buttonGap)
  }

  @ViewBuilder private var banner: some View {
    switch state.problem {
    case .connectionDropped: Dropped(isBusy: state.busy) { send(.verify) }.padding(.top, Sizes.formTitleTop)
    case .tooManyTries(let seconds): BannerView(kind: .warning, text: Words.signinErrorTooMany(seconds: seconds), isCountdown: true).padding(.top, Sizes.formTitleTop)
    case .wrong, nil: EmptyView()
    }
  }

  private func hint(_ text: String) -> some View { Text(verbatim: text).type(Type.interface).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.fieldPadding) }
}

/// The recovery key, which lets this phone read what was written before.
struct AddDeviceScreen: View {
  @Environment(\.look) private var look
  let state: AddDeviceState
  let send: (AddDeviceAction) -> Void

  var body: some View {
    if state.problem == .signInRanOut { ranOut } else { form.secret() }
  }

  private var place: String { Words.a4InstanceName(instance: state.instance.isolated, name: state.handle.isolated) }

  /// The sign-in is over, so nothing leads back into it.
  private var ranOut: some View {
    StepPage(place: place, step: .signIn(3), title: Words.signinKeyTitle(), text: Words.a2HandleOnInstance(handle: "@\(state.handle)".isolated, instance: state.instance.isolated)) {
      BannerView(kind: .warning, text: Words.enrolExpired()).padding(.top, Sizes.formButtonTop)
      Text(verbatim: Words.b1TheKeyYouTypedWas()).type(Type.interface).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.pickRowGap)
    } foot: {
      WideButton(title: Words.bSignInAgain()) { send(.signInAgain) }
    }
  }

  private var form: some View {
    StepPage(place: place, back: { send(.back) }, step: .signIn(3), title: Words.signinKeyTitle(), text: Words.b1ThisPhoneIsNewEnter()) {
      LabelledField(
        label: Words.onboardingKeysLabel(), text: state.key.text, kind: .key, count: (Words.signinKeyHint(n: state.signs.count), state.isWhole),
        isWrong: wrong != nil && state.problem != .damagedData, isOff: state.adding, clean: AddDeviceState.typed, submit: { send(.add) }, left: { send(.keyLeft) }
      ) { send(.edit(Secret($0))) }
      .padding(.top, Sizes.formButtonTop)
      // For one device too many the key is right, and there is nothing to fill in.
      if state.problem != .tooManyDevices { helpers.padding(.top, Sizes.buttonGap) }
      KeyGrid(groups: state.groups, typed: state.signs.count, wrong: wrongGroups).padding(.top, Sizes.fieldPadding)
      note
    } foot: {
      add
      if state.problem == .tooManyDevices { TextButton(title: Words.a2BackToInstances(), quiet: true) { send(.backToInstances) } }
    }
  }

  private var add: some View {
    WideButton(title: state.adding ? Words.signinKeyWorking() : Words.signinKeySubmit(), arrow: !state.adding, busy: state.adding, saysBusy: true, off: !state.takes(.add) || state.problem == .tooManyDevices || state.problem == .connectionDropped) { send(.add) }
  }

  private var wrongGroups: [Int] { if case .wrongKey(let groups) = state.problem { groups } else { [] } }

  /// What is wrong with the key itself.
  private var wrong: String? {
    switch state.problem {
    case .wrongKey: Words.signinErrorWrongKey()
    case .damagedData: Words.s46B1TheRecoveryDataStoredFor()
    case .tooShort: Words.signinErrorKeyLength()
    case .backupCodeTyped: Words.signInKeyIsBackupCode()
    case .tooManyDevices, .connectionDropped, .signInRanOut, .tooManyTries, nil: nil
    }
  }

  private var helpers: some View {
    let layout = look.isLarge ? AnyLayout(VStackLayout(spacing: Sizes.buttonGap)) : AnyLayout(HStackLayout(spacing: Sizes.buttonGap))
    return layout {
      ForEach(KeyHelper.allCases.filter(state.helpers.contains), id: \.self) { helper in
        let title = switch helper {
        case .paste: Words.a1StartPaste()
        case .scanText: Words.b1ScanText()
        case .passwords: Words.b1Passwords()
        }
        SmallButton(title: title, wide: true) { send(.use(helper)) }
      }
    }
    .disabled(state.adding)
  }

  @ViewBuilder private var note: some View {
    if let wrong {
      ProblemLine(text: wrong, after: whereToLook).padding(.top, Sizes.fieldPadding)
    } else if state.problem == .connectionDropped {
      Dropped(isBusy: state.adding) { send(.add) }.padding(.top, Sizes.formTitleTop)
    } else if state.problem == .tooManyDevices {
      let tooMany = Words.signinErrorDeviceCap(instance: state.instance.isolated)
      BannerView(kind: .warning, text: state.mayHaveArrived ? Words.b1PhoneMayBeAdded() : tooMany, detail: state.mayHaveArrived ? tooMany : nil, button: (Words.j1TryAgain(), { send(.add) }), isBusy: state.adding).padding(.top, Sizes.formTitleTop)
    } else if case .tooManyTries(let seconds) = state.problem {
      BannerView(kind: .warning, text: seconds.map { Words.signinErrorTooMany(seconds: $0) } ?? Words.onboardingErrorRateLimitedNoWait(), isCountdown: seconds != nil).padding(.top, Sizes.formTitleTop)
    } else if !state.adding {
      Text(verbatim: Words.b1ItIsThe52Characters()).type(Type.interface).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.fieldPadding)
    }
  }

  private var whereToLook: String? { if case .wrongKey(let groups) = state.problem { groupsToLookAt(groups) } else { nil } }

  private func groupsToLookAt(_ groups: [Int]) -> String? {
    guard groups.count != 1 else { return Words.b1LookAtGroup(group: String(groups[0])) }
    let english = Locale(languageCode: .english)
    return groups.isEmpty ? nil : Words.b1LookAtGroups(groups: groups.map(String.init).formatted(.list(type: .and).locale(english)))
  }
}

/// The key as it was typed, four by four, to compare with the paper.
private struct KeyGrid: View {
  @Environment(\.look) private var look
  let groups: [String]
  let typed: Int
  /// Counted from 1.
  let wrong: [Int]

  var body: some View {
    let columns = 4
    // Not a lazy grid: a key may hold a group twice, and the sweep joins what it sees of a lazy list by its texts.
    Grid(horizontalSpacing: Sizes.buttonGap, verticalSpacing: Sizes.buttonGap) {
      ForEach(Array(stride(from: 0, to: groups.count, by: columns)), id: \.self) { first in
        GridRow { ForEach(first..<min(first + columns, groups.count), id: \.self, content: cell) }
      }
    }
    .accessibilityElement(children: .contain)
    .accessibilityLabel(Text(said: Words.b1TheKeyIn13Groups())).accessibilityIdentifier(NamedGroup.identifier)
    .accessibilityHidden(typed == 0)
  }

  private func cell(_ at: Int) -> some View {
    let group = groups[at], missing = AddDeviceState.groupLength - group.count
    let isNext = typed / AddDeviceState.groupLength == at
    return Text("\(Text(verbatim: group))\(Text(verbatim: String(repeating: "·", count: missing)).foregroundStyle(look.colors.controlEdge))").type(Type.key).lineLimit(1).fixedSize()
      .foregroundStyle(Colors.text)
      .frame(maxWidth: .infinity, minHeight: Sizes.keyGroupCell)
      .background(wrong.contains(at + 1) ? Colors.tintDanger : isNext ? Colors.tintAccent : .clear, in: RoundedRectangle(cornerRadius: Sizes.radiusButton))
      .fieldBox(wrong.contains(at + 1) ? .wrong : isNext ? .inUse : group.isEmpty ? .empty : .atRest)
      .accessibilityLabel(Text(said: group).speechSpellsOutCharacters())
      .accessibilityHidden(group.isEmpty)
  }
}

/// The phone belongs to the account now, and its history is on the way.
struct AddedScreen: View {
  @Environment(\.look) private var look
  let state: AddedState
  let send: (AddedAction) -> Void

  var body: some View {
    StepPage(place: Words.a4InstanceName(instance: state.instance.isolated, name: state.handle.isolated), step: .signIn(4), title: Words.onboardingDoneTitle(), text: Words.signinDoneBody()) {
      if state.hasGaps {
        WarningCard(title: Words.restoreGaps(), text: Words.b3YouCanUseDillaAs()) { send(.closeHistory) }.padding(.top, Sizes.formFieldTop)
      } else if let restored = state.restored {
        RestoringCard(progress: restored).padding(.top, Sizes.formFieldTop)
      }
      Card {
        HStack(spacing: Sizes.pickRowGap) {
          Icons.devicePhone.resizable().frame(width: Sizes.searchIcon, height: Sizes.searchIcon).foregroundStyle(Colors.textStrong)
            .frame(width: Sizes.avatarMember, height: Sizes.avatarMember).background(Colors.surfaceHigh, in: RoundedRectangle(cornerRadius: Sizes.radiusCard))
          VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
            Text(verbatim: state.deviceName).type(Type.body).foregroundStyle(Colors.text)
            Text(verbatim: Words.b3RenameItLaterInDevices()).type(Type.interface).foregroundStyle(look.colors.textQuiet)
          }
          .accessibilityElement(children: .ignore)
          .accessibilityLabel(Text(said: state.deviceName)).accessibilityValue(Text(ours: Words.b3RenameItLaterInDevices()))
        }
      }
      .padding(.top, Sizes.fieldPadding)
    } foot: {
      WideButton(title: Words.onboardingDoneNext(), arrow: true) { send(.openDilla) }
    }
  }
}

// The lines with an instance or an account in them, each of which runs in its own direction.
extension SignInState {
  var title: String { Words.signinLoginTitle(instance: instance.isolated) }
  var place: String { Words.a4InstanceName(instance: instance.isolated, name: (handle ?? name).isolated) }
}
