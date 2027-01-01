import ScreenFixtures
import ScreenModels
import SwiftUI
import Testing
import UIKit

@testable import DillaUI
@testable import Gallery

private let largest = 3.1

@MainActor @Suite(.serialized) struct SignInTests {
  @Test func everyIdOfTheFamilyOpens() async throws {
    for entry in Catalogue.of(.signin) {
      let hosted = try await Hosted.open(entry.id)
      #expect(!hosted.stops.isEmpty, "\(entry.id)")
    }
  }

  // MARK: Forms

  /// The smallest phone, the largest text and a keyboard: the main button can still be brought into view, and the field in use is seen.
  @Test(arguments: [("Start", "Connect"), ("SignIn", "Continue"), ("SignInCode", "Verify"), ("AddDevice", "Add device")])
  func theMainButtonIsReachableAtTheWorst(id: String, button: String) async throws {
    let hosted = try await Hosted.open(id, text: largest, size: CGSize(width: 360, height: 640), keyboard: 236)
    let field = try #require(hosted.views(UITextField.self).last)
    field.inputView = UIView() // else the simulator's own keyboard may come later and move the form once more
    field.becomeFirstResponder()
    await hosted.settle()
    let shown = field.convert(field.bounds, to: nil)
    #expect(hosted.free.contains(shown), "the field in use: \(shown) of \(hosted.free)")

    try await hosted.scroll(to: hosted.stop(button).frame)
    let frame = try hosted.stop(button).frame
    #expect(hosted.free.insetBy(dx: 0, dy: -0.5).contains(frame), "\(button): \(frame) of \(hosted.free)")
    #expect(frame.height >= Sizes.touchTarget)
  }

  /// An iPhone SE with its keyboard up: typing in the last field leaves the main button in sight above the keys, with the field, so
  /// that one taps it without putting the keyboard away first.
  @Test(arguments: [("Start", "Connect"), ("SignIn", "Continue")])
  func theMainButtonStandsAboveTheKeyboard(id: String, button: String) async throws {
    let hosted = try await Hosted.open(id, size: CGSize(width: 375, height: 667), keyboard: 260)
    let field = try #require(hosted.views(UITextField.self).last)
    field.inputView = UIView()
    field.becomeFirstResponder()
    await hosted.settle(frames: 12)
    let shown = field.convert(field.bounds, to: nil)
    #expect(hosted.free.contains(shown), "the field in use: \(shown) of \(hosted.free)")
    let frame = try hosted.stop(button).frame
    #expect(hosted.free.insetBy(dx: 0, dy: -0.5).contains(frame), "\(button): \(frame) of \(hosted.free)")
  }

