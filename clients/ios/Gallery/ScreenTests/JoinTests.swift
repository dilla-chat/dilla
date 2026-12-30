import ScreenFixtures
import ScreenModels
import SwiftUI
import Testing
import UIKit

@testable import DillaUI
@testable import Gallery

private let largest = 3.1
private let small = CGSize(width: 360, height: 640)

/// Joining by an invite and making an account. What each page says and in which order is compared in `ListTests`.
@MainActor @Suite(.serialized) struct JoinTests {
  private let host = Host.of(Cast.midgard.host)!
  private let handle = Cast.ada.handle
  private var invited: JoinState { JoinState(invite: Secret(Cast.Invites.raid), host: host, leadsBack: false) }
  private var filled: AccountState { AccountState(instance: host, name: handle, password: Secret(Cast.Secrets.password)) }
  private var shown: RecoveryKeyState { RecoveryKeyState(instance: host, handle: handle, groups: groups.map(Secret.init), saved: true) }
  private var setup: AuthenticatorState { AuthenticatorState(instance: host, handle: handle, setupKey: Secret(Cast.Secrets.setupKey), digits: Secret("481204")) }
  private var sheet: JoinServerState { JoinServerState(invite: Secret(Cast.Invites.vanaheim), instance: host, handle: handle) }
  private var groups: [String] { AddDeviceState(instance: "", handle: "", key: Secret(Cast.Secrets.recoveryKey)).groups }

  private let nameIsTaken = "The name @ada is taken on chat.midgard.example."
  private let keepIt = "I saved my recovery key somewhere safe", unknown = "Dilla does not know yet whether your account was made. Keep your recovery key, and ask chat.midgard.example again."

  private func played<State: ScreenState>(_ state: State) -> Played<State, State.Action> { Played(state) }
  private func open<State: ScreenState>(_ state: State, text: Double = 1) async -> Hosted { await Hosted(State.screen(played(state)), text: text) }
  private func open(_ sheet: JoinServerState) async -> (Hosted, Played<InviteOverHome, InviteOverHomeAction>) {
    let model = played(InviteOverHome(home: HomeState(server: nil, rows: .ready([])), invite: sheet))
    return (await Hosted(InviteOverHome.screen(model)), model)
  }

  // MARK: A new page

  /// The title is spoken and read on from, and the page stands at its top, also at the largest text.
  @Test func aNewPageStartsAtItsTitle() async throws {
    let reader = Reader(), page = try await Hosted.open("A-5.1", text: largest, size: small, reader: reader)
    #expect(reader.moves.map { $0?.accessibilityLabel } == ["Agree to the terms"])
    try await page.scroll(to: page.stop("Continue").frame)
    #expect(try page.stop("Back").frame.maxY < 0, "it was moved")
    try await page.press("Continue")
    #expect(reader.moves.map { $0?.accessibilityLabel } == ["Agree to the terms", "Create your account"])
    #expect(try page.free.contains(page.stop("Back").frame), "it begins at its top")
    #expect(try reader.moves.last??.accessibilityFrame == page.stop("Create your account").frame, "the title that is on the screen")
  }

  @Test(arguments: (Fixtures.of(.join) + Fixtures.of(.signin)).map(\.id).filter { id in !["A-7", "C-6", "States-C-6", "Main", "Tabs", "410", "C-1"].contains { id.hasPrefix($0) } && !id.contains(":state=forget") }) func everyPageIsReadFromItsTitle(id: String) async throws {
    let reader = Reader(), page = try await Hosted.open(id, reader: reader), title = try #require(page.stops.first { $0.traits.contains(.header) }).label
    #expect(reader.moves.map { $0?.accessibilityLabel } == [title])
  }

  /// A turned phone shows the same page, and so does one on which something went wrong. Without a reader nobody is moved.
  @Test func theSamePageMovesNobody() async throws {
    let reader = Reader(), model = played(filled), page = await Hosted(AccountState.screen(model), reader: reader)
    page.window.frame.size = CGSize(width: 844, height: 390)
    await page.settle()
    model.state.nameProblem = .taken
    model.state.failure = .detailsRefused
    await page.settle()
    #expect(reader.moves.count == 1)
    let nobody = Reader()
    _ = try await Hosted.open("Account", reader: nobody, isReadOut: false)
    #expect(nobody.moves.isEmpty)
  }

  // MARK: The invite

  /// Whole, over as many lines as it needs, before anything is sent there.
  @Test func theHostIsShownWhole() async throws {
    let long = "xn--pple-43d.a-very-long-name-that-goes-on-and-on-and-on.chat.example"
    var state = invited
    state.host = Host.of(long)
    let model = played(state), page = await Hosted(JoinState.screen(model), text: largest, size: small)
    let question = try page.stop("Connect to \(long)?")
    #expect(question.frame.height >= 4 * DillaUI.`Type`.row.at(largest).line && question.frame.maxX <= small.width, "\(question.frame)")
    #expect(model.sent.isEmpty)
  }

  @Test func withoutAHostThereIsNothingToConnectTo() async throws {
    var state = invited
    state.host = nil
    let model = played(state), page = await Hosted(JoinState.screen(model)), field = try #require(page.views(UITextField.self).first)
    #expect(try page.isOff("Connect"))
    _ = field.delegate?.textFieldShouldReturn?(field)
    #expect(model.sent.isEmpty && !page.spoken.contains { $0.hasPrefix("Connect to") })
    state.host = host
    state.known = true
    #expect(!(await open(state)).spoken.contains { $0.hasPrefix("Connect to") }, "this phone is there already")
  }

