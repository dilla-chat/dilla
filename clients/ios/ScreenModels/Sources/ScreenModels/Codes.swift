/// The codes of the server and of the engine: those that a page may show. The same as in `clients/phone-core/cases/codes.json`, which has
/// them for both phones.
public enum OwnCodes {
  /// The code, if it is one of our own. Any other is a text that somebody else chose, of any length.
  public static func own(_ code: String) -> String? { all.contains(code) ? code : nil }

  public static let all: Set<String> = [
    "E_ASSET_LIMIT", "E_BACKUP_CONFLICT", "E_BINDING_INVALID", "E_BOT_DUPLICATE", "E_BOT_KEY_STALE", "E_BOT_NOT_MOVABLE",
    "E_BOT_OFFLINE", "E_BUSY", "E_CALL_FULL", "E_CALL_NOT_ALONE", "E_CALL_SHARERS_FULL", "E_CHANNEL_MODE", "E_COMMITMENT_INVALID",
    "E_COMMIT_CONFLICT", "E_COMMIT_INVALID", "E_COMMIT_REQUIRED", "E_CONFLICT", "E_CORE_NO_IDENTITY", "E_CORE_POISONED",
    "E_CORE_STATE", "E_CREDENTIAL", "E_DECODE", "E_ENVELOPE_LIMIT", "E_ENVELOPE_SHAPE", "E_ENVELOPE_TYPE", "E_FACTOR_REQUIRED",
    "E_FORBIDDEN", "E_FORGET_STORE", "E_FRAME_LIMIT", "E_GROUP_CLOSED", "E_GROUP_EXISTS", "E_INTERNAL", "E_INVALID_REQUEST",
    "E_INVITE_INVALID", "E_IN_USE", "E_KEYCHAIN", "E_KEYPACKAGES_EXHAUSTED", "E_LEAF_NOT_CURRENT", "E_MODE_READABLE", "E_NETWORK",
    "E_NOT_BOT_CHANNEL", "E_NOT_FOUND", "E_NOT_UPLOADER", "E_PASSKEY_OTHER_ACCOUNT", "E_PASSKEY_UNKNOWN",
    "E_PROVISIONAL_OUTSIDE_PAIRING", "E_PRUNED", "E_RATE_LIMITED", "E_RELEASES_UNAVAILABLE", "E_REMOVAL_PROOF_EXPIRED",
    "E_REMOVE_PENDING", "E_SESSION_REVOKED", "E_STEP_UP", "E_STORAGE_FULL", "E_STORE", "E_TARGET_NO_FACTOR", "E_TOO_LARGE",
    "E_UNAUTHENTICATED", "E_UNAVAILABLE", "E_UPGRADE_REQUIRED", "E_VERSION",
  ]
}
