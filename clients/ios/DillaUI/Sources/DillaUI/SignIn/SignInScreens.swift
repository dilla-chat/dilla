import ScreenModels
import SwiftUI

/// The first start: which instance?
struct StartScreen: View {
  @Environment(\.look) private var look
  let state: StartState
  let send: (StartAction) -> Void

  var body: some View {
    FormScreen {
      BrandHeader()
      VStack(alignment: .leading, spacing: 0) {
        Text(verbatim: Words.a1StartYourPeople()).type(Type.welcome)
        HStack(alignment: .center, spacing: Sizes.fieldGap) {
          Text(verbatim: Words.a1StartYourInstance()).type(Type.welcome)
          if !look.isLarge && state.problem == nil && !state.checking { Caret() } // no room beside the largest text
        }
      }
      .foregroundStyle(Colors.text).padding(.top, Sizes.startTitleTop)
      .accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
      Text(verbatim: Words.a1StartConnectToTheDillaAddress()).type(Type.body).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.fieldBelow)

      LabelledField(
        label: Words.onboardingConnectInvite(), text: state.invite, kind: .invite, placeholder: Words.a1StartHttps(),
        problem: state.problem == .badInvite ? Words.a1CouldNotJoinPasteA() : nil, isOff: state.checking,
        helper: (Words.a1StartPaste(), { send(.pasteInvite) }), submit: { send(.connect) }
      ) { send(.editInvite($0)) }
      .padding(.top, Sizes.formFieldTop)
      Text(verbatim: Words.a1StartTheQuickestWayInTap()).type(Type.interface).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.fieldLabelGap)

      GroupLabel(text: Words.keyboardOr(), centered: true).padding(.vertical, Sizes.groupLabelPaddingTop)
      LabelledField(
        label: Words.a1StartInstanceAddress(), text: state.address, kind: .address,
        problem: state.problem == .couldNotConnect ? Words.a1CouldNotConnectEnterA() : nil, isOff: state.checking, submit: { send(.connect) }
      ) { send(.editAddress($0)) }
    } foot: {
      VStack(alignment: .leading, spacing: 0) {
        GroupLabel(text: Words.a1StartYourInstances())
        if state.instances.isEmpty {
          Text(verbatim: Words.a1StartAnInstanceYouConnectTo()).type(Type.interface).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.fieldLabelGap)
        }
        ForEach(state.instances) { instance in
          Button { send(.open(instanceId: instance.id)) } label: {
            VStack(alignment: .leading, spacing: 0) {
              Text(verbatim: instance.host).type(Type.row).foregroundStyle(Colors.text)
              Text(ours: "@\(instance.handle)".isolated).type(Type.interface).foregroundStyle(look.colors.textQuiet)
            }
            .multilineTextAlignment(.leading).frame(maxWidth: .infinity, minHeight: Sizes.settingsRowTwoLines, alignment: .leading)
          }
          .buttonStyle(RowStyle()).disabled(state.checking)
        }
        WideButton(title: state.checking ? Words.a1CheckingHost(host: (state.checkedHost ?? state.address).isolated) : Words.permConnect(), arrow: !state.checking, busy: state.checking) { send(.connect) }
          .padding(.top, Sizes.groupLabelPaddingTop)
      }
    }
  }
}

/// Blinks after the welcome, as in a terminal.
private struct Caret: View {
  @Environment(\.look) private var look
  @State private var start = Date.now // it begins with the caret shown

  var body: some View {
    let turn = Motion.caretBlink.seconds(look)
    TimelineView(.periodic(from: start, by: turn > 0 ? turn / 2 : .greatestFiniteMagnitude)) { time in
      let isShown = turn == 0 || time.date.timeIntervalSince(start).truncatingRemainder(dividingBy: turn) < turn / 2
      Colors.brand.opacity(isShown ? 1 : 0).frame(width: Sizes.startCaretWidth, height: Sizes.startCaretHeight)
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
    case .passkeyClosed, .passkeyUnknown: passkey(again: true)
    default: if state.passkey == .waiting { passkey(again: false) } else { password }
    }
  }