  @Test func anInviteTurnsNothingRound() async throws {
    var state = invited
    state.invite = Secret("https://chat.\u{202E}example\u{7}/i/a")
    let model = played(state), page = await Hosted(JoinState.screen(model)), field = try #require(page.views(UITextField.self).first)
    #expect(field.text == "https://chat.example/i/a")
    field.selectAll(nil)
    field.insertText("https://\u{2066}b.example\u{2069}/i/b")
    #expect(model.sent == [.edit(Secret("https://b.example/i/b"))])
    // A password is what was typed.
    var account = filled
    account.password = Secret("")
    let typed = played(account), second = await Hosted(AccountState.screen(typed)), password = try #require(second.views(UITextField.self).last)
    password.insertText("a\u{200F}b")
    #expect(typed.sent == [.editPassword(Secret("a\u{200F}b"))])
  }

  // MARK: The account

  @Test func everyRefusalHasItsWords() async throws {
    let cases: [(String, Bool, (inout AccountState) -> Void)] = [
      ("Use 3 to 32 characters: a–z, 0–9, dot, underscore or hyphen, with no dot at the start or end.", true, { $0.nameProblem = .againstTheRule }),
      ("Too many attempts from this network. Try again in 42 s.", true, { $0.failure = .tooManyTries(seconds: 42) }),
      ("Too many attempts from this network. Wait a few minutes, then try again.", false, { $0.failure = .tooManyTries(seconds: nil) }),
      ("chat.midgard.example did not accept these details. Check the username and the password.", false, { $0.failure = .detailsRefused }),
      ("The account could not be created (E_STORE). Try again.", false, { $0.failure = .failed(code: "E_STORE") }),
      ("That didn’t work. Try again.", false, { $0.failure = .failed(code: "E_\u{202E}CLOSED") }),
      (Words.onboardingErrorOtherInstance(), false, { $0.failure = .otherInstance }),
      ("The connection dropped. Check it and try again.", true, { $0.failure = .connectionDropped }),
    ]
    for (words, isOff, change) in cases {
      var state = filled
      change(&state)
      let page = await open(state)
      #expect(page.spoken.contains(words), "\(page.spoken)")
      #expect(try page.isOff("Create account") == isOff, "\(words)")
      #expect(page.views(UITextField.self).map(\.text) == [handle, Cast.Secrets.password], "nothing typed is lost")
      #expect(!page.spoken.contains("Already have an account? Sign in"))
    }
  }

  @Test func onlyTheKeysAreMadeHere() async throws {
    var state = filled
    state.busy = true
    #expect(try (await open(state)).isOff("Making your keys"))
  }

  @Test func theTermsMakeAStepMore() async throws {
    func step(_ page: Hosted) -> String { page.spoken.first { $0.contains("step") } ?? "" }
    var account = filled, key = shown, codes = BackupCodesState(instance: host, handle: handle, codes: [])
    #expect(step(await open(account)) == "New account · step 2 of 6")
    account.terms = Terms()
    #expect(step(await open(account)) == "New account · step 2 of 7")
    account.terms = Terms(ticked: true, done: true)
    #expect(step(await open(account)) == "New account · step 3 of 7")
    (key.withTerms, codes.withTerms) = (true, true)
    #expect(step(await open(key)) == "New account · step 4 of 7")
    #expect(step(await open(codes)) == "New account · step 7 of 7")
    #expect(step(await open(JoinState(invite: Secret(""), host: host, withTerms: true))) == "New account · step 1 of 7")
  }

  @Test func theTermsWaitForTheTick() async throws {
    let page = try await Hosted.open("A-5.1")
    try await page.press("I agree to both")
    #expect(try page.isOff("Continue"))
    try await page.press("I agree to both")
    #expect(try !page.isOff("Continue"))
  }

  /// The one that comes first has the cursor and is not talked over; the other one waits.
  @Test func theFirstWrongFieldHasTheCursor() async throws {
    let heard = Heard()
    var answer: (NameProblem?, Bool) = (.taken, true)
    let model = Played(filled) { (state: AccountState, action: AccountAction) in
      var next = state
      if action == .create { (next.nameProblem, next.passwordTooShort) = answer }
      return next
    }
    let page = await Hosted(AccountState.screen(model), text: largest, size: small, heard: heard)
    try await page.press("Create account")
    await page.settle()
    let fields = page.views(UITextField.self)
    #expect(fields.map(\.isFirstResponder) == [true, false])
    #expect(page.free.contains(fields[0].convert(fields[0].bounds, to: nil)), "it is in sight")
    #expect(zip(heard.said, heard.turns).map { "\($0): \($1)" } == ["That username is taken. Try another.: first", "Use at least 12 characters.: after"])
    fields[0].resignFirstResponder()
    (model.state.nameProblem, model.state.passwordTooShort) = (nil, false)
    await page.settle()
    answer = (nil, true)
    try await page.press("Create account")
    await page.settle()
    #expect(fields.map(\.isFirstResponder) == [false, true])
  }

  /// A reader spells what is typed out loud, except where a field is marked as secret. The mark stays when the page changes around it.
  @Test(arguments: ["Account", "SignIn"]) func aPasswordStaysMarkedAsSecret(id: String) async throws {
    let plain = UITextField(), secret = UITextField()
    secret.isSecureTextEntry = true
    let mark = secret.accessibilityTraits.subtracting(plain.accessibilityTraits)
    #expect(!mark.isEmpty)
    var start = filled
    start.password = Secret("short")
    let page: Hosted
    if id == "Account" {
      page = await Hosted(AccountState.screen(Played(start) { (state: AccountState, action: AccountAction) in
        var next = state
        if action == .create { next.passwordTooShort = true }
        return next
      }))
    } else {
      page = await Hosted(SignInState.screen(Played(SignInState(instance: Cast.midgard.host, handle: "ada", password: Secret("short"))) { (state: SignInState, action: SignInAction) in
        var next = state
        if action == .signIn { next.problem = .wrongPassword }
        return next
      }))
    }
    let field = try #require(page.views(UITextField.self).last)
    #expect(field.isSecureTextEntry && field.accessibilityTraits.isSuperset(of: mark))
    field.becomeFirstResponder()
    await page.settle()
    _ = field.delegate?.textFieldShouldReturn?(field)
    await page.settle(frames: 12)
    #expect(field.isSecureTextEntry && field.accessibilityTraits.isSuperset(of: mark))
  }

