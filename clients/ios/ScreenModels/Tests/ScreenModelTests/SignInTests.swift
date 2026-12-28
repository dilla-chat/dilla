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
    let state = AddDeviceState(instance: "", handle: "", key: "0123456789ABCDEFGHJKMN")
    #expect(state.groups == ["0123", "4567", "89AB", "CDEF", "GHJK", "MN"] + Array(repeating: "", count: 7))
    #expect(AddDeviceState(instance: "", handle: "").groups == Array(repeating: "", count: 13))
  }

  /// A second tap, or a tap that was on its way, starts nothing twice.
  @Test func whatIsUnderWayIsNotStartedAgain() {
    let whole = String(repeating: "A", count: AddDeviceState.length)
    for busy in [false, true] {
      #expect(StartState(checking: busy).takes(.connect) == !busy && StartState(checking: busy).takes(.open(instanceId: "1")) == !busy)
      #expect(SignInState(instance: "", busy: busy).takes(.signIn) == !busy && SignInState(instance: "", busy: busy).takes(.usePasskey) == !busy)
      #expect(CodeState(instance: "", handle: "", digits: "123456", busy: busy).takes(.verify) == !busy)
      #expect(AddDeviceState(instance: "", handle: "", key: whole, adding: busy).takes(.add) == !busy)
      #expect(CodeState(instance: "", handle: "", busy: busy).takes(.edit("1")) == !busy && AddDeviceState(instance: "", handle: "", adding: busy).takes(.edit("1")) == !busy)
      #expect(CodeState(instance: "", handle: "", busy: busy).takes(.back) && SignInState(instance: "", busy: busy).takes(.back) && AddDeviceState(instance: "", handle: "", adding: busy).takes(.back), "there is always a way out")
    }
  }

  @Test func onlyWhatIsWholeIsSent() {
    #expect(!CodeState(instance: "", handle: "", digits: "12345").takes(.verify) && !AddDeviceState(instance: "", handle: "", key: "0123").takes(.add))
    #expect(!SignInState(instance: "", problem: .tooManyTries(seconds: 3)).takes(.signIn))
    let whole = String(repeating: "A", count: AddDeviceState.length)
    #expect(!AddDeviceState(instance: "", handle: "", key: whole, problem: .damagedData).takes(.add), "the same key once more changes nothing")
    #expect(AddDeviceState(instance: "", handle: "", key: whole, problem: .tooManyDevices).takes(.add), "another device may have been taken away since")
  }

  /// What comes from an instance or a person is kept without the signs that turn letters.
  @Test func namesAreKeptPlain() {
    let bad = "a\u{202E}b"
    let row = InstanceRow(id: "1", host: bad, handle: bad), group = InstanceGroup(host: bad, handle: bad, lastSeen: bad, servers: [])
    let signIn = SignInState(instance: bad, handle: bad), code = CodeState(instance: bad, handle: bad), key = AddDeviceState(instance: bad, handle: bad), added = AddedState(instance: bad, handle: bad, deviceName: bad)
    let kept = [row.host, row.handle, group.host, group.handle, group.lastSeen, StartState(checkedHost: bad).checkedHost, signIn.instance, signIn.handle, code.instance, code.handle, key.instance, key.handle, added.instance, added.handle, added.deviceName]
    #expect(kept == Array(repeating: "ab", count: kept.count))
  }
}
