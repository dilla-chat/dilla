// area: none
import Foundation

/// The authenticator app of the test account (RFC 6238: HMAC-SHA1, steps of 30 seconds). A person's own app does this, so it
/// is not in DillaClient.
enum Totp {
  static func counter(at date: Date) -> UInt64 { UInt64(date.timeIntervalSince1970) / 30 }

  /// The next counter after `spent` whose code the server takes, or nil: ask again in a second. The server takes one step
  /// either side of its clock. The test host's runs up to a second behind, so this one is read two seconds late: a code
  /// made at the first moment of its window would come too early there.
  static func next(after spent: UInt64, at date: Date = Date()) -> UInt64? {
    let now = counter(at: date - 2)
    let next = max(now, spent + 1)
    return next <= now + 1 ? next : nil
  }

  static func code(key: [UInt8], counter: UInt64, digits: Int = 6) -> String {
    let mac = hmac(key: key, (0..<8).reversed().map { UInt8(truncatingIfNeeded: counter >> ($0 * 8)) })
    let at = Int(mac[19] & 0x0f)
    let word = mac[at..<at + 4].reduce(UInt32(0)) { $0 << 8 | UInt32($1) } & 0x7fff_ffff
    let code = String(word % (0..<digits).reduce(1) { all, _ in all * 10 })
    return String(repeating: "0", count: digits - code.count) + code
  }

  static func key(base32: String) throws -> [UInt8] {
    var (key, buffer, bits) = ([UInt8](), UInt32(0), 0)
    for character in base32.uppercased().prefix(while: { $0 != "=" }) {
      guard let value = Array("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567").firstIndex(of: character) else { throw Failure(code: "E_BAD_SECRETS") }
      buffer = buffer << 5 | UInt32(value)
      bits += 5
      if bits >= 8 {
        bits -= 8
        key.append(UInt8(truncatingIfNeeded: buffer >> bits))
      }
    }
    return key
  }

  private static func hmac(key: [UInt8], _ message: [UInt8]) -> [UInt8] {
    let block = (key.count > 64 ? sha1(key) : key) + [UInt8](repeating: 0, count: 64)
    let pad = { (byte: UInt8) in block.prefix(64).map { $0 ^ byte } }
    return sha1(pad(0x5c) + sha1(pad(0x36) + message))
  }

  private static func sha1(_ message: [UInt8]) -> [UInt8] {
    var h: [UInt32] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476, 0xc3d2_e1f0]
    let length = UInt64(message.count) * 8
    let padding = [0x80] + [UInt8](repeating: 0, count: (119 - message.count % 64) % 64)
    let padded = message + padding + (0..<8).reversed().map { UInt8(truncatingIfNeeded: length >> ($0 * 8)) }
    func rotate(_ x: UInt32, _ n: UInt32) -> UInt32 { x << n | x >> (32 - n) }
    for start in stride(from: 0, to: padded.count, by: 64) {
      var w = (0..<16).map { i in padded[start + i * 4..<start + i * 4 + 4].reduce(UInt32(0)) { $0 << 8 | UInt32($1) } }
      for i in 16..<80 { w.append(rotate(w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16], 1)) }
      var (a, b, c, d, e) = (h[0], h[1], h[2], h[3], h[4])
      for i in 0..<80 {
        let (f, k): (UInt32, UInt32) =
          switch i {
          case ..<20: (b & c | ~b & d, 0x5a82_7999)
          case ..<40: (b ^ c ^ d, 0x6ed9_eba1)
          case ..<60: (b & c | b & d | c & d, 0x8f1b_bcdc)
          default: (b ^ c ^ d, 0xca62_c1d6)
          }
        (a, b, c, d, e) = (rotate(a, 5) &+ f &+ e &+ k &+ w[i], a, rotate(b, 30), c, d)
      }
      for (i, x) in [a, b, c, d, e].enumerated() { h[i] &+= x }
    }
    return h.flatMap { word in (0..<4).reversed().map { UInt8(truncatingIfNeeded: word >> ($0 * 8)) } }
  }
}