  /// Someone who comes back from the key has asked for nothing here yet.
  @Test func whoOnlyComesHereKeepsTheKeyboardAway() async throws {
    let page = try await Hosted.open("Account:state=void")
    #expect(page.views(UITextField.self).allSatisfy { !$0.isFirstResponder })
    let over = try await Hosted.open("C-6.1")
    #expect(over.views(UITextField.self).allSatisfy { !$0.isFirstResponder }, "the sheet opens without it too")
  }

  @Test func aPasswordManagerCanFillAndTheKeyboardLearnsNothing() async throws {
    let fields = try await Hosted.open("Account").views(UITextField.self)
    #expect(fields.map(\.textContentType) == [.username, .newPassword] && fields.last?.isSecureTextEntry == true)
    for id in ["Join", "Account", "Code", "C-6.1"] {
      for field in try await Hosted.open(id).views(UITextField.self) {
        #expect(field.autocorrectionType == .no && field.spellCheckingType == .no && field.inlinePredictionType == .no && field.autocapitalizationType == .none && field.writingToolsBehavior == .none, "\(id)")
      }
    }
  }

  // MARK: The recovery key

  /// The account is asked for here, so everything that can come of that is said here.
  @Test func theAccountIsMadeAtTheKey() async throws {
    var state = shown
    state.busy = true
    let making = await open(state)
    #expect(try making.isOff("Creating account…") && making.isOff(keepIt) && making.stop(keepIt).value == "On")
    (state.busy, state.failure) = (false, .connectionDropped)
    let model = played(state), dropped = await Hosted(RecoveryKeyState.screen(model))
    #expect(try dropped.isOff("I saved it") && dropped.isOff(keepIt))
    try await dropped.press("Try again")
    #expect(model.sent == [.continue])
    state.failure = .tooManyTries(seconds: 42)
    let waiting = await open(state)
    #expect(try waiting.isOff("I saved it") && waiting.spoken.contains("Too many attempts from this network. Try again in 42 s."))
  }

  /// An account may be there that only this key opens. So nothing says that there is none, and the key stays in sight.
  @Test func aLostAnswerIsNotTakenForNo() async throws {
    var state = shown
    state.held = .unsure
    let model = played(state), page = await Hosted(RecoveryKeyState.screen(model))
    saysOnlyThat(page)
    #expect(page.spoken.filter { $0.count == 4 } == groups)
    #expect(try page.isOff("I saved it"))
    try await page.press("Try again")
    #expect(model.sent == [.continue])
    // It is asked for, and not made once more.
    model.state.busy = true
    await page.settle()
    saysOnlyThat(page)
    #expect(try page.isOff("I saved it") && page.stop("I saved it").value == "checking with the server…")
    #expect(!page.spoken.contains("Try again") && !page.spoken.contains("Creating account…"))

    let start = played(StartState(unfinished: .unknown(instance: host, asking: false))), first = await Hosted(StartState.screen(start))
    saysOnlyThat(first)
    try await first.press("Try again")
    #expect(start.sent == [.askAgain])
    start.state.unfinished = .unknown(instance: host, asking: true)
    await first.settle()
    saysOnlyThat(first)
    #expect(!first.spoken.contains("Try again"))
    start.state.unfinished = .unknown(instance: host, asking: false)
    await first.settle()
    try await first.press("Forget this device")
    #expect(start.sent == [.askAgain, .forgetDevice], "that only asks")
    #expect(try await !Hosted.open("Start:state=noaccount").spoken.contains("Forget this device"))
  }

  private func saysOnlyThat(_ page: Hosted, times: Int = 1) {
    #expect(page.spoken.filter { $0 == unknown }.count == times, "\(page.spoken)")
    #expect(!page.spoken.contains { $0.contains("Throw away") || $0.contains("not made") || $0.contains("No account") }, "\(page.spoken)")
  }

