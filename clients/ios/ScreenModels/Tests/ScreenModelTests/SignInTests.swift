import ScreenFixtures
import Testing

import ScreenModels

@Suite struct SignInModelTests {
  @Test func aCodeIsReadOutOfWhatWasPasted() {
    #expect(CodeState.digits(in: "123 456") == "123456")
    #expect(CodeState.digits(in: "Your code: 123-456.") == "123456")
    #expect(CodeState.digits(in: "1234567890") == "123456")
    #expect(CodeState.digits(in: "١٢٣").isEmpty, "only the digits an authenticator shows")
  }

  @Test func aKeyIsReadHoweverItWasWrittenDown() {
    #expect(AddDeviceState.key(in: "0123 4567-89ab\ncdef") == "0123456789ABCDEF")
    #expect(AddDeviceState.key(in: String(repeating: "A", count: 60)).count == 52)
    #expect(AddDeviceState.key(in: "ß").isEmpty || AddDeviceState.key(in: "ß") == "SS", "never a letter that no key has")
    #expect(AddDeviceState.key(in: "åÄ").isEmpty)
  }

  @Test func aKeyHasThirteenGroups() {
    let state = AddDeviceState(instance: "", handle: "", key: Secret("0123456789ABCDEFGHJKMN"))
    #expect(state.groups == ["0123", "4567", "89AB", "CDEF", "GHJK", "MN"] + Array(repeating: "", count: 7))
    #expect(AddDeviceState(instance: "", handle: "").groups == Array(repeating: "", count: 13))
  }

  /// A second tap, or a tap that was on its way, starts nothing twice.
  @Test func whatIsUnderWayIsNotStartedAgain() {
    let whole = String(repeating: "A", count: AddDeviceState.length)
    for busy in [false, true] {
      #expect(StartState(checking: busy).takes(.connect) == !busy && StartState(checking: busy).takes(.open(instanceId: "1")) == !busy)
      #expect(SignInState(instance: "", busy: busy).takes(.signIn) == !busy && SignInState(instance: "", busy: busy).takes(.usePasskey) == !busy)
      #expect(CodeState(instance: "", handle: "", code: Secret("123456"), busy: busy).takes(.verify) == !busy)
      #expect(AddDeviceState(instance: "", handle: "", key: Secret(whole), adding: busy).takes(.add) == !busy)
      #expect(CodeState(instance: "", handle: "", busy: busy).takes(.edit(Secret("1"))) == !busy && AddDeviceState(instance: "", handle: "", adding: busy).takes(.edit(Secret("1"))) == !busy)
      #expect(CodeState(instance: "", handle: "", busy: busy).takes(.back) && SignInState(instance: "", busy: busy).takes(.back) && AddDeviceState(instance: "", handle: "", adding: busy).takes(.back), "there is always a way out")
    }
  }

  @Test func onlyWhatIsWholeIsSent() {
    #expect(!CodeState(instance: "", handle: "", code: Secret("12345")).takes(.verify) && !AddDeviceState(instance: "", handle: "", key: Secret("0123")).takes(.add))
    #expect(!SignInState(instance: "", problem: .tooManyTries(seconds: 3)).takes(.signIn))
    let whole = String(repeating: "A", count: AddDeviceState.length)
    #expect(AddDeviceState(instance: "", handle: "", key: Secret(whole), problem: .damagedData).takes(.add), "another device repairs the data, and then the same key works")
    #expect(AddDeviceState(instance: "", handle: "", key: Secret(whole), problem: .tooManyDevices).takes(.add), "another device may have been taken away since")
  }

  /// What comes from an instance or a person is kept without the signs that turn letters.
  @Test func namesAreKeptPlain() {
    let bad = "a\u{202E}b"
    let row = InstanceRow(id: "1", host: bad, handle: bad), group = InstanceGroup(instance: Host.of("a.example")!, handle: bad, lastSeen: bad, servers: [])
    let signIn = SignInState(instance: bad, handle: bad), code = CodeState(instance: bad, handle: bad), key = AddDeviceState(instance: bad, handle: bad), added = AddedState(instance: bad, handle: bad, deviceName: bad)
    let kept = [row.host, row.handle, group.handle, group.lastSeen, StartState(checkedHost: bad).checkedHost, signIn.instance, signIn.handle, code.instance, code.handle, key.instance, key.handle, added.instance, added.handle, added.deviceName]
    #expect(kept == Array(repeating: "ab", count: kept.count))
  }