  private var instance: String { state.instance.isolated }

  private var password: some View {
    SignInStep(place: Words.a2Step1Instances(), back: { send(.back) }, step: 1, title: state.title, text: Words.signinLoginBody()) {
      LabelledField(label: Words.onboardingIdentityUsername(), text: state.name, kind: .username, isOff: state.busy) { send(.editName($0)) }
        .padding(.top, Sizes.formFieldTop)
      LabelledField(
        label: Words.onboardingIdentityPassword(), text: state.password, kind: .password,
        problem: state.problem == .wrongPassword ? Words.signinErrorLoginFailed() : nil, isOff: state.busy, submit: { send(.signIn) }
      ) { send(.editPassword($0)) }
      .padding(.top, Sizes.fieldBelow)
      switch state.problem {
      case .tooManyTries(let seconds): BannerView(kind: .warning, text: Words.signinErrorTooMany(seconds: seconds), isCountdown: true).padding(.top, Sizes.formTitleTop)
      case .connectionDropped: BannerView(kind: .warning, text: Words.signinErrorNetwork(), button: (Words.j1TryAgain(), { send(.signIn) }), isBusy: state.busy).padding(.top, Sizes.formTitleTop)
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

      GroupLabel(text: Words.a2Step1OtherWays()).padding(.top, Sizes.formFieldTop).padding(.bottom, Sizes.fieldBelow)
      if state.passkey == .notPossibleHere {
        Text(verbatim: Words.aPasskeysCantBeUsedWith()).type(Type.interface).foregroundStyle(look.colors.textQuiet).padding(.bottom, Sizes.buttonGap)
      } else {
        WideButton(title: Words.factorSigninUsePasskey(), kind: .secondary, off: state.busy) { send(.usePasskey) }.padding(.bottom, Sizes.buttonGap)
      }
      WideButton(title: Words.factorSigninOidcSubmit(), kind: .secondary, isLight: true, off: state.busy) { send(.useIdentityProvider) }
      Text(ours: Words.a2Step1BothOpenInstanceInA(instance: instance)).type(Type.interface).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.rowGap)
    } foot: {
      TextButton(title: Words.a2Step1HaveAnInviteCreateAn()) { send(.createAccount) }.disabled(state.busy)
    }
  }

  /// While the instance's page lies over the app, and after it was closed.
  private func passkey(again: Bool) -> some View {
    SignInStep(place: Words.a2Step1Instances(), back: { send(.back) }, step: 1, title: state.title, text: Words.a2WithAPasskey()) {
      if again {
        BannerView(kind: .news, text: state.problem == .passkeyUnknown ? Words.factorSigninPasskeyUnknown(instance: instance) : Words.a2YouClosedTheSignIn())
          .padding(.top, Sizes.formButtonTop)
        WideButton(title: Words.factorSigninUsePasskey(), busy: state.busy) { send(.usePasskey) }.padding(.top, Sizes.formTitleTop)
        WideButton(title: Words.a2UseUsernameAndPassword(), kind: .secondary, off: state.busy) { send(.usePassword) }.padding(.top, Sizes.buttonGap)
      } else {
        Card {
          VStack(alignment: .leading, spacing: Sizes.rowGap) {
            HStack(spacing: Sizes.rowGap) {
              Spinner()
              Text(verbatim: Words.factorPasskeyWorking()).type(Type.body.semibold).foregroundStyle(Colors.text)
            }
            Text(ours: Words.a2TheSignInPageOf(instance: instance)).type(Type.interface).foregroundStyle(look.colors.textQuiet)
          }
        }
        .padding(.top, Sizes.formButtonTop)
      }
    } foot: {
      if !again {
        WideButton(title: Words.a2OpenTheSignInPage(), kind: .secondary) { send(.openPageAgain) }
        TextButton(title: Words.adminCancel(), quiet: true) { send(.cancelPasskey) }
      }
    }
  }

