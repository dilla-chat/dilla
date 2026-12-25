import Foundation
import Testing

@testable import m0_client

struct TotpTests {
  /// RFC 6238 appendix B, the SHA-1 rows: eight digits, and the secret as twenty ASCII characters.
  @Test(arguments: [
    (59, "94287082"), (1_111_111_109, "07081804"), (1_111_111_111, "14050471"), (1_234_567_890, "89005924"),
    (2_000_000_000, "69279037"), (20_000_000_000, "65353130"),
  ] as [(UInt64, String)])
  func theValuesOfRfc6238(seconds: UInt64, code: String) {
    #expect(Totp.code(key: Array("12345678901234567890".utf8), counter: seconds / 30, digits: 8) == code)
  }

  @Test func aSecretIsBase32() throws {
    #expect(try Totp.key(base32: "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ") == Array("12345678901234567890".utf8))
    #expect(try Totp.key(base32: "mzxw6===") == Array("foo".utf8))
    #expect(throws: (any Error).self) { try Totp.key(base32: "not base32!") }
  }

  @Test func theNextCounterIsUnusedAndInsideTheServersWindow() {
    let hundred = Date(timeIntervalSince1970: 100 * 30)
    #expect(Totp.next(after: 0, at: hundred + 10) == 100)
    #expect(Totp.next(after: 100, at: hundred + 10) == 101)
    #expect(Totp.next(after: 101, at: hundred + 10) == nil)
    // At the first moment of a step the server may still be in the one before.
    #expect(Totp.next(after: 100, at: hundred) == nil)
    #expect(Totp.next(after: 100, at: hundred + 2) == 101)
  }
}
