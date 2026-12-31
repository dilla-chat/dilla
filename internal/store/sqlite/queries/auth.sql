-- name: PutPasswordCredential :exec
INSERT INTO password_credentials (user_id, phc, updated) VALUES (?, ?, ?)
ON CONFLICT (user_id) DO UPDATE SET phc = excluded.phc, updated = excluded.updated, reset_expires = NULL;

-- name: GetPasswordCredential :one
SELECT phc FROM password_credentials WHERE user_id = ?;

-- name: GetPassword :one
SELECT phc, reset_expires FROM password_credentials WHERE user_id = ?;

-- name: ResetPasswordCredential :execrows
-- Only for an account that has a password.
UPDATE password_credentials SET phc = ?, updated = ?, reset_expires = ? WHERE user_id = ?;

-- name: ChangePasswordCredential :exec
-- Fix round 2 (security L1): a change writes the new hash and its change time in one statement.
INSERT INTO password_credentials (user_id, phc, updated, changed_at) VALUES (?, ?, ?, ?)
ON CONFLICT (user_id) DO UPDATE SET phc = excluded.phc, updated = excluded.updated, changed_at = excluded.changed_at,
  reset_expires = NULL;

-- name: GetPasswordChangedAt :one
SELECT changed_at FROM password_credentials WHERE user_id = ?;

-- name: PutTOTP :exec
INSERT INTO totp_secrets (user_id, secret, digits, period, algorithm, confirmed_at, last_counter, created)
VALUES (?, ?, ?, ?, ?, ?, ?, ?)
ON CONFLICT (user_id) DO UPDATE SET secret = excluded.secret, digits = excluded.digits,
  period = excluded.period, algorithm = excluded.algorithm, confirmed_at = excluded.confirmed_at,
  last_counter = excluded.last_counter;

-- name: GetTOTP :one
SELECT * FROM totp_secrets WHERE user_id = ?;

-- name: ConsumeTOTPCounter :execrows
UPDATE totp_secrets SET last_counter = ? WHERE user_id = ? AND last_counter < ?;

-- name: DeleteRecoveryCodes :execrows
DELETE FROM recovery_codes WHERE user_id = ?;

-- name: PutRecoveryCode :exec
INSERT INTO recovery_codes (user_id, code_hash, created, used_at) VALUES (?, ?, ?, NULL);

-- name: ConsumeRecoveryCode :execrows
UPDATE recovery_codes SET used_at = ? WHERE user_id = ? AND code_hash = ? AND used_at IS NULL;

-- name: ListRecoveryCodes :many
SELECT code_hash, created FROM recovery_codes WHERE user_id = ? ORDER BY code_hash;

-- name: CountRecoveryCodes :one
SELECT count(*) FROM recovery_codes WHERE user_id = ? AND used_at IS NULL;

-- name: PutWebauthnUser :exec
-- DO NOTHING, not DO UPDATE: a user handle is minted once and never rotated.
-- The authenticator stores the handle it saw at registration, so overwriting it
-- on a later ceremony makes GetWebauthnUserByHandle miss and permanently breaks
-- discoverable login for that account (deviation ID11).
INSERT INTO webauthn_users (rp_id, user_id, user_handle, created) VALUES (?, ?, ?, ?)
ON CONFLICT (rp_id, user_id) DO NOTHING;

-- name: GetWebauthnUserHandle :one
SELECT user_handle FROM webauthn_users WHERE rp_id = ? AND user_id = ?;

-- name: GetWebauthnUserByHandle :one
SELECT user_id FROM webauthn_users WHERE rp_id = ? AND user_handle = ?;

-- name: PutWebauthnCredential :exec
INSERT INTO webauthn_credentials (cred_id, rp_id, user_id, public_key, sign_count, attestation_type, attestation_format, transports, flags, extensions_json, name, created, last_used)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?);

-- name: ListWebauthnCredentials :many
SELECT * FROM webauthn_credentials WHERE rp_id = ? AND user_id = ? ORDER BY created;

-- name: GetWebauthnCredential :one
SELECT * FROM webauthn_credentials WHERE cred_id = ?;

-- name: UpdateWebauthnCredential :exec
UPDATE webauthn_credentials SET sign_count = ?, flags = ?, last_used = ? WHERE cred_id = ?;

-- name: PutCeremony :exec
INSERT INTO webauthn_ceremonies (id, kind, user_id, session_json, created, expires)
VALUES (?, ?, ?, ?, ?, ?);

-- name: GetCeremony :one
SELECT * FROM webauthn_ceremonies WHERE id = ? AND expires > ?;

-- name: DeleteCeremony :execrows
DELETE FROM webauthn_ceremonies WHERE id = ?;

-- name: PruneCeremonies :execrows
DELETE FROM webauthn_ceremonies WHERE expires <= ?;

-- name: CountOpenDiscoverableLogins :one
SELECT COUNT(*) FROM webauthn_ceremonies WHERE user_id IS NULL AND kind = 1 AND expires > ?;

-- name: CountOpenUserCeremonies :one
SELECT COUNT(*) FROM webauthn_ceremonies WHERE user_id = ? AND expires > ?;