  private var secondFactor: some View {
    SignInStep(place: state.place, step: 2, title: Words.factorChooseTitle(), text: Words.factorChooseRequired(instance: instance)) {
      ChoiceCard(title: Words.factorChooseApp(), text: Words.a3Step4ASixDigitCodeThat(), isChosen: factor == .authenticatorApp) { factor = .authenticatorApp }.padding(.top, Sizes.fieldPadding)
      ChoiceCard(title: Words.factorChoosePasskey(), text: Words.a3Step4FaceIdTouchIdOr(instance: instance), isChosen: factor == .passkey) { factor = .passkey }.padding(.top, Sizes.fieldPadding)
    } foot: {
      WideButton(title: Words.a5Continue(), arrow: !state.busy, busy: state.busy) { send(.addSecondFactor(factor)) }
    }
  }

  private var noRecoveryData: some View {
    SignInStep(place: state.place, back: { send(.back) }, step: 3, title: Words.a2ThisAccountCantBeAdded(), text: Words.a2HandleOnInstance(handle: "@\(state.handle ?? state.name)".isolated, instance: instance)) {
      BannerView(kind: .warning, text: Words.signinErrorNoBackup(instance: instance)).padding(.top, Sizes.formButtonTop)
      Text(verbatim: Words.a2NothingOnThisPhoneCan()).type(Type.interface).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.fieldBelow)
    } foot: {
      WideButton(title: Words.a2SignInWithAnotherAccount(), kind: .secondary) { send(.useAnotherAccount) }
      TextButton(title: Words.a2BackToInstances(), quiet: true) { send(.backToInstances) }
    }
  }
}

/// The six digits of the authenticator.
struct CodeScreen: View {
  @Environment(\.look) private var look
  let state: CodeState
  let send: (CodeAction) -> Void

  var body: some View {
    SignInStep(place: Words.a4InstanceName(instance: state.instance.isolated, name: state.handle.isolated), back: { send(.back) }, step: 2, title: Words.signinTotpTitle(), text: Words.signinTotpBody()) {
      CodeField(label: Words.a2Step2SixDigitCode(), digits: state.digits, length: CodeState.length, isWrong: state.wrong, isOff: state.busy, clean: CodeState.digits) { send(.edit($0)) }
        .padding(.top, Sizes.formFieldTop)
      if state.wrong { ProblemLine(text: Words.signinErrorTotpFailed()).padding(.top, Sizes.fieldErrorGap) }
      Text(verbatim: Words.a2Step2YourPhoneCanFillThe()).type(Type.interface).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.fieldPadding)
      TextButton(title: Words.factorSigninUseBackup()) { send(.useBackupCode) }.disabled(state.busy).padding(.top, Sizes.buttonGap)
    } foot: {
      WideButton(title: Words.signinTotpSubmit(), arrow: !state.busy, busy: state.busy, off: !state.takes(.verify)) { send(.verify) }
    }
    .secret()
  }
}

/// The recovery key, which lets this phone read what was written before.
struct AddDeviceScreen: View {
  @Environment(\.look) private var look
  let state: AddDeviceState
  let send: (AddDeviceAction) -> Void

  var body: some View {
    SignInStep(place: Words.a4InstanceName(instance: state.instance.isolated, name: state.handle.isolated), back: { send(.back) }, step: 3, title: Words.signinKeyTitle(), text: Words.b1ThisPhoneIsNewEnter()) {
      if state.problem == .signInRanOut {
        BannerView(kind: .warning, text: Words.enrolExpired()).padding(.top, Sizes.formButtonTop)
      } else {
        if state.problem == .tooManyDevices {
          BannerView(kind: .warning, text: Words.signinErrorDeviceCap(instance: state.instance.isolated), button: (Words.j1TryAgain(), { send(.add) }), isBusy: state.adding).padding(.top, Sizes.formButtonTop)
        }
        LabelledField(
          label: Words.onboardingKeysLabel(), text: state.key, kind: .key, count: (Words.signinKeyHint(n: state.key.count), state.isWhole),
          problem: underTheField, isWrong: isWrongKey, isOff: state.adding, clean: AddDeviceState.key, submit: { send(.add) }
        ) { send(.edit($0)) }
        .padding(.top, Sizes.formButtonTop)
        helpers.padding(.top, Sizes.buttonGap)
        KeyGrid(groups: state.groups, typed: state.key.count, wrong: wrongGroups).padding(.top, Sizes.fieldPadding)
        note.padding(.top, Sizes.fieldPadding)
      }
    } foot: {
      switch state.problem {
      case .signInRanOut: WideButton(title: Words.bSignInAgain()) { send(.signInAgain) }
      case .tooManyDevices:
        add
        TextButton(title: Words.a2BackToInstances(), quiet: true) { send(.backToInstances) }
      default: add
      }
    }
    .secret()
  }

