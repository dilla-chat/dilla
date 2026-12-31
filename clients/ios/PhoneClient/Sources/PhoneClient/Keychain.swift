import Foundation
import Security

/// The engine's secrets in the phone's Keychain: this phone only, readable once it was unlocked after a start, and in no backup.
public struct Keychain: KeyStore {
  private let service: String

  public init(service: String) { self.service = service }

  private func query(_ name: String) -> [CFString: Any] {
    [kSecClass: kSecClassGenericPassword, kSecAttrService: service, kSecAttrAccount: name, kSecUseDataProtectionKeychain: true]
  }

  public func get(account name: String) throws -> Data? {
    var query = query(name)
    (query[kSecReturnData], query[kSecMatchLimit]) = (true, kSecMatchLimitOne)
    var found: CFTypeRef?
    switch SecItemCopyMatching(query as CFDictionary, &found) {
    case errSecSuccess: return found as? Data
    case errSecItemNotFound: return nil
    case let status: throw EngineError(EngineError.keystore)
    }
  }

  public func set(account name: String, secret value: Data) throws {
    let changed = SecItemUpdate(query(name) as CFDictionary, [kSecValueData: value] as CFDictionary)
    if changed == errSecSuccess { return }
    guard changed == errSecItemNotFound else { throw EngineError(EngineError.keystore) }
    var item = query(name)
    (item[kSecValueData], item[kSecAttrAccessible]) = (value, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly)
    let added = SecItemAdd(item as CFDictionary, nil)
    guard added == errSecSuccess else { throw EngineError(EngineError.keystore) }
  }

  /// Every secret of this service, as a phone that is new has none: for the walk's tests.
  public func removeAll() throws {
    let status = SecItemDelete([kSecClass: kSecClassGenericPassword, kSecAttrService: service, kSecUseDataProtectionKeychain: true] as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else { throw EngineError(EngineError.keystore) }
  }

  public func delete(account name: String) throws {
    let status = SecItemDelete(query(name) as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else { throw EngineError(EngineError.keystore) }
  }
}

/// What the app remembers from one start to the next that is no secret and nothing of the account's content: the phone's own
/// defaults, or a test's.
public protocol Remembers: AnyObject {
  func bool(forKey key: String) -> Bool
  func set(_ value: Bool, forKey key: String)
}

extension UserDefaults: Remembers {}
