import ScreenFixtures
import Testing

import ScreenModels

@Suite struct JoinModelTests {
  private let host = Host.of("chat.midgard.example")!
  private var account: AccountState { AccountState(instance: host, name: "ada", password: Secret("correct-horse-battery")) }
  private func key(_ failure: AccountFailure? = nil, saved: Bool = true, busy: Bool = false, held: Held = .keys, forget: Forget? = nil) -> RecoveryKeyState { RecoveryKeyState(instance: host, handle: "ada", groups: [Secret("WXYZ")], saved: saved, busy: busy, failure: failure, held: held, forget: forget) }

  // MARK: The host

  /// An invite is from somebody else: a name that could be taken for another is none.
  @Test(arguments: [
    "\u{0430}pple.com", "app\u{202E}le.com", "apple.com\u{200B}", "apple.com/evil", "good.example@evil.example", "a b.example", "", "-a.example", "ＡＰＰＬＥ.com", "a.example:", "a..example", "a.example.",
    ".a.example", "a-.example", "a.example:0", "a.example:65536", "a.example:99999999999999999999", "a.example:8a", "a.example:80:80", "a.example:+80", "a%2eexample", "[]", "[fe80::1", "[fe80::1]443", "[fe80::1%en0]", "fe80::1", "a.example\\b", "a.example\n", "\u{212A}.example", "a.example:\u{0661}",
  ]) func whatIsNoHostIsNone(name: String) { #expect(Host.of(name) == nil) }

  @Test(arguments: [("xn--pple-43d.com", "xn--pple-43d.com"), ("chat.example:8443", "chat.example"), ("192.168.1.4:8443", "192.168.1.4"), ("[fe80::1]:443", "[fe80::1]"), ("[::1]", "[::1]"), ("localhost", "localhost"), ("a.example:65535", "a.example"), ("a--b.Example:1", "a--b.Example")])
  func aHostIsShownWhole(name: String, withoutPort: String) throws {
    let host = try #require(Host.of(name))
    #expect(host.shown == name && host.name == withoutPort)
  }

  // MARK: Printing

  /// What a debugger finds that opens all there is.
  private func everythingInside(_ value: Any) -> String {
    let mirror = Mirror(reflecting: value)
    return mirror.children.isEmpty ? "\(value)\n" : mirror.children.map { everythingInside($0.value) }.joined()
  }

  @MainActor @Test func noSecretIsPrinted() throws {
    let secrets = [Cast.Invites.bad, Cast.Secrets.signInCode, Cast.Secrets.refusedBackupCode, String(Cast.Secrets.recoveryKey.prefix(22)), Cast.Invites.raid, Cast.Invites.vanaheim, Cast.Secrets.password, Cast.Secrets.setupKey, "481204", "WXYZ", Cast.midgard.host] + Cast.backupCodes
    for id in ["Join", "Account", "RecoveryKey", "Code", "Done", "C-6.1", "A-1.3", "SignIn", "SignInCode", "SI-1.3", "SI-1.4", "AddDevice", "SI-4.2"] {
      let state = try #require(Fixtures.named(id)).model().anyState
      for printed in ["\(state)", String(reflecting: state)] {
        #expect(printed.contains("•••"), "\(id): \(printed)")
        for secret in secrets { #expect(!printed.contains(secret), "\(id)") }
      }
      let inside = everythingInside(state)
      for secret in secrets where secret != Cast.midgard.host { #expect(!inside.contains(secret), "\(id), looked into") }
    }
    let secret = Secret("481204")
    let actions: [any Equatable] = [JoinAction.edit(secret), AccountAction.editPassword(secret), AuthenticatorAction.edit(secret), JoinServerAction.edit(secret), InviteOverHomeAction.invite(.edit(secret)), [secret], Optional(secret)]
    for action in actions { #expect("\(action)".contains("•••") && !"\(action) \(String(reflecting: action))".contains("481204"), "\(type(of: action))") }
    #expect(!"\(AccountAction.editName("sigrid"))".contains("sigrid"))
    for problem in ["\(AccountFailure.failed(code: "E_CLOSED"))", "\(JoinServerProblem.failed(code: "E_CLOSED"))", "\(Unfinished.unknown(instance: host, asking: true))"] { #expect(!problem.contains("E_CLOSED") && !problem.contains("midgard"), "\(problem)") }
  }

  // MARK: What means something when

  @Test func whatIsUnderWayIsNotStartedAgain() {
    let secret = Secret("x"), six = Secret("481204")
    for busy in [false, true] {
      let join = JoinState(invite: secret, host: host, busy: busy)
      #expect(join.takes(.connect) == !busy && join.takes(.edit(secret)) == !busy && join.takes(.signIn) == !busy && join.takes(.back))
      var filled = account
      filled.busy = busy
      #expect(filled.takes(.create) == !busy && filled.takes(.editName("a")) == !busy && filled.takes(.editPassword(secret)) == !busy && filled.takes(.back))
      #expect(key(busy: busy).takes(.continue) == !busy && key(busy: busy, held: .unsure).takes(.continue) == !busy)
      let factor = FactorState(instance: host, handle: "ada", passkeyPossible: true, busy: busy)
      #expect(factor.takes(.continue(.passkey)) == !busy && factor.takes(.forgetDevice) == !busy)
      let code = AuthenticatorState(instance: host, handle: "ada", setupKey: secret, digits: six, busy: busy)
      #expect(code.takes(.verify) == !busy && code.takes(.edit(six)) == !busy && code.takes(.back) == !busy, "the backup codes come once")
      let sheet = JoinServerState(invite: secret, instance: host, handle: "ada", busy: busy)
      #expect(sheet.takes(.join) == !busy && sheet.takes(.edit(secret)) == !busy && sheet.takes(.cancel))
      #expect(StartState(unfinished: .unknown(instance: host, asking: busy)).takes(.askAgain) == !busy)
    }
    for failure: AccountFailure in [.connectionDropped, .otherInstance, .failed(code: "E_STORE"), .tooManyTries(seconds: nil), .tooManyTries(seconds: 42)] {
      let start = StartState(unfinished: .unknown(instance: host, failure: failure))
      #expect(start.takes(.askAgain) == (failure != .tooManyTries(seconds: 42)) && start.takes(.forgetDevice), "\(failure)")
    }
    #expect(!StartState(unfinished: .noAccount).takes(.askAgain) && !StartState().takes(.askAgain))
  }

  @Test func anInviteThatLeadsNowhereIsNotSent() {
    #expect(!JoinState(invite: Secret("x"), host: nil).takes(.connect))
    for (problem, may) in [(InviteProblem.expired, false), (.notAnInvite, false), (.noNewAccounts, false), (.accountMayExist, false), (.failed, true)] { #expect(JoinState(invite: Secret("x"), host: host, problem: problem).takes(.connect) == may, "\(problem)") }
    #expect(!JoinState(invite: Secret("x"), host: host, leadsBack: false).takes(.back))
  }

  @Test func anAccountNeedsANameAndAPassword() {
    func takes(_ change: (inout AccountState) -> Void) -> Bool { var state = account; change(&state); return state.takes(.create) }
    #expect(takes { _ in })
    #expect(!takes { $0.name = " " } && !takes { $0.password = Secret("") } && !takes { $0.nameProblem = .taken } && !takes { $0.passwordTooShort = true })
    #expect(!takes { $0.failure = .tooManyTries(seconds: 42) })
    for failure in [AccountFailure.tooManyTries(seconds: nil), .connectionDropped, .detailsRefused, .otherInstance, .failed(code: "x")] { #expect(takes { $0.failure = failure }) }
    var terms = account
    terms.terms = Terms()
    #expect(!terms.takes(.agree))
    terms.terms?.ticked = true
    #expect(terms.takes(.agree))
  }

  /// "Try again" sends the same action as the button that is off then.
  @Test func theAccountIsAskedForOnceTheKeyIsKept() {
    #expect(!key(saved: false).takes(.continue))
    for held in [Held.keys, .unsure, .unfinished] {
      for failure in [nil, AccountFailure.connectionDropped, .tooManyTries(seconds: nil), .otherInstance, .failed(code: "x")] { #expect(key(failure, held: held).takes(.continue)) }
      #expect(!key(.tooManyTries(seconds: 42), held: held).takes(.continue) && !key(held: held, forget: .asked).takes(.continue))
    }
    #expect(key().takes(.tick(false)) && !key(busy: true).takes(.tick(false)) && !key(held: .unsure).takes(.tick(false)) && !key(.connectionDropped).takes(.tick(false)))
    #expect(!BackupCodesState(instance: host, handle: "ada", codes: []).takes(.openDilla) && BackupCodesState(instance: host, handle: "ada", codes: [], saved: true).takes(.openDilla))
  }

  /// From every failure one way leads out, and only one: where an account may be there it asks first.
  @Test func oneWayLeadsOutOfEveryFailure() {
    for failure in [AccountFailure.connectionDropped, .tooManyTries(seconds: 42), .tooManyTries(seconds: nil), .otherInstance, .failed(code: "x")] {
      #expect(key(failure).takes(.startOver) && !key(failure).takes(.forgetDevice))
      for held in [Held.unsure, .unfinished] { #expect(!key(failure, held: held).takes(.startOver) && key(failure, held: held).takes(.forgetDevice)) }
    }
    #expect(!key().takes(.startOver) && !key().takes(.forgetDevice) && !key(.connectionDropped, busy: true).takes(.startOver))
    #expect(key(busy: true, held: .unsure).takes(.forgetDevice), "also while it is asked again")
  }

  /// What is on its way cannot be taken back, and until it has worked the question stays.
  @Test func theQuestionIsAnsweredOnceItCanBe() {
    for (forget, may) in [(nil, false), (Forget.running, false), (.asked, true), (.connectionDropped, true), (.keyKept, true), (.failed(code: "x"), true)] {
      let factor = FactorState(instance: host, handle: "ada", passkeyPossible: true, forget: forget), start = StartState(unfinished: .unknown(instance: host, forget: forget))
      #expect(key(held: .unsure, forget: forget).takes(.forgetSignUp) == may && key(held: .unsure, forget: forget).takes(.keepSignUp) == may)
      #expect(factor.takes(.forgetSignUp) == may && factor.takes(.keepSignUp) == may && factor.takes(.forgetDevice) == (forget == nil) && factor.takes(.continue(.passkey)) == (forget == nil))
      #expect(start.takes(.forgetSignUp) == may && start.takes(.keepSignUp) == may && start.takes(.forgetDevice) == (forget == nil) && start.takes(.askAgain) == (forget == nil))
    }
  }

  /// A code comes from somewhere else, and may be any text.
  @Test func aFailurePrintsNoCode() {
    let printed = "\(AccountFailure.failed(code: "E_SECRET")) \(AccountAnswer.failed(code: "E_SECRET")) \(Forget.failed(code: "E_SECRET")) \(key(.failed(code: "E_SECRET"), forget: .failed(code: "E_SECRET")))"
    #expect(!printed.contains("SECRET") && printed.contains("8"), "\(printed)")
  }

  /// A second key would take the place of the first.
  @Test func noSecondAccountIsBegunWhereOneMayBe() throws {
    let other = try #require(Host.of("dilla.example"))
    func start(_ unfinished: Unfinished?, _ leadsTo: Host?) -> StartState { StartState(address: host.shown, unfinished: unfinished, inviteHost: leadsTo) }
    for asking in [false, true] {
      let unknown = Unfinished.unknown(instance: host, asking: asking)
      #expect(!start(unknown, host).takes(.connect) && start(unknown, other).takes(.connect) && start(unknown, nil).takes(.connect))
      for action in [StartAction.pasteInvite, .open(instanceId: "1"), .editInvite(Secret("x")), .forgetDevice] { #expect(start(unknown, host).takes(action), "\(asking)") }
    }
    #expect(start(.noAccount, host).takes(.connect) && !start(.noAccount, host).takes(.forgetDevice) && !StartState().takes(.forgetDevice))
    #expect(SignInState(instance: "").takes(.createAccount) && !SignInState(instance: "", accountMayExist: true).takes(.createAccount) && SignInState(instance: "", accountMayExist: true).takes(.signIn))
  }

  /// Nothing goes before the question is answered, and nothing once the instance has answered while it was open.
  @Test func aSignUpIsForgottenOnlyByItsQuestion() {
    func start(_ unfinished: Unfinished?) -> StartState { StartState(unfinished: unfinished) }
    let open = start(.unknown(instance: host, forget: .asked)), closed = start(.unknown(instance: host))
    for action in [StartAction.forgetSignUp, .keepSignUp] {
      #expect(open.takes(action) && start(.unknown(instance: host, asking: true, forget: .asked)).takes(action))
      for state in [closed, start(.noAccount), start(nil)] { #expect(!state.takes(action)) }
    }
    #expect(closed.takes(.forgetDevice) && !open.takes(.forgetDevice), "it is asked once")
  }

  /// The page under the question stays as it is: a banner whose button goes is lower, and the page jumps.
  @Test func theQuestionMovesNothingBelowIt() {
    for forget in [nil, Forget.asked, .running] {
      #expect(key(held: .unsure, forget: forget).offersToTryAgain && key(.connectionDropped, held: .unfinished, forget: forget).offersToTryAgain)
      #expect(!key(busy: true, held: .unsure, forget: forget).offersToTryAgain && !key(.tooManyTries(seconds: 42), held: .unsure, forget: forget).offersToTryAgain)
    }
  }

  @Test func whatTurnsTheButtonOff() {
    let off: [AccountFailure] = [.connectionDropped, .tooManyTries(seconds: 1)], on: [AccountFailure?] = [nil, .tooManyTries(seconds: nil), .detailsRefused, .otherInstance, .failed(code: "x")]
    #expect(off.allSatisfy { !Optional($0).leavesTheButton } && on.allSatisfy(\.leavesTheButton))
  }

  @Test func theSheetAsksAgainOnlyWhereThatMayHelp() {
    func takes(_ problem: JoinServerProblem?, _ action: JoinServerAction, invite: String = "x") -> Bool { JoinServerState(invite: Secret(invite), instance: host, handle: "ada", problem: problem).takes(action) }
    #expect(takes(nil, .join) && takes(.failed(code: "x"), .join) && !takes(nil, .join, invite: " "))
    for problem in [JoinServerProblem.expired, .notAnInvite, .notForAServer, .notAccepted, .signedOut] { #expect(!takes(problem, .join), "\(problem)") }
    #expect(takes(.signedOut, .signIn) && !takes(nil, .signIn))
  }

  @Test func theSetupKeyIsInGroupsOfFour() {
    func groups(_ key: String) -> String { AuthenticatorState(instance: host, handle: "", setupKey: Secret(key)).setupGroups }
    #expect(groups("DILLAFIXTURE") == "DILL AFIX TURE" && groups("DILL AFIX-TU") == "DILL AFIX TU" && groups("").isEmpty)
  }

  // MARK: The fixtures play the rules

  /// An edit takes away what is wrong with its own field. A wait ends only with the clock.
  @MainActor @Test func anEditLiftsOnlyItsOwn() throws {
    let model = try #require(Fixtures.named("A-5.3")?.model() as? FixtureModel<AccountState, AccountAction>)
    model.send(.editName("adam"))
    #expect(model.state.nameProblem == nil && model.state.passwordTooShort)
    model.send(.editPassword(Secret("half")))
    #expect(!model.state.passwordTooShort)
    model.send(.create)
    #expect(model.state.passwordTooShort && model.state.name == "adam")
    let sheet = try #require(Fixtures.named("States-C-6:state=signedout")?.model() as? FixtureModel<InviteOverHome, InviteOverHomeAction>)
    sheet.send(.invite(.edit(Secret("y"))))
    #expect(sheet.state.invite?.problem == .signedOut && sheet.state.invite?.invite == Secret("y"))
  }

  @Test func namesAreKeptPlain() {
    let bad = "a\u{202E}b", secret = Secret("")
    let kept = [RecoveryKeyState(instance: host, handle: bad, groups: []).handle, FactorState(instance: host, handle: bad, passkeyPossible: true).handle, AuthenticatorState(instance: host, handle: bad, setupKey: secret).handle, BackupCodesState(instance: host, handle: bad, codes: []).handle, JoinServerState(invite: secret, instance: host, handle: bad).handle]
    #expect(kept == Array(repeating: "ab", count: kept.count))
  }
}