  private var add: some View {
    WideButton(title: state.adding ? Words.signinKeyWorking() : Words.signinKeySubmit(), arrow: !state.adding, busy: state.adding, off: !state.takes(.add) || state.problem != nil) { send(.add) }
  }

  private var isWrongKey: Bool { if case .wrongKey = state.problem { true } else { false } }
  private var wrongGroups: [Int] { if case .wrongKey(let groups) = state.problem { groups } else { [] } }

  private var underTheField: String? {
    switch state.problem {
    case .tooShort: Words.signinErrorKeyLength()
    case .backupCodeTyped: Words.signInKeyIsBackupCode()
    default: nil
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
    switch state.problem {
    case .wrongKey(let groups):
      VStack(alignment: .leading, spacing: Sizes.fieldErrorGap) {
        ProblemLine(text: Words.signinErrorWrongKey())
        if let words = groupsToLookAt(groups) { Text(verbatim: words).type(Type.interface).foregroundStyle(Colors.textStrong) }
      }
    case .damagedData: ProblemLine(text: Words.s46B1TheRecoveryDataStoredFor())
    default: Text(verbatim: Words.b1ItIsThe52Characters()).type(Type.interface).foregroundStyle(look.colors.textQuiet)
    }
  }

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
    SignInStep(place: Words.a4InstanceName(instance: state.instance.isolated, name: state.handle.isolated), step: 4, title: Words.onboardingDoneTitle(), text: Words.signinDoneBody()) {
      if let restored = state.restored {
        Card {
          VStack(alignment: .leading, spacing: Sizes.fieldPadding) {
            let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: Sizes.rowGap))
            layout {
              Text(verbatim: Words.restoreTitle()).type(Type.body.bold).foregroundStyle(Colors.text).frame(maxWidth: .infinity, alignment: .leading)
              Text(verbatim: Words.d5NOfTotal(n: restored.done, total: restored.total)).type(Type.interface).foregroundStyle(look.colors.textQuiet)
            }
            .accessibilityElement(children: .combine)
            GeometryReader { space in
              Capsule().fill(Colors.accent).frame(width: space.size.width * Double(restored.done) / Double(max(restored.total, 1)))
            }
            .frame(height: Sizes.sliderTrack).background(Colors.controlEdge, in: Capsule()).accessibilityHidden(true)
            Text(verbatim: Words.b3YouCanStartNowOlder()).type(Type.interfaceLarge).foregroundStyle(Colors.textStrong)
          }
        }
        .padding(.top, Sizes.formFieldTop)
      }
      Card {
        HStack(spacing: Sizes.pickRowGap) {
          Icons.devicePhone.resizable().frame(width: Sizes.searchIcon, height: Sizes.searchIcon).foregroundStyle(Colors.textStrong)
            .frame(width: Sizes.avatarMember, height: Sizes.avatarMember).background(Colors.surfaceHigh, in: RoundedRectangle(cornerRadius: Sizes.radiusCard))
          VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
            Text(verbatim: state.deviceName).type(Type.body).foregroundStyle(Colors.text)
            Text(verbatim: Words.b3RenameItLaterInDevices()).type(Type.interface).foregroundStyle(look.colors.textQuiet)
          }
          .accessibilityElement(children: .combine)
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