-- name: EvictOldestDiscoverableLogins :execrows
DELETE FROM webauthn_ceremonies WHERE id IN (
  SELECT c.id FROM webauthn_ceremonies c
  WHERE c.user_id IS NULL AND c.kind = 1 AND c.expires > sqlc.arg(now) AND c.id <> sqlc.arg(keep)
  ORDER BY c.created, c.id LIMIT sqlc.arg(n)
);

-- name: EvictOldestUserCeremonies :execrows
DELETE FROM webauthn_ceremonies WHERE id IN (
  SELECT c.id FROM webauthn_ceremonies c
  WHERE c.user_id = sqlc.arg(user_id) AND c.expires > sqlc.arg(now) AND c.id <> sqlc.arg(keep)
  ORDER BY c.created, c.id LIMIT sqlc.arg(n)
);

-- name: PutOIDCIdentity :exec
INSERT INTO oidc_identities (issuer, subject, user_id, created) VALUES (?, ?, ?, ?)
ON CONFLICT (issuer, subject) DO NOTHING;

-- name: GetOIDCIdentity :one
SELECT user_id FROM oidc_identities WHERE issuer = ? AND subject = ?;

-- name: RecordLoginAttempt :exec
-- An attempt that ends after the account was deleted counts for the address alone, as one for a name nobody has.
INSERT INTO login_attempts (user_id, ip, method, ok, at) VALUES (
  (SELECT u.id FROM users u WHERE u.id = sqlc.narg(user_id) AND u.deleted_at IS NULL),
  sqlc.arg(ip), sqlc.arg(method), sqlc.arg(ok), sqlc.arg(at));

-- name: CountLoginFailures :one
SELECT count(*) FROM login_attempts WHERE user_id = ? AND ok = 0 AND at >= ?;

-- name: PruneLoginAttempts :execrows
-- Among the max_rows oldest rows alone, which the primary key finds: rows get their ids in the order of time. So the sweep
-- never reads the table, and needs no index on `at`. A row from after `later` was written by a clock that ran ahead; it
-- goes too, because it would stand before all that comes after it.
DELETE FROM login_attempts
WHERE (login_attempts.at < sqlc.arg(before) OR login_attempts.at > sqlc.arg(later))
  AND id IN (SELECT o.id FROM login_attempts o ORDER BY o.id LIMIT sqlc.arg(max_rows));

-- name: ClearLoginFailures :exec
DELETE FROM login_attempts WHERE user_id = ? AND ok = 0;

-- name: DeleteLoginAttemptsByUser :execrows
DELETE FROM login_attempts WHERE user_id = ?;

-- name: AddSignInChange :one
INSERT INTO sign_in_changes (user_id, kind, name, device_id, passkey, at) VALUES (
  sqlc.arg(user_id), sqlc.arg(kind), sqlc.narg(name), sqlc.narg(device_id), sqlc.narg(passkey), sqlc.arg(at))
RETURNING id;

-- name: ListSignInChanges :many
-- New backup codes (kind 4) take the places that the other kinds leave: one old code buys a whole set of new ones, so a
-- hundred such rows are cheap and would push the passkey that somebody added out of the list.
SELECT * FROM sign_in_changes WHERE id IN (
  SELECT c.id FROM sign_in_changes c WHERE c.user_id = sqlc.arg(user_id) ORDER BY c.kind = 4, c.id DESC LIMIT sqlc.arg(max_rows)
) ORDER BY id DESC;

-- name: PruneSignInChanges :execrows
-- It reads the whole table, once an hour. Nothing limits how many rows an account makes, but each is a confirmed request.
DELETE FROM sign_in_changes WHERE at < sqlc.arg(before);

-- name: DeleteSignInChangesByUser :execrows
DELETE FROM sign_in_changes WHERE user_id = ?;

-- name: DeleteTOTP :execrows
DELETE FROM totp_secrets WHERE user_id = ?;

-- name: DeleteWebauthnCredential :execrows
-- Only the caller's own row: a credential id another account holds deletes nothing.
DELETE FROM webauthn_credentials WHERE user_id = ? AND cred_id = ?;

-- name: DeleteWebauthnCredentialsByUser :execrows
DELETE FROM webauthn_credentials WHERE user_id = ?;

-- name: LockCeremonies :exec
-- SQLite serialises writers already (one write connection, immediate transactions): a no-op kept so both engines
-- expose the same Querier; Postgres takes a transaction-scoped advisory lock.
SELECT CAST(sqlc.arg(key) AS INTEGER);

-- name: DeletePasswordCredential :execrows
DELETE FROM password_credentials WHERE user_id = ?;

-- name: DeleteWebauthnUsersByUser :execrows
DELETE FROM webauthn_users WHERE user_id = ?;

-- name: DeleteCeremoniesByUser :execrows
DELETE FROM webauthn_ceremonies WHERE user_id = ?;

-- name: DeleteOIDCIdentitiesByUser :execrows
DELETE FROM oidc_identities WHERE user_id = ?;
