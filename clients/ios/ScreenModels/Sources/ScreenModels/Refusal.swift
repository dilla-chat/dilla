/// A refusal in the instance's own form, with the code that it gave. There is no other way to one than `of`, so that neither a fault
/// of a server nor the page of a proxy is ever taken for a no: a key would be called over while its account may exist.
public struct Refusal: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
  public let code: String

  private init(code: String) { self.code = code }

  /// Nil for every answer that is no refusal of the instance itself. `code` is from the instance's form of an error, and nil where the
  /// answer has not that form. Status 429 has an answer of its own, `AccountAnswer.tooManyTries`, and says nothing about the account.
  public static func of(status: Int, code: String?) -> Refusal? {
    guard (400...499).contains(status), status != 429, let code else { return nil }
    let signs = Array(code.unicodeScalars)
    guard signs.count > 2, signs[0] == "E", signs[1] == "_", isLetter(signs[2]), signs[3...].allSatisfy({ isLetter($0) || ("0"..."9").contains($0) || $0 == "_" }) else { return nil }
    return Refusal(code: code)
  }

  private static func isLetter(_ sign: Unicode.Scalar) -> Bool { ("A"..."Z").contains(sign) }

  public var description: String { "Refusal(\(code.count))" }
  public var debugDescription: String { description }
  public var customMirror: Mirror { Mirror(self, children: []) }
}