  /// With or without its dashes and in either case it is the same backup code, and one of the authenticator's never has 26 letters.
  @Test func aBackupCodeIsWholeByItsLettersAndDigits() {
    func takes(_ code: String, _ kind: CodeKind = .backup, _ problem: CodeProblem? = nil) -> Bool { CodeState(instance: "", handle: "", kind: kind, code: Secret(code), problem: problem).takes(.verify) }
    #expect(takes("MBM77-4G7OW-KL4IQ-VPI7A-WECF4-H") && takes("mbm77 4g7ow kl4iq vpi7a wecf4 h") && takes("MBM774G7OWKL4IQVPI7AWECF4H"))
    #expect(!takes("MBM77-4G7OW-KL4IQ-VPI7A-WECF4") && !takes("MBM77-4G7OW-KL4IQ-VPI7A-WECF4-HH") && !takes("åBM77-4G7OW-KL4IQ-VPI7A-WECF4-H"))
    #expect(!takes("MBM774G7OWKL4IQVPI7AWECF4H", .authenticator) && !takes("481204"))
  }

  @Test func aCodeIsTriedAgainWhereThatMayHelp() {
    func takes(_ problem: CodeProblem?) -> Bool { CodeState(instance: "", handle: "", code: Secret("481204"), problem: problem).takes(.verify) }
    #expect(takes(nil) && takes(.wrong) && takes(.connectionDropped) && !takes(.tooManyTries(seconds: 42)))
    let key = Secret(String(repeating: "A", count: AddDeviceState.length))
    for (problem, may) in [(KeyProblem.connectionDropped, true), (.tooManyDevices, true), (.damagedData, true), (.tooManyTries(seconds: 42), false), (.tooManyTries(seconds: nil), true), (.wrongKey(wrongGroups: []), false), (.backupCodeTyped, false), (.signInRanOut, false)] {
      #expect(AddDeviceState(instance: "", handle: "", key: key, problem: problem).takes(.add) == may, "\(problem)")
    }
    #expect(SignInState(instance: "", busy: true, atProvider: true).takes(.cancelProvider))
  }

  /// A backup code works once, and the lost try may have used it. That is known of this code alone.
  @Test func whatIsKnownOfACodeGoesWithIt() {
    let code = CodeState(instance: "", handle: "", kind: .backup, code: Secret("MBM77-4G7OW"), problem: .wrong, unanswered: Secret("MBM77-4G7OW"))
    #expect(code.mayHaveArrived && code.with(Secret("mbm77 4g7ow")).mayHaveArrived && code.with(Secret("mbm77 4g7ow")).problem == nil)
    #expect(!code.with(Secret("MBM77-4G7O")).mayHaveArrived && !code.with(.authenticator).with(code.code).mayHaveArrived)
    #expect(code.with(Secret("MBM77-4G7O")).with(code.code).mayHaveArrived && code.with(.authenticator).with(.backup).with(code.code).mayHaveArrived, "typed anew it is the same code")
    #expect(!CodeState(instance: "", handle: "", kind: .backup, code: code.code).mayHaveArrived)
    var waiting = code
    waiting.problem = .tooManyTries(seconds: 42)
    #expect(waiting.with(Secret("x")).problem == waiting.problem && waiting.with(.authenticator).problem == waiting.problem, "only the clock ends it")
  }

  @Test func whatIsKnownOfTheKeyAndThePhone() {
    let whole = Secret(Cast.Secrets.recoveryKey)
    var state = AddDeviceState(instance: "", handle: "", key: whole, problem: .tooManyDevices, mayHaveArrived: true)
    #expect(state.with(Secret("0")).mayHaveArrived && state.with(Secret("0")).problem == nil, "an edit does not say whether the phone was added")
    state.problem = .tooManyTries(seconds: 42)
    #expect(state.with(whole).problem == state.problem && state.key == whole)
    state.problem = .signInRanOut
    #expect(state.key.isEmpty && AddDeviceState(instance: "", handle: "", key: whole, problem: .signInRanOut).key.isEmpty, "the page says that the key was not kept")
  }

  /// A key or a backup code stays as it was written down, and counts the same.
  @Test func theKeyIsKeptAsItWasTyped() {
    let state = AddDeviceState(instance: "", handle: "", key: Secret("MBM77-4G7OW"))
    #expect(state.signs == "MBM774G7OW" && state.groups.prefix(3) == ["MBM7", "74G7", "OW"])
    #expect(AddDeviceState.typed(in: "mbm77-4g7 ow\u{202E}ß_") .hasPrefix("MBM77-4G7 OW"))
    let whole = Cast.Secrets.recoveryKey
    #expect(AddDeviceState.typed(in: whole + "-Z") == whole && AddDeviceState(instance: "", handle: "", key: Secret(AddDeviceState.typed(in: "0123-" + whole.dropFirst(4)))).isWhole)
  }

  /// The two kinds have nothing in common but the page.
  @MainActor @Test func theOtherKindOfCodeStartsEmpty() throws {
    let model = try #require(Fixtures.named("SI-1.1")?.model() as? FixtureModel<CodeState, CodeAction>)
    model.send(.useBackupCode)
    #expect(model.state.kind == .backup && model.state.code.isEmpty && model.state.problem == nil)
    model.send(.edit(Secret("MBM")))
    model.send(.useAuthenticatorApp)
    #expect(model.state.kind == .authenticator && model.state.code.isEmpty)
  }
}