  /// A connection that drops on the next try, too many tries and their clock, and a name that is taken now: none of them says that the
  /// first try made no account.
  @Test func whatGoesWrongAfterALostAnswerIsNoNo() async throws {
    var asked = shown
    asked.busy = true
    func after(_ next: AccountAnswer?) -> RecoveryKeyState {
      var state = asked
      for answer in [.lost, next].compactMap(\.self) {
        if case .stays(let kept) = state.asked.after(answer, held: .unsure) { state = kept } else { Issue.record("\(answer) left the page") }
      }
      return state
    }
    let taken = AccountAnswer.refused(.nameTaken)
    let cases: [(AccountAnswer?, String?, Bool)] = [
      (.notSent, "The connection dropped. Check it and try again.", true), (.tooManyTries(seconds: 1), "Too many attempts from this network. Try again in 1 s.", false),
      (.tooManyTries(seconds: nil), "Too many attempts from this network. Wait a few minutes, then try again.", true), (taken, nameIsTaken, true),
      (.refused(.detailsRefused), "chat.midgard.example did not accept the username or the password.", true), (.refused(.inviteInvalid), Words.joinErrorInvalid(), true), (.refused(.noNewAccounts), Words.onboardingClosedTitle(instance: host.shown), true),
      (.otherInstance, Words.a3OtherInstanceForget(), true), (.failed(code: "E_STORE"), Words.settingsErrorOther(code: "E_STORE"), true), (.failed(code: "Call me"), "That didn’t work. Try again.", true),
    ]
    for (answer, words, mayTry) in cases {
      let model = played(after(answer)), page = await Hosted(RecoveryKeyState.screen(model))
      saysOnlyThat(page)
      #expect(page.spoken.filter { $0.count == 4 } == groups, "the key stays in sight")
      #expect(try page.isOff(keepIt) && page.stop(keepIt).value == "On" && page.isOff("I saved it"), "\(String(describing: answer))")
      if let words { #expect(page.spoken.contains(words), "\(page.spoken)") }
      #expect(page.spoken.filter { $0 == "Try again" }.count == (mayTry ? 1 : 0), "\(String(describing: answer))")
      // The clock has run out.
      model.state.failure = nil
      await page.settle()
      saysOnlyThat(page)
      try await page.press("Try again")
      #expect(model.sent == [.continue])
    }
  }

  /// A second key would take the place of the first.
  @Test func noOtherPageBeginsASecondAccount() async throws {
    let start = played(StartState(invite: Secret(Cast.Invites.raid), address: host.shown, unfinished: .unknown(instance: host, asking: false), inviteHost: host)), first = await Hosted(StartState.screen(start))
    saysOnlyThat(first, times: 2)
    #expect(try first.isOff("Connect"))
    for field in first.views(UITextField.self) { _ = field.delegate?.textFieldShouldReturn?(field) }
    #expect(start.sent.isEmpty)
    start.state.inviteHost = Host.of("dilla.example")
    await first.settle()
    saysOnlyThat(first)
    try await first.press("Connect")
    #expect(start.sent == [.connect])

    let join = played(JoinState(invite: Secret(Cast.Invites.raid), host: host, problem: .accountMayExist)), page = await Hosted(JoinState.screen(join))
    saysOnlyThat(page)
    #expect(!page.spoken.contains("Connect"))
    try await page.press("Already have an account? Sign in")
    try await page.press("Use another instance")
    #expect(join.sent == [.signIn, .useAnotherInstance])

    let signIn = played(SignInState(instance: host.shown)), second = await Hosted(SignInState.screen(signIn)), create = "Have an invite? Create an account"
    #expect(second.spoken.contains(create))
    signIn.state.accountMayExist = true
    await second.settle()
    #expect(try !second.spoken.contains(create) && !second.isOff("Continue"))
  }

  /// The account may be there, and is lost for good with this: so Keep is the main answer, and nothing says that there is none.
  @Test func aSignUpIsForgottenOnlyAfterAQuestion() async throws {
    let model = Played(StartState(address: host.shown, unfinished: .unknown(instance: host))) { (state: StartState, action: StartAction) in
      var next = state
      if action == .forgetDevice || action == .keepSignUp { next.unfinished = .unknown(instance: host, forget: action == .forgetDevice ? .asked : nil) }
      if action == .forgetSignUp { next.unfinished = nil }
      return next
    }
    let page = await Hosted(StartState.screen(model)), question = ["Forget this sign-up?", Words.a3ForgetSignUpText(), "Keep", "Forget"]
    try await page.press("Forget this device")
    #expect(page.spoken == question, "nothing behind it is reached")
    #expect(!page.spoken.contains { $0.contains("recovery key") || $0.contains("not made") }, "that key does not bring the account back")
    try await page.press("Keep")
    saysOnlyThat(page)
    try await page.press("Forget this device")
    let forget = try page.stop("Forget").element
    try await page.press("Forget")
    #expect(!page.spoken.contains(unknown) && !page.spoken.contains(Words.a3NoAccountStartOver()) && page.spoken.contains("Connect"))
    #expect(model.sent == [.forgetDevice, .keepSignUp, .forgetDevice, .forgetSignUp])
    // The instance answers while the question is open. The sheet that leaves still takes a finger.
    model.state.unfinished = .noAccount
    _ = forget.accessibilityActivate()
    #expect(model.sent.count == 4 && model.state.unfinished == .noAccount)
  }

  /// While it is under way nothing takes it back, and after a failure all is still there: the question stays, on each of its three pages.
  @Test(arguments: ["Start", "RecoveryKey", "SecondFactor"]) func theQuestionStaysUntilItHasWorked(place: String) async throws {
    let heard = Heard(), title = "Forget this sign-up?", isMade = place == "SecondFactor", text = isMade ? Words.a3ForgetMadeSignUpText() : Words.a3ForgetSignUpText()
    let set: (Forget?) -> Void, sent: () -> [String], page: Hosted
    switch place {
    case "Start":
      let model = played(StartState(unfinished: .unknown(instance: host, forget: .asked)))
      (set, sent) = ({ model.state.unfinished = .unknown(instance: host, forget: $0) }, { model.sent.map { $0 == .forgetSignUp ? "forgetSignUp" : $0 == .keepSignUp ? "keepSignUp" : "" } })
      page = await Hosted(StartState.screen(model), heard: heard)
    case "RecoveryKey":
      var state = shown
      (state.held, state.forget) = (.unsure, .asked)
      let model = played(state)
      (set, sent) = ({ model.state.forget = $0 }, { model.sent.map { "\($0)" } })
      page = await Hosted(RecoveryKeyState.screen(model), heard: heard)
    default:
      let model = played(FactorState(instance: host, handle: handle, passkeyPossible: true, forget: .asked))
      (set, sent) = ({ model.state.forget = $0 }, { model.sent.map { "\($0)" } })
      page = await Hosted(FactorState.screen(model), heard: heard)
    }
    #expect(page.spoken == [title, text, "Keep", "Forget"])
    set(.running)
    await page.settle()
    #expect(try page.spoken == [title, text, "Keep", "Removing…"] && page.isOff("Keep") && page.isOff("Removing…"))
    _ = page.escape()
    #expect(sent().isEmpty, "nothing closes it")
    for (forget, words) in [(Forget.connectionDropped, "The connection dropped. Check it and try again."), (.keyKept, "This phone could not delete the key of chat.midgard.example, so nothing was removed. Try again."), (.failed(code: "E_STORE"), Words.settingsErrorOther(code: "E_STORE")), (.failed(code: "Call me"), "That didn’t work. Try again.")] {
      set(forget)
      await page.settle()
      #expect(page.spoken == [title, text, words, "Keep", "Try again"])
      #expect(heard.said.last == words, "it is said when it comes")
    }
    try await page.press("Try again")
    try await page.press("Keep")
    #expect(sent().map { $0.contains("forgetSignUp") } == [true, false] && sent().last?.contains("keepSignUp") == true)
    #expect(page.escape() && sent().count == 3)
  }

  /// From a failure with nothing in doubt a person can start over, and it is not asked.
  @Test func aFailureHasAWayOut() async throws {
    for (failure, isOff) in [(AccountFailure.connectionDropped, true), (.otherInstance, false), (.failed(code: "E_STORE"), false), (.tooManyTries(seconds: 42), true)] {
      var state = shown
      state.failure = failure
      let model = played(state), page = await Hosted(RecoveryKeyState.screen(model))
      #expect(try page.isOff("I saved it") == isOff && !page.spoken.contains("Forget this device"))
      try await page.press("Start over")
      #expect(model.sent == [.startOver], "\(failure)")
    }
    for id in ["RecoveryKey", "RecoveryKey:state=making"] { #expect(try await !Hosted.open(id).spoken.contains("Start over")) }
  }

  /// From the press on: `held()` is asked, and what follows takes a while.
  @Test func startOverIsPressedOnce() async throws {
    for failure: AccountFailure in [.otherInstance, .connectionDropped, .failed(code: "E_STORE")] {
      var state = shown
      state.failure = failure
      let model = Played(state) { (state: RecoveryKeyState, action: RecoveryKeyAction) in action == .startOver ? state.startingOver : state }
      let page = await Hosted(RecoveryKeyState.screen(model))
      try await page.press("Start over")
      #expect(try page.isOff("Start over") && page.isOff("I saved it"), "\(failure)")
      #expect(!page.spoken.contains("Try again") && !page.spoken.contains("Creating account…"), "\(page.spoken)")
      for label in ["Start over", "I saved it"] { _ = try page.stop(label).element.accessibilityActivate() }
      #expect(model.sent == [.startOver], "\(failure)")
    }
  }

  /// Else a person asks for ever, and nobody tells them that there is nothing left to ask.
  @Test func startSaysWhyAskingCameToNothing() async throws {
    let another = "There is another Dilla instance at this address now. The account you started cannot be finished here. If the change is permanent, forget this device."
    let all: [(AccountFailure, String)] = [
      (.otherInstance, another), (.connectionDropped, "The connection dropped. Check it and try again."), (.failed(code: "E_STORE"), "That did not work (E_STORE). Try again."),
      (.failed(code: "Call me"), "That didn’t work. Try again."), (.tooManyTries(seconds: nil), Words.onboardingErrorRateLimitedNoWait()), (.tooManyTries(seconds: 42), Words.onboardingErrorRateLimited(seconds: 42)),
    ]
    for (failure, words) in all {
      for isMade in [false, true] {
        let model = played(StartState(unfinished: .unknown(instance: host, isMade: isMade, failure: failure))), page = await Hosted(StartState.screen(model))
        let waits = failure == .tooManyTries(seconds: 42), doubt = isMade ? Words.a3AccountIsNotFinished() : unknown
        #expect(page.spoken.filter { $0 == words }.count == 1 && page.spoken.contains(doubt), "\(page.spoken)")
        #expect(page.spoken.filter { $0 == "Try again" }.count == (waits ? 0 : 1), "\(failure)")
        if !waits { try await page.press("Try again") }
        try await page.press("Forget this device")
        #expect(model.sent == (waits ? [.forgetDevice] : [.askAgain, .forgetDevice]))
      }
    }
  }

  /// The account is there for certain, and only not finished. Every page says so, and none that nobody knows.
  @Test func anAccountThatWasMadeIsSaidToBe() async throws {
    var key = shown
    key.held = .unfinished
    let made = "Your account was made, but it is not finished yet. Keep your recovery key, and try again."
    let pages = [
      await open(key), await open(StartState(unfinished: .unknown(instance: host, isMade: true))), await open(JoinState(invite: Secret(Cast.Invites.raid), host: host, problem: .accountMayExist, accountIsMade: true)),
      await open(SignInState(instance: host.shown, problem: .accountMayExist, accountMayExist: true, accountIsMade: true)),
    ]
    for page in pages { #expect(page.spoken.filter { $0 == made }.count == 1 && !page.spoken.contains(unknown), "\(page.spoken)") }
    // An invite to the same instance is refused for the same reason, so its field says the same.
    let invited = await open(StartState(invite: Secret(Cast.Invites.raid), unfinished: .unknown(instance: host, isMade: true), inviteHost: host)).spoken
    #expect(invited.filter { $0.contains(made) }.count == 2 && !invited.contains { $0.contains("does not know") }, "\(invited)")
    key.forget = .asked
    for page in [await open(key), await open(StartState(unfinished: .unknown(instance: host, forget: .asked, isMade: true)))] {
      #expect(page.spoken.contains(Words.a3ForgetMadeSignUpText()) && !page.spoken.contains(Words.a3ForgetSignUpText()))
    }
  }

  /// Somebody else signs in where an account may exist: it is said once, and does not stand in the way.
  @Test func anotherNameMaySignIn() async throws {
    let model = played(SignInState(instance: host.shown, name: "mira", password: Secret(Cast.Secrets.password), problem: .accountMayExist, accountMayExist: true)), page = await Hosted(SignInState.screen(model))
    saysOnlyThat(page)
    #expect(!page.spoken.contains("Try again") && !page.spoken.contains("Have an invite? Create an account"))
    for way in ["Continue", "Sign in with a passkey", "Sign in with your identity provider"] { try await page.press(way) }
    #expect(model.sent == [.signIn, .usePasskey, .useIdentityProvider], "every way stays open")
  }

  /// The backup codes come once, with the answer: whoever has gone back by then never sees them.
  @Test func nothingLeadsBackWhileTheCodeIsChecked() async throws {
    var state = setup
    state.busy = true
    let model = played(state), page = await Hosted(AuthenticatorState.screen(model))
    #expect(try page.isOff("Back"))
    model.state.busy = false
    await page.settle()
    try await page.press("Back")
    #expect(model.sent == [.back])
  }

  @Test func theNextStepWaitsForTheTick() async throws {
    for (id, tick, next) in [("RecoveryKey", keepIt, "I saved it"), ("Done", "I saved my backup codes somewhere safe", "Open Dilla")] {
      let page = try await Hosted.open(id)
      #expect(try page.isOff(next), "\(id)")
      try await page.press(tick)
      #expect(try !page.isOff(next), "\(id)")
      try await page.press(tick)
      #expect(try page.isOff(next), "\(id)")
    }
  }

  /// Once, sign by sign, with a stop after each group; and only for someone who listens.
  @Test func theKeyIsReadAloudWhereSomebodyListens() async throws {
    let heard = Heard(), page = try await Hosted.open("RecoveryKey", heard: heard)
    #expect(heard.said.isEmpty, "nobody asked yet")
    let button = try page.stop("Read the recovery key aloud")
    #expect(button.traits.contains(.button))
    try await page.press("Read the recovery key aloud")
    #expect(heard.said == [groups.map { $0.map(String.init).joined(separator: " ") }.joined(separator: ". ")])
    let silent = try await Hosted.open("RecoveryKey", isReadOut: false)
    #expect(!silent.spoken.contains("Read the recovery key aloud") && silent.spoken.filter { $0.count == 4 } == groups)
  }

  /// "0123" is no number.
  @Test func keysAndCodesAreSpelledOut() async throws {
    for (id, texts) in [("RecoveryKey", groups), ("Code", [Cast.Secrets.setupKey]), ("Done", Cast.backupCodes)] {
      let page = try await Hosted.open(id)
      for text in Set(texts) {
        let label = try page.stop(text).element.accessibilityAttributedLabel
        #expect(label?.attribute(.accessibilitySpeechSpellOut, at: 0, effectiveRange: nil) as? Bool == true, "\(id): \(text)")
      }
    }
  }

  /// What is copied, other apps can read.
  @Test func theKeyScreenOffersNoCopy() async throws {
    let page = try await Hosted.open("RecoveryKey")
    #expect(!page.spoken.contains { $0.localizedCaseInsensitiveContains("copy") })
    #expect(page.stops.allSatisfy { ($0.element.accessibilityCustomActions ?? []).isEmpty })
    #expect(page.views(UITextView.self).isEmpty && page.views(UITextField.self).isEmpty)
    func menus(_ view: UIView) -> Int { view.interactions.count { $0 is UIEditMenuInteraction || $0 is UIContextMenuInteraction || $0 is UITextInteraction } + view.subviews.map(menus).reduce(0, +) }
    #expect(menus(page.host.view) == 0)
  }

  @Test func fourGroupsStayInARowAtTheLargestText() async throws {
    let page = try await Hosted.open("RecoveryKey", text: largest, size: small), cells = page.stops.filter { $0.label.count == 4 }
    #expect(Dictionary(grouping: cells) { $0.frame.minY.rounded() }.sorted { $0.key < $1.key }.map(\.value.count) == [4, 4, 4, 1])
    #expect(cells.allSatisfy { $0.frame.height <= DillaUI.`Type`.key.largestLine + 1 && $0.frame.minX >= 0 && $0.frame.maxX <= small.width })
    #expect(DillaUI.`Type`.key.at(largest).size == 25)
  }

  /// In the app switcher and in a recording nobody reads a key or a code. An invite may be seen: people share it.
  @Test func aPageWithASecretIsCoveredAndNoOther() async throws {
    func colours(_ id: String, _ phase: ScenePhase, captured: Bool = false) async throws -> Int {
      guard case .found(let screen) = screen(of: try #require(Fixtures.named(id)).model()) else { throw Hosted.NoScreen(id: id) }
      return Picture(await Hosted(screen.environment(\.scenePhase, phase).environment(\.isSceneCaptured, captured))).colours
    }
    for id in ["RecoveryKey", "RecoveryKey:state=dropped", "RecoveryKey:state=unknown", "Code", "A-6.2", "Done", "SI-1.3", "SI-2.2"] {
      let seen = try await colours(id, .active), away = try await colours(id, .inactive), recorded = try await colours(id, .active, captured: true)
      #expect(seen > 20 && away == 1 && recorded == 1, "\(id): \(seen), \(away), \(recorded)")
    }
    for id in ["Join", "Account", "SecondFactor", "A-5.1", "C-6.1", "SI-2.3"] { #expect(try await colours(id, .inactive) > 20, "\(id)") }
  }

  // MARK: The factor and the code

  @Test func withoutAPasskeyTheAppIsTheOneWay() async throws {
    let model = played(FactorState(instance: host, handle: handle, passkeyPossible: true)), page = await Hosted(FactorState.screen(model))
    try await page.press("Passkey")
    #expect(try page.stop("Passkey").traits.contains(.selected) && !page.stop("Authenticator app").traits.contains(.selected))
    model.state.passkeyPossible = false
    await page.settle()
    #expect(!page.spoken.contains { $0.hasPrefix("Passkey") })
    try await page.press("Continue")
    #expect(model.sent == [.continue(.authenticatorApp)])
  }

  /// The entry has the name that the instance gave it, which holds no port.
  @Test func theEntryIsNamedAsTheInstanceNamedIt() async throws {
    var state = setup
    state.instance = try #require(Host.of("chat.example:8443"))
    state.replacesEarlier = true
    let page = await open(state)
    #expect(page.spoken.contains { $0.contains("added ada@chat.example to") } && page.spoken.contains("chat.example:8443 · @ada"), "\(page.spoken)")
  }

  @Test func aWrongCodeIsSaidAndALostConnectionTriesAgain() async throws {
    var state = setup
    (state.problem, state.digits) = (.wrong, Secret(""))
    let wrong = await open(state)
    #expect(try wrong.spoken.contains("That code did not work. Type a fresh one from your authenticator app.") && wrong.isOff("Verify"))
    (state.problem, state.digits) = (.connectionDropped, Secret("481204"))
    let model = played(state), dropped = await Hosted(AuthenticatorState.screen(model))
    #expect(try dropped.isOff("Verify"))
    try await dropped.press("Try again")
    #expect(model.sent == [.verify])
  }

  // MARK: The sheet

  @Test func theSheetSaysWhatIsWrong() async throws {
    for (problem, words) in [
      (JoinServerProblem.expired, "This invite is expired, used up or unknown."), (.notAnInvite, "That is not an invite code."), (.notForAServer, "This invite is for the instance, not for a server. Ask for a server invite."),
      (.notAccepted, "This server does not let your account join."), (.failed(code: "E_BUSY"), "Could not join (E_BUSY). Try again."),
    ] {
      var state = sheet
      state.problem = problem
      let (page, _) = await open(state)
      #expect(page.spoken.contains(words), "\(page.spoken)")
      #expect(try page.isOff("Join") == (problem != .failed(code: "E_BUSY")), "\(problem)")
    }
    var asking = sheet
    asking.busy = true
    #expect(try (await open(asking)).0.isOff("Joining…"))
  }

  @Test func whoIsSignedOutSignsInAndKeepsTheInvite() async throws {
    let heard = Heard(), model = played(InviteOverHome(home: HomeState(server: nil, rows: .ready([])), invite: sheet))
    let page = await Hosted(InviteOverHome.screen(model), heard: heard)
    model.state.invite?.problem = .signedOut
    await page.settle()
    #expect(heard.said == ["Sign in to chat.midgard.example to use this invite."], "it is told when it changes")
    #expect(!page.spoken.contains { $0.hasPrefix("You join as") } && !page.spoken.contains("Join") && page.spoken.contains("Cancel"))
    let field = try #require(page.views(UITextField.self).first)
    #expect(field.text == Cast.Invites.vanaheim)
    try await page.press("Sign in")
    _ = field.delegate?.textFieldShouldReturn?(field)
    #expect(model.sent == [.invite(.signIn), .invite(.signIn)])
  }

  @Test func theSheetCanBeLeft() async throws {
    let state = try #require(Fixtures.named("C-6.1")?.model().anyState as? InviteOverHome), model = played(state), page = await Hosted(InviteOverHome.screen(model))
    #expect(!page.spoken.contains("Search"), "the page behind it is not read")
    try await page.press("Cancel")
    #expect(model.sent == [.invite(.cancel)])
    model.state.invite = nil
    await page.settle()
    #expect(page.spoken.contains("Search") && !page.spoken.contains("Join a server"))
  }

  // MARK: Home

  @Test func whoIsInNoServerJoinsOne() async throws {
    let model = played(HomeState(server: nil, rows: .noServer(instance: host, handle: handle))), page = await Hosted(HomeState.screen(model))
    try await page.press("Join a server")
    #expect(model.sent == [.joinServer] && !page.spoken.contains("Search"))
  }

  /// The app can be used meanwhile, and what is missing stays said until the person closes it.
  @Test func theHistoryComesOverAListThatWorks() async throws {
    let heard = Heard(), rows = HomeRows.ready([.channel(ChannelRow(id: "a", name: "general"))])
    let model = played(HomeState(server: ServerHead(id: "1", name: "Midgard", online: 1, inVoice: 0), rows: rows, restored: Progress(done: 3, total: 10))), page = await Hosted(HomeState.screen(model), heard: heard)
    #expect(page.spoken.contains("Restoring your history · 3 of 10") && page.spoken.contains("History restored · 30 %"), "\(page.spoken)")
    try await page.press("general, channel")
    #expect(model.sent == [.openChannel(id: "a")])
    model.state.restored = Progress(done: 10, total: 10)
    await page.settle()
    #expect(page.spoken.contains { $0.hasPrefix("Your history is restored.") } && !page.spoken.contains { $0.hasPrefix("History restored") }, "\(page.spoken)")
    (model.state.restored, model.state.hasGaps) = (nil, true)
    await page.settle()
    #expect(heard.said == ["Your history is restored.", "Some of your history couldn’t be restored."])
    try await page.press("Close")
    #expect(model.sent.last == .closeHistory)
  }

  /// Round 5: where no history backup was found, a card says that the phone has the messages from now on, until it is closed.
  @Test func noBackupIsSaidUntilClosed() async throws {
    let rows = HomeRows.ready([.channel(ChannelRow(id: "a", name: "general"))])
    let model = played(HomeState(server: ServerHead(id: "1", name: "Midgard", online: 1, inVoice: 0), rows: rows, noArchive: true)), page = await Hosted(HomeState.screen(model))
    #expect(page.spoken.contains("No history backup was found.") && page.spoken.contains { $0.hasPrefix("This phone has your messages from now on.") }, "\(page.spoken)")
    try await page.press("Close")
    #expect(model.sent.last == .closeHistory)
    model.state.noArchive = false
    await page.settle()
    #expect(!page.spoken.contains("No history backup was found."))
  }

  // MARK: Everything

  /// The smallest phone, the largest text and a keyboard; and a phone on its side.
  @Test(arguments: [
    ("Join", "Connect"), ("Account", "Create account"), ("RecoveryKey", "I saved it"), ("SecondFactor", "Continue"), ("Code", "Verify"), ("Done", "Open Dilla"), ("A-5.1", "Continue"), ("A-5.2", "Connect"), ("A-5.3", "Create account"),
    ("A-6.1", "Already have an account? Sign in"), ("A-6.2", "Verify"), ("A-7.1", "Join a server"), ("C-6.1", "Join"), ("C-6.2", "Join"), ("Account:state=void", "Create account"), ("RecoveryKey:state=dropped", "Try again"),
    ("RecoveryKey:state=unknown", "Try again"), ("Code:state=again", "Verify"), ("Done:state=again", "Open Dilla"), ("States-C-6:state=signedout", "Sign in"), ("Start:state=unknown", "Connect"), ("Start:state=unknowninvite", "Forget this device"), ("Start:state=forget", "Keep"), ("Start:state=forget", "Forget"), ("SignIn:state=mayexist", "Continue"), ("Join:state=unknown", "Use another instance"), ("RecoveryKey:state=unknowndropped", "Try again"), ("RecoveryKey:state=unknownwaiting", "I saved it"),
    ("SI-1.1", "Verify"), ("SI-1.3", "Verify"), ("SI-1.4", "Use your authenticator app instead"), ("SI-2.1", "Try again"), ("SI-2.2", "Try again"), ("SI-2.3", "Sign in again"), ("SI-3.1", "Cancel"), ("SI-3.2", "Use username and password"),
    ("SI-4.1", "Add device"), ("SI-4.2", "Add device"), ("SI-4.3", "Back to instances"), ("SI-5.1", "Open Dilla"), ("SI-5.2", "Open Dilla"),
    ("States-SI-1:state=maybeused", "Verify"), ("States-SI-4:state=maybeadded", "Try again"), ("States-SI-2:state=waiting", "Add device"), ("States-44-5:state=damaged", "Add device"),
  ]) func theMainButtonIsReachableAtTheWorst(id: String, button: String) async throws {
    for (size, keyboard) in [(small, 236.0), (CGSize(width: 640, height: 360), 0)] {
      let hasKeyboard = try await !Hosted.open(id).views(UITextField.self).isEmpty
      let page = try await Hosted.open(id, text: largest, size: size, keyboard: hasKeyboard ? keyboard : 0)
      try await page.scroll(to: page.stop(button).frame)
      let frame = try page.stop(button).frame, free = page.free
      // Higher than the room that is left, it can at least be reached in the middle.
      #expect(free.insetBy(dx: 0, dy: -0.5).contains(frame) || (frame.height > free.height && free.contains(CGPoint(x: frame.midX, y: frame.midY))), "\(id) \(size): \(frame) of \(free)")
    }
  }

  /// Everything that is on does something when a reader presses it.
  @Test func everyControlCanBePressedByAReader() async throws {
    func press<State: ScreenState>(_ state: State, _ silent: Set<String> = []) async throws {
      let first = await open(state)
      for button in first.stops where button.traits.contains(.button) && !button.traits.contains(.notEnabled) && !silent.contains(button.label) {
        let model = played(state), page = await Hosted(State.screen(model))
        try await page.press(button.label)
        #expect(model.sent.count == 1, "\(State.self): \(button.label)")
      }
    }
    try await press(JoinState(invite: Secret(Cast.Invites.raid), host: host))
    try await press(JoinState(invite: Secret(Cast.Invites.raid), host: host, problem: .noNewAccounts))
    try await press(filled)
    var terms = filled
    terms.terms = Terms(ticked: true)
    try await press(terms)
    var key = shown
    try await press(key, ["Read the recovery key aloud"])
    key.held = .unsure
    try await press(key, ["Read the recovery key aloud"])
    try await press(FactorState(instance: host, handle: handle, passkeyPossible: true), ["Authenticator app", "Passkey"])
    try await press(setup)
    try await press(BackupCodesState(instance: host, handle: handle, codes: [], saved: true))
  }

  /// Two quick taps are one press where the instance is asked.
  @Test func aSecondPressIsIgnoredUntilTheAnswer() async throws {
    let model = Played(shown) { (state: RecoveryKeyState, action: RecoveryKeyAction) in
      var next = state
      if action == .continue { next.busy = true }
      return next
    }
    let page = await Hosted(RecoveryKeyState.screen(model)), button = try page.stop("I saved it").element
    _ = button.accessibilityActivate()
    _ = button.accessibilityActivate() // before the screen is drawn again
    #expect(model.sent == [.continue])
  }
}