  @Test func whatWasTypedSurvivesEveryStateOfTheScreen() async throws {
    let model = Played(AddDeviceState(instance: Cast.midgard.host, handle: "ada")) { (state: AddDeviceState, action: AddDeviceAction) in
      var next = state
      if case .edit(let key) = action { next.key = key }
      return next
    }
    let hosted = await Hosted(AddDeviceState.screen(model))
    var field = try #require(hosted.views(UITextField.self).first)
    field.becomeFirstResponder()
    field.insertText("0123456789abcdefghjkmnpqrs")
    let half = "0123456789ABCDEFGHJKMNPQRS"
    #expect(model.state.key.text == half, "small letters become the key's")
    // In the middle: a field that is written anew would leave the cursor at its end.
    try put(5, in: field)
    field.insertText("z")
    let typed = "01234Z56789ABCDEFGHJKMNPQRS"
    func check(_ after: String) throws {
      let now = try #require(hosted.views(UITextField.self).first, "after \(after)")
      let cursor = try now.offset(from: now.beginningOfDocument, to: #require(now.selectedTextRange).start)
      #expect(now === field && now.text == typed && cursor == 6, "after \(after): \(now.text ?? "") at \(cursor)")
    }
    await hosted.settle()
    try check("typing")
    // Each with a text that only it shows, so that the state is known to be on the screen.
    let problems: [(KeyProblem?, String)] = [
      (.wrongKey(wrongGroups: [4]), "\(Words.signinErrorWrongKey()) · Look at group 4."), (.wrongKey(wrongGroups: []), Words.signinErrorWrongKey()), (.damagedData, Words.s46B1TheRecoveryDataStoredFor()),
      (.tooShort, Words.signinErrorKeyLength()), (.backupCodeTyped, Words.signInKeyIsBackupCode()), (.tooManyDevices, Words.signinErrorDeviceCap(instance: Cast.midgard.host)), (nil, Words.b1ItIsThe52Characters()),
    ]
    for (problem, words) in problems {
      model.state.problem = problem
      await hosted.settle()
      #expect(hosted.spoken.contains(words), "\(String(describing: problem)) is not shown")
      try check("\(String(describing: problem))")
    }
    // The page says that the key was not kept, and so it is.
    model.state.problem = .signInRanOut
    await hosted.settle()
    #expect(hosted.spoken.contains(Words.enrolExpired()) && model.state.key.isEmpty)
    (model.state.problem, model.state.key) = (nil, Secret(typed))
    await hosted.settle()
    #expect(hosted.views(UITextField.self).first?.text == typed)
    field = try #require(hosted.views(UITextField.self).first)
    field.becomeFirstResponder()
    try put(6, in: field)
    model.state.adding = true
    await hosted.settle()
    #expect(hosted.spoken.contains(Words.signinKeyWorking()))
    model.state.adding = false
    await hosted.settle()
    try check("adding")
    hosted.window.frame.size = CGSize(width: 844, height: 390)
    await hosted.settle()
    try check("a turn of the phone")
    hosted.window.isHidden = true
    await hosted.settle()
    hosted.window.isHidden = false
    await hosted.settle()
    try check("a stop")
    // A screen that the system took down comes back with the text, out of the state.
    let again = await Hosted(AddDeviceState.screen(model))
    #expect(again.views(UITextField.self).first?.text == typed)
  }

  @Test func theCodeFieldTakesAPastedCode() async throws {
    let model = Played(CodeState(instance: Cast.midgard.host, handle: "ada")) { (state: CodeState, action: CodeAction) in
      var next = state
      if case .edit(let code) = action { next.code = code }
      return next
    }
    let hosted = await Hosted(CodeState.screen(model))
    let field = try #require(hosted.views(UITextField.self).first)
    #expect(field.textContentType == .oneTimeCode)
    field.becomeFirstResponder()
    field.insertText("123 456")
    await hosted.settle()
    #expect(model.sent == [.edit(Secret("123456"))])
    #expect(field.text == "123456")
    // Its cursor is not drawn, so a tap may not put it in front of the digits.
    try put(0, in: field)
    field.deleteBackward()
    #expect(model.state.code.text == "12345")
  }

  // MARK: A backup code, and what else may come between

  /// Another title is another page: a reader is told, and the digits are gone.
  @Test func aBackupCodeHasAPageOfItsOwn() async throws {
    let reader = Reader(), model = Played(CodeState(instance: Cast.midgard.host, handle: "ada", code: Secret("4812"))) { (state: CodeState, action: CodeAction) in
      var next = state
      switch action {
      case .useBackupCode: (next.kind, next.code) = (.backup, Secret(""))
      case .useAuthenticatorApp: (next.kind, next.code) = (.authenticator, Secret(""))
      case .edit(let code): next.code = code
      default: break
      }
      return next
    }
    let page = await Hosted(CodeState.screen(model), reader: reader)
    await page.settle(frames: 12)
    try await page.press("Use a backup code")
    await page.settle(frames: 12)
    #expect(reader.moves.map { $0?.accessibilityLabel } == ["Enter your code", "Use a backup code"])
    let field = try #require(page.views(UITextField.self).first)
    #expect(field.text == "" && field.textContentType != .oneTimeCode && field.autocorrectionType == .no && field.spellCheckingType == .no)
    #expect(try page.isOff("Verify"))
    field.becomeFirstResponder()
    field.insertText("mbm77 4g7ow kl4iq vpi7a wecf4 h")
    await page.settle()
    #expect(model.state.code.text == "mbm77 4g7ow kl4iq vpi7a wecf4 h", "it stays as it was typed")
    #expect(try !page.isOff("Verify"))
    _ = field.delegate?.textFieldShouldReturn?(field)
    #expect(model.sent.last == .verify)
    try await page.press("Use your authenticator app instead")
    await page.settle(frames: 12)
    #expect(page.spoken.contains("Six-digit code · 0 of 6 digits"), "\(page.spoken)")
  }

  @Test func aCodeThatDidNotArriveIsTriedAgainFromTheBanner() async throws {
    for (id, stays) in [("SI-2.1", Words.a2CodeStepYourDigitsAreStillHere()), ("SI-1.3", Words.a2BackupCodeABackupCodeHas26())] {
      guard let start = Fixtures.named(id)?.model().anyState as? CodeState else { Issue.record("no \(id)"); continue }
      var state = start
      state.problem = .connectionDropped
      let model = Played<CodeState, CodeAction>(state), page = await Hosted(CodeState.screen(model))
      #expect(try page.spoken.contains(stays) && page.isOff("Verify"), "\(id): \(page.spoken)")
      try await page.press("Try again")
      #expect(model.sent == [.verify], "\(id)")
    }
  }

  @Test func afterTooManyCodesOnlyTheClockHelps() async throws {
    for kind in CodeKind.allCases {
      let heard = Heard(), code = kind == .backup ? Cast.backupCodes[0] : "481204"
      let model = Played<CodeState, CodeAction>(CodeState(instance: Cast.midgard.host, handle: "ada", kind: kind, code: Secret(code), problem: .tooManyTries(seconds: 42))), page = await Hosted(CodeState.screen(model), heard: heard)
      #expect(try page.isOff("Verify") && page.spoken.contains(Words.signinErrorTooMany(seconds: 42)), "\(page.spoken)")
      model.state.problem = .tooManyTries(seconds: 41)
      await page.settle()
      #expect(heard.said == [Words.signinErrorTooMany(seconds: 42)])
    }
  }

  @Test func theProvidersPageCanBeOpenedAgainAndLeft() async throws {
    let model = Played<SignInState, SignInAction>(SignInState(instance: Cast.midgard.host, atProvider: true)), page = await Hosted(SignInState.screen(model))
    #expect(page.views(UITextField.self).isEmpty)
    try await page.press(Words.a2OpenTheSignInPage())
    try await page.press("Cancel")
    #expect(model.sent == [.openPageAgain, .cancelProvider])
  }

  /// Which account it belongs to is not said.
  @Test func anotherAccountsPasskeyLeavesBothWays() async throws {
    let model = Played<SignInState, SignInAction>(SignInState(instance: Cast.midgard.host, problem: .passkeyOfAnotherAccount)), page = await Hosted(SignInState.screen(model))
    #expect(page.spoken.contains(Words.factorSigninPasskeyOtherAccount()))
    try await page.press(Words.factorSigninUsePasskey())
    try await page.press(Words.a2UseUsernameAndPassword())
    #expect(model.sent == [.usePasskey, .usePassword])
  }

  /// What is in the field is meant once the person leaves it, and not before: half of a key is as long as a backup code.
  @Test func leavingTheKeySaysSo() async throws {
    let model = Played<AddDeviceState, AddDeviceAction>(AddDeviceState(instance: Cast.midgard.host, handle: "ada", key: Secret("0123"))), page = await Hosted(AddDeviceState.screen(model))
    let field = try #require(page.views(UITextField.self).first)
    field.becomeFirstResponder()
    await page.settle()
    #expect(model.sent.isEmpty)
    field.resignFirstResponder()
    await page.settle()
    #expect(model.sent == [.keyLeft])
  }

  @Test func whatStandsInTheWayOfTheKey() async throws {
    func open(_ id: String) async throws -> (Played<AddDeviceState, AddDeviceAction>, Hosted) {
      let state = try #require(Fixtures.named(id)?.model().anyState as? AddDeviceState), model = Played<AddDeviceState, AddDeviceAction>(state)
      return (model, await Hosted(AddDeviceState.screen(model)))
    }
    for id in ["SI-2.2", "SI-4.3", "States-SI-4:state=maybeadded"] {
      let (model, page) = try await open(id)
      #expect(try page.isOff("Add device"), "\(id)")
      #expect(page.spoken.contains("Paste") == (id == "SI-2.2"), "a key that is right needs no help")
      try await page.press("Try again")
      #expect(model.sent == [.add], "\(id)")
    }
    let (damaged, repaired) = try await open("States-44-5:state=damaged")
    try await repaired.press("Add device")
    #expect(damaged.sent == [.add], "the same key works once another device has repaired the data")
    let (waits, clock) = try await open("States-SI-2:state=waiting")
    #expect(try clock.isOff("Add device") && !clock.spoken.contains("Try again") && waits.state.isWhole)
    waits.state.problem = .tooManyTries(seconds: nil)
    await clock.settle()
    #expect(clock.spoken.contains(Words.onboardingErrorRateLimitedNoWait()))
    try await clock.press("Add device")
    #expect(waits.sent == [.add], "nobody knows how long")
    let (model, page) = try await open("SI-2.3")
    #expect(page.views(UITextField.self).isEmpty && !page.spoken.contains("Back"))
    try await page.press("Sign in again")
    #expect(model.sent == [.signInAgain])
  }

  /// The words say that the key is not the problem, so its field does not look like it is.
  @Test func aFieldIsRedOnlyForWhatIsTypedInIt() async throws {
    for (id, isRed) in [("44-5.3", true), ("SI-2.2", false), ("SI-4.3", false), ("States-44-5:state=damaged", false), ("States-SI-2:state=waiting", false), ("SI-4.1", true), ("SI-4.2", true)] {
      guard case .found(let screen) = screen(of: try #require(Fixtures.named(id)).model()) else { throw Hosted.NoScreen(id: id) }
      let page = await Hosted(screen.environment(\.scenePhase, .active)), field = try #require(page.views(UITextField.self).first)
      let at = field.convert(field.bounds, to: page.window), box = CGRect(x: 0, y: at.midY - Sizes.fieldHeight / 2 - 1, width: page.window.bounds.width, height: Sizes.fieldHeight + 2)
      #expect(Picture(page).places(of: Colors.danger, in: box).isEmpty != isRed, "\(id)")
    }
  }

  /// What was written down with dashes is shown with them, and is the same code.
  @Test func aBackupCodeInTheFieldOfTheKeyStaysAsItIs() async throws {
    let state = AddDeviceState(instance: Cast.midgard.host, handle: "ada"), model = Played(state) { (state: AddDeviceState, action: AddDeviceAction) in
      if case .edit(let key) = action { state.with(key) } else { state }
    }
    let page = await Hosted(AddDeviceState.screen(model)), field = try #require(page.views(UITextField.self).first)
    field.becomeFirstResponder()
    field.insertText(Cast.backupCodes[0].lowercased())
    await page.settle()
    #expect(field.text == Cast.backupCodes[0] && model.state.key.text == Cast.backupCodes[0] && page.spoken.contains("Recovery key · 26 of 52 characters"))
  }

  /// "Try another one" alone would send somebody to their next code, although the first try may have worked.
  @Test func aCodeThatMayBeUsedIsSaidToBeSo() async throws {
    let used = "The connection dropped on an earlier try, so this code may already be used."
    let heard = Heard(), model = Played<CodeState, CodeAction>(CodeState(instance: Cast.midgard.host, handle: "ada", kind: .backup, code: Secret(Cast.Secrets.refusedBackupCode), unanswered: Secret(Cast.Secrets.refusedBackupCode))), page = await Hosted(CodeState.screen(model), heard: heard)
    #expect(!page.spoken.contains { $0.contains(used) }, "it is not said before it matters")
    model.state.problem = .wrong
    await page.settle()
    let wrong = Words.a2BackupCodeThatBackupCodeDidNot()
    #expect(page.spoken.contains("\(used) · \(wrong)") && heard.said == ["\(used) \(wrong)"], "\(heard.said)")
    model.state.code = Secret(Cast.backupCodes[0])
    await page.settle()
    #expect(page.spoken.contains(wrong))
  }

  @Test func theGapsStayUntilTheyAreClosed() async throws {
    let heard = Heard(), model = Played<AddedState, AddedAction>(AddedState(instance: Cast.midgard.host, handle: "ada", deviceName: "x", restored: Progress(done: 3, total: 10))), page = await Hosted(AddedState.screen(model), heard: heard)
    #expect(page.spoken.contains(Words.b3YouCanStartNowOlder()))
    model.state.restored = Progress(done: 10, total: 10)
    await page.settle()
    #expect(!page.spoken.contains(Words.b3YouCanStartNowOlder()), "all of it is here")
    (model.state.restored, model.state.hasGaps) = (nil, true)
    await page.settle()
    #expect(heard.said == [Words.restoreDone(), Words.restoreGaps()])
    try await page.press("Close")
    #expect(model.sent == [.closeHistory])
  }

  private func put(_ cursor: Int, in field: UITextField) throws {
    let place = try #require(field.position(from: field.beginningOfDocument, offset: cursor))
    field.selectedTextRange = field.textRange(from: place, to: place)
  }

  /// "Look at group 6": whoever types the right letter before taking the wrong one out may not lose the end of the key.
  @Test func aWholeKeyTakesNoMore() async throws {
    let whole = Cast.Secrets.recoveryKey, model = Played(AddDeviceState(instance: Cast.midgard.host, handle: "ada", key: Secret(whole))) { (state: AddDeviceState, action: AddDeviceAction) in
      var next = state
      if case .edit(let key) = action { next.key = key }
      return next
    }
    let hosted = await Hosted(AddDeviceState.screen(model)), field = try #require(hosted.views(UITextField.self).first)
    field.becomeFirstResponder()
    for cursor in [0, 20, whole.count] {
      try put(cursor, in: field)
      field.insertText("Z")
      let now = try field.offset(from: field.beginningOfDocument, to: #require(field.selectedTextRange).start)
      #expect(field.text == whole && now == cursor, "at \(cursor): \(field.text ?? "") at \(now)")
    }
    #expect(model.sent.isEmpty)
    // Two changes before the screen is drawn again: both arrive.
    try put(whole.count, in: field)
    field.deleteBackward()
    field.insertText(String(whole.suffix(1)))
    #expect(model.state.key.text == whole && model.sent.count == 2)
  }

  @Test func nextGoesFromTheNameToThePassword() async throws {
    let hosted = try await Hosted.open("SignIn"), fields = hosted.views(UITextField.self)
    let name = try #require(fields.first)
    name.becomeFirstResponder()
    _ = name.delegate?.textFieldShouldReturn?(name)
    #expect(fields.last?.isFirstResponder == true)
  }

  /// The third way in is quieter than the others, and on one line as it is drawn.
  @Test func theIdentityProvidersButtonHasOneLine() async throws {
    let hosted = try await Hosted.open("SignIn")
    #expect(try hosted.stop(Words.factorSigninOidcSubmit()).frame.height == Sizes.touchTarget)
  }

  /// While something is under way nothing else can be started, not even the same thing again.
  @Test func whileBusyNothingElseStarts() async throws {
    let host = Cast.midgard.host
    func on(_ hosted: Hosted) -> [String] { hosted.stops.filter { $0.traits.contains(.button) && !$0.traits.contains(.notEnabled) }.map(\.label) }
    let rows = [InstanceRow(id: "1", host: host, handle: "ada")]
    #expect(on(await Hosted(StartState.screen(Played<StartState, StartAction>(StartState(instances: rows, checking: true, checkedHost: host))))) == [])
    for problem in [SignInProblem.passkeyClosed, .noSecondFactor, .connectionDropped] {
      let left = on(await Hosted(SignInState.screen(Played<SignInState, SignInAction>(SignInState(instance: host, name: "ada", problem: problem, busy: true)))))
      #expect(!left.contains(Words.a5Continue()) && !left.contains(Words.j1TryAgain()) && !left.contains(Words.factorSigninUsePasskey()), "\(problem): \(left)")
    }
    #expect(!on(await Hosted(CodeState.screen(Played<CodeState, CodeAction>(CodeState(instance: host, handle: "ada", busy: true))))).contains(Words.factorSigninUseBackup()))
  }

  /// "Verify" waits for the last digit, and a tap that comes while the code is on its way sends it only once.
  @Test func verifyWaitsForSixDigitsAndIsSentOnce() async throws {
    let model = Played(CodeState(instance: Cast.midgard.host, handle: "ada", code: Secret("12345"))) { (state: CodeState, action: CodeAction) in
      var next = state
      if action == .verify { next.busy = true }
      return next
    }
    let hosted = await Hosted(CodeState.screen(model))
    #expect(try hosted.stop(Words.signinTotpSubmit()).traits.contains(.notEnabled))
    model.state.code = Secret("123456")
    await hosted.settle()
    let button = try hosted.stop(Words.signinTotpSubmit())
    #expect(!button.traits.contains(.notEnabled))
    _ = button.element.accessibilityActivate()
    _ = button.element.accessibilityActivate() // before the screen is drawn again
    #expect(model.sent == [.verify])
  }

  /// The keyboard stays while something is under way: the field is still in use afterwards, and takes nothing in between.
  @Test func aFieldInUseStaysInUseWhileBusy() async throws {
    let model = Played(CodeState(instance: Cast.midgard.host, handle: "ada", code: Secret("123456"))) { (state: CodeState, action: CodeAction) in
      var next = state
      if case .edit(let code) = action { next.code = code }
      return next
    }
    let hosted = await Hosted(CodeState.screen(model)), field = try #require(hosted.views(UITextField.self).first)
    field.becomeFirstResponder()
    await hosted.settle()
    model.state.busy = true
    await hosted.settle()
    #expect(field.isFirstResponder, "while busy")
    field.deleteBackward()
    await hosted.settle()
    #expect(field.text == "123456" && model.sent.isEmpty, "\(field.text ?? "") \(model.sent)")
    #expect(field.accessibilityTraits.contains(.notEnabled), "it is said to take nothing")
    model.state.busy = false
    await hosted.settle()
    #expect(field.isFirstResponder, "afterwards")
    field.deleteBackward()
    #expect(model.state.code.text == "12345")
  }

  /// In the app switcher and on a screen that is recorded or mirrored, nobody reads the code or the key.
  @Test func aPageWithASecretIsCovered() async throws {
    func view(_ id: String, _ phase: ScenePhase, captured: Bool) async throws -> Picture {
      guard case .found(let screen) = screen(of: try #require(Fixtures.named(id)).model()) else { throw Hosted.NoScreen(id: id) }
      return Picture(await Hosted(screen.environment(\.scenePhase, phase).environment(\.isSceneCaptured, captured)))
    }
    for id in ["SignInCode", "AddDevice"] {
      #expect(try await view(id, .active, captured: false).colours > 20, "\(id) is seen")
      for (phase, captured) in [(ScenePhase.inactive, false), (.background, false), (.active, true)] {
        #expect(try await view(id, phase, captured: captured).colours == 1, "\(id) \(phase) \(captured)")
      }
    }
  }

  @Test func theKeyboardLearnsNothingOfAKey() async throws {
    let field = try #require(try await Hosted.open("AddDevice").views(UITextField.self).first)
    #expect(field.inlinePredictionType == .no && field.writingToolsBehavior == .none && field.autocorrectionType == .no)
  }

  @Test func theInstanceAndTheAccountAreNamedWithoutBeingTyped() async throws {
    let host = Cast.midgard.host
    #expect(await Hosted(StartState.screen(Played<StartState, StartAction>(StartState(invite: Secret("x"), checking: true, checkedHost: host)))).spoken.contains(Words.a1CheckingHost(host: host)))
    let spoken = await Hosted(SignInState.screen(Played<SignInState, SignInAction>(SignInState(instance: host, handle: "ada", problem: .noRecoveryData)))).spoken
    #expect(spoken.contains(Words.a2HandleOnInstance(handle: "@ada", instance: host)), "\(spoken)")
  }

  @Test func aProblemIsAnnouncedWhenItComesAndWhenItBecomesAnother() async throws {
    let heard = Heard(), model = Played<AddDeviceState, AddDeviceAction>(AddDeviceState(instance: Cast.midgard.host, handle: "ada", problem: .tooShort))
    let hosted = await Hosted(AddDeviceState.screen(model), heard: heard)
    model.state.problem = .backupCodeTyped
    await hosted.settle()
    #expect(heard.said == [Words.signinErrorKeyLength(), Words.signInKeyIsBackupCode()])
    // A countdown is one announcement, not one each second.
    let waiting = Heard(), signIn = Played<SignInState, SignInAction>(SignInState(instance: Cast.midgard.host, problem: .tooManyTries(seconds: 42)))
    let counting = await Hosted(SignInState.screen(signIn), heard: waiting)
    signIn.state.problem = .tooManyTries(seconds: 41)
    await counting.settle()
    #expect(waiting.said == [Words.signinErrorTooMany(seconds: 42)])
  }

  @Test func theConnectionIsAnnouncedWhenItGoesAndWhenItIsBack() async throws {
    let heard = Heard(), model = Played<HomeState, HomeAction>(HomeState(server: nil, rows: .ready([])))
    let hosted = await Hosted(HomeState.screen(model), heard: heard)
    for line in [ConnectionLine.offline, .connecting(node: "one"), .catchingUp, nil] {
      model.state.connection = line
      await hosted.settle()
    }
    #expect(heard.said == [Words.navLinkOffline(), Words.s413Connected()])
  }

  /// A screen reader presses a button without a finger. Rows and cards put their parts together by hand, which could lose that.
  @Test func aRowCanBePressedWithoutAFinger() async throws {
    let channel = ChannelRow(id: "a", name: "general"), voice = VoiceRow(id: "b", name: "Lounge"), category = CategoryRow(id: "c", name: "Raids", shown: 0, total: 0)
    let home = Played<HomeState, HomeAction>(HomeState(server: ServerHead(id: "1", name: "Midgard", online: 1, inVoice: 0), rows: .ready([.channel(channel), .voice(voice), .category(category)])))
    let hosted = await Hosted(HomeState.screen(home))
    for stop in hosted.stops where stop.traits.contains(.button) { _ = stop.element.accessibilityActivate() }
    #expect(home.sent.starts(with: [.openServers, .search, .openChannel(id: "a"), .openVoice(id: "b"), .toggleCategory(id: "c")]), "\(home.sent)")
    let factor = await Hosted(SignInState.screen(Played<SignInState, SignInAction>(SignInState(instance: "x", name: "ada", problem: .noSecondFactor))))
    _ = try factor.stop(Words.factorChoosePasskey()).element.accessibilityActivate()
    await factor.settle()
    #expect(try factor.stop(Words.factorChoosePasskey()).traits.contains(.selected))
  }

  /// What a field says when it is empty: its label, not only what stands in it as an example.
  @Test func everyFieldHasItsLabel() async throws {
    let start = await Hosted(StartState.screen(Played<StartState, StartAction>(StartState())))
    #expect(start.views(UITextField.self).map(\.accessibilityLabel) == ["Invite link", "Instance address"])
    let signIn = await Hosted(SignInState.screen(Played<SignInState, SignInAction>(SignInState(instance: Cast.midgard.host))))
    #expect(signIn.views(UITextField.self).map(\.accessibilityLabel) == ["Username", "Password"])
    #expect(signIn.views(UITextField.self).last?.isSecureTextEntry == true)
  }

  @Test(arguments: [SignInProblem.wrongPassword, .tooManyTries(seconds: 42), .passkeyClosed, .passkeyUnknown, .passkeyOfAnotherAccount, .noSecondFactor, .noRecoveryData, .connectionDropped, .accountMayExist])
  func everyProblemIsSaidInWords(problem: SignInProblem) async throws {
    let host = Cast.midgard.host
    let words = switch problem {
    case .wrongPassword: Words.signinErrorLoginFailed()
    case .tooManyTries(let seconds): Words.signinErrorTooMany(seconds: seconds)
    case .passkeyClosed: Words.a2YouClosedTheSignIn()
    case .passkeyUnknown: Words.factorSigninPasskeyUnknown(instance: host)
    case .passkeyOfAnotherAccount: Words.factorSigninPasskeyOtherAccount()
    case .noSecondFactor: Words.factorChooseRequired(instance: host)
    case .noRecoveryData: Words.signinErrorNoBackup(instance: host)
    case .connectionDropped: Words.signinErrorNetwork()
    case .accountMayExist: Words.a3AccountIsUnknown(instance: host)
    }
    let hosted = await Hosted(SignInState.screen(Played<SignInState, SignInAction>(SignInState(instance: host, name: "ada", problem: problem))))
    #expect(hosted.spoken.contains(words), "\(hosted.spoken)")
  }

  // MARK: The recovery key

  private func key(_ key: String = Cast.Secrets.recoveryKey, _ problem: KeyProblem? = nil) async -> Hosted {
    await Hosted(AddDeviceState.screen(Played<AddDeviceState, AddDeviceAction>(AddDeviceState(instance: Cast.midgard.host, handle: "ada", key: Secret(key), problem: problem))))
  }

  /// Capitals would be spelled out, so what is drawn in them is spoken as it is written.
  @Test func capitalsAreOnlyDrawn() async throws {
    #expect(try await Hosted.open("AddDevice").spoken.contains(Words.a2Step1SignInStepNOf(n: 3)))
    #expect(try await Hosted.open("Start").spoken.contains(Words.a1StartYourInstances()))
  }

  @Test func theKeyIsReadGroupByGroup() async throws {
    let groups = AddDeviceState(instance: "", handle: "", key: Secret(Cast.Secrets.recoveryKey)).groups
    let spoken = await key().spoken
    let first = try #require(spoken.firstIndex(of: groups[0]))
    #expect(Array(spoken[first..<min(first + 13, spoken.count)]) == groups)
    #expect(groups.allSatisfy { $0.count == 4 })
  }

  /// Else a reader takes it for something to press.
  @Test(arguments: ["A-2.1", "SI-4.1", "B-1.1"]) func aProblemIsText(id: String) async throws {
    let page = try await Hosted.open(id), wrong = [Words.signinErrorLoginFailed(), Words.signinErrorKeyLength(), Words.signinErrorWrongKey()]
    let line = try #require(page.stops.first { stop in wrong.contains { stop.spoken.hasPrefix($0) } }, "\(page.spoken)")
    #expect(line.element.accessibilityTraits.contains(.staticText))
  }

  @Test func aWrongGroupIsMarkedInWordsToo() async throws {
    let one = await key(Cast.Secrets.recoveryKey, .wrongKey(wrongGroups: [4])).spoken
    #expect(one.contains("\(Words.signinErrorWrongKey()) · Look at group 4."), "\(one)")
    let some = await key(Cast.Secrets.recoveryKey, .wrongKey(wrongGroups: [4, 7])).spoken
    #expect(some.contains("\(Words.signinErrorWrongKey()) · Look at groups 4 and 7."), "\(some)")
    let none = await key(Cast.Secrets.recoveryKey, .wrongKey(wrongGroups: [])).spoken
    #expect(none.contains(Words.signinErrorWrongKey()) && !none.contains { $0.contains("Look at") }, "\(none)")
  }

  @Test func theButtonWaitsForTheWholeKey() async throws {
    func isOff(_ hosted: Hosted) throws -> Bool { try hosted.stop("Add device").traits.contains(.notEnabled) }
    #expect(try isOff(await key(String(Cast.Secrets.recoveryKey.dropLast()))))
    #expect(try !isOff(await key()))
    #expect(try isOff(await key(Cast.Secrets.recoveryKey, .tooManyDevices)))
  }

  // MARK: Home

  private func head(mentions: Int) async -> Hosted {
    let state = HomeState(server: ServerHead(id: "1", name: Cast.midgard.name, online: 4, inVoice: 3, mentionsElsewhere: mentions), rows: .ready([]))
    return await Hosted(HomeState.screen(Played<HomeState, HomeAction>(state)))
  }

  @Test func oneMentionIsNotOneMentions() async throws {
    #expect(await head(mentions: 1).spoken.contains("Midgard Crew. Switch server. 1 mention in other servers"))
    #expect(await head(mentions: 2).spoken.contains("Midgard Crew. Switch server. 2 mentions in other servers"))
    #expect(await head(mentions: 0).spoken.contains("Midgard Crew. Switch server"))
  }

  @Test func aLongChannelNameWrapsAtTheLargestTextAndIsSpokenWhole() async throws {
    let long = Cast.Channels.longName
    func row(_ mark: Mark, _ text: Double) async throws -> CGFloat {
      let state = HomeState(server: nil, rows: .ready([.channel(ChannelRow(id: "long", name: long, mark: mark))]))
      let hosted = await Hosted(HomeState.screen(Played<HomeState, HomeAction>(state)), text: text)
      return try hosted.stop("\(long), channel").frame.height
    }
    let name = DillaUI.`Type`.row.at(largest).line, mark = DillaUI.`Type`.extraSmall.at(largest).line
    let alone = try await row(.none, largest), marked = try await row(.new(3), largest)
    #expect(alone >= 2 * name, "it goes on in the next line: \(alone)")
    #expect(marked >= alone + mark, "the mark is under the name: \(marked) after \(alone)")
    #expect(try await row(.new(3), 1) == Sizes.channelRow, "at the normal size it is one line, with the mark beside it")
  }

  /// Without a connection nobody can be said to speak now; how many there were is still shown.
  @Test func offlineNobodyIsSaidToSpeak() async throws {
    let offline = try await Hosted.open("C-1.2").stop("Lounge, voice channel, 3 in voice")
    #expect(offline.value.isEmpty && (offline.element.accessibilityHint ?? "").isEmpty)
    let live = try await Hosted.open("Main").stop("Lounge, voice channel, 3 in voice")
    #expect(live.value == "Mira · Sam, sharing a screen · Björn, muted", "what lasts, and not who speaks")
  }

  @Test func theTabsStopGrowing() async throws {
    #expect(DillaUI.`Type`.tabLabel.at(largest).size == 15)
    // The bar follows its label and nothing else, so it is as high at every text above the label's largest. Other styles still grow there.
    let full = 1.4
    #expect(DillaUI.`Type`.tabLabel.at(full) == DillaUI.`Type`.tabLabel.at(largest) && DillaUI.`Type`.body.at(full) != DillaUI.`Type`.body.at(largest))
    var heights: [CGFloat] = []
    for text in [full, largest] { heights.append(try await Hosted.open("Tabs:active=home", text: text).stop("Home").frame.height) }
    #expect(heights[0] == heights[1])
  }

  @Test func theTabInUseIsSaid() async throws {
    let hosted = try await Hosted.open("Tabs:active=activity")
    #expect(try hosted.stop("Activity").traits.contains(.selected))
    #expect(try !hosted.stop("Home").traits.contains(.selected))
  }
}
