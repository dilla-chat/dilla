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
}
