import Foundation
import Security
import phone_client_probe

/// The client's keys in the phone's Keychain. The app group names the shared part, so that a helper reads the same entry and no
/// team stands in a file. Readable once the phone was unlocked after its start: a push may come while it is locked.
final class Keys: KeyStore, @unchecked Sendable {
  private func entry(_ name: String) -> [CFString: Any] {
    [kSecClass: kSecClassGenericPassword, kSecAttrService: "probe", kSecAttrAccount: name, kSecAttrAccessGroup: Shared.group, kSecUseDataProtectionKeychain: true]
  }

  private func check(_ status: OSStatus) throws { if status != errSecSuccess { throw ProbeError.Refused(code: "E_KEYCHAIN_\(status)") } }

  func read(name: String) throws -> Data? {
    var found: CFTypeRef?
    let status = SecItemCopyMatching(entry(name).merging([kSecReturnData: true]) { $1 } as CFDictionary, &found)
    if status == errSecItemNotFound { return nil }
    try check(status)
    return found as? Data
  }

  func write(name: String, secret: Data) throws {
    let value: [CFString: Any] = [kSecValueData: secret, kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly]
    let status = SecItemUpdate(entry(name) as CFDictionary, value as CFDictionary)
    if status != errSecItemNotFound { return try check(status) }
    try check(SecItemAdd(entry(name).merging(value) { $1 } as CFDictionary, nil))
  }

  func remove(name: String) throws {
    let status = SecItemDelete(entry(name) as CFDictionary)
    if status != errSecItemNotFound { try check(status) }
  }

  /// The test's keys as the driver copied them. They leave the file the first time they are read. Answers whether there
  /// were any.
  func take(from file: URL) throws -> Bool {
    guard let text = try? String(contentsOf: file, encoding: .utf8) else { return false }
    for line in text.split(separator: "\n") {
      let parts = line.split(separator: " "), hex = Array(parts[1].utf8)
      let secret = stride(from: 0, to: hex.count, by: 2).map { UInt8(String(decoding: hex[$0..<$0 + 2], as: UTF8.self), radix: 16)! }
      try write(name: String(parts[0]), secret: Data(secret))
    }
    try FileManager.default.removeItem(at: file)
    return true
  }
}
