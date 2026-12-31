-- name: PutPasswordCredential :exec
INSERT INTO password_credentials (user_id, phc, updated) VALUES ($1, $2, $3)
ON CONFLICT (user_id) DO UPDATE SET phc = excluded.phc, updated = excluded.updated, reset_expires = NULL;

-- name: GetPasswordCredential :one
SELECT phc FROM password_credentials WHERE user_id = $1;

-- name: GetPassword :one
SELECT phc, reset_expires FROM password_credentials WHERE user_id = $1;

-- name: ResetPasswordCredential :execrows
-- Only for an account that has a password.
UPDATE password_credentials SET phc = $1, updated = $2, reset_expires = $3 WHERE user_id = $4;

-- name: ChangePasswordCredential :exec
-- Fix round 2 (security L1): a change writes the new hash and its change time in one statement.
INSERT INTO password_credentials (user_id, phc, updated, changed_at) VALUES ($1, $2, $3, $4)
ON CONFLICT (user_id) DO UPDATE SET phc = excluded.phc, updated = excluded.updated, changed_at = excluded.changed_at,
  reset_expires = NULL;

-- name: GetPasswordChangedAt :one
SELECT changed_at FROM password_credentials WHERE user_id = $1;

-- name: PutTOTP :exec
INSERT INTO totp_secrets (user_id, secret, digits, period, algorithm, confirmed_at, last_counter, created)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
ON CONFLICT (user_id) DO UPDATE SET secret = excluded.secret, digits = excluded.digits,
  period = excluded.period, algorithm = excluded.algorithm, confirmed_at = excluded.confirmed_at,
  last_counter = excluded.last_counter;

-- name: GetTOTP :one
SELECT * FROM totp_secrets WHERE user_id = $1;

-- name: ConsumeTOTPCounter :execrows
UPDATE totp_secrets SET last_counter = $1 WHERE user_id = $2 AND last_counter < $3;

-- name: DeleteRecoveryCodes :execrows
DELETE FROM recovery_codes WHERE user_id = $1;

-- name: PutRecoveryCode :exec
INSERT INTO recovery_codes (user_id, code_hash, created, used_at) VALUES ($1, $2, $3, NULL);

-- name: ConsumeRecoveryCode :execrows
UPDATE recovery_codes SET used_at = $1 WHERE user_id = $2 AND code_hash = $3 AND used_at IS NULL;

-- name: ListRecoveryCodes :many
SELECT code_hash, created FROM recovery_codes WHERE user_id = $1 ORDER BY code_hash;

-- name: CountRecoveryCodes :one
SELECT count(*) FROM recovery_codes WHERE user_id = $1 AND used_at IS NULL;

-- name: PutWebauthnUser :exec
-- DO NOTHING, not DO UPDATE: a user handle is minted once and never rotated.
-- The authenticator stores the handle it saw at registration, so overwriting it
-- on a later ceremony makes GetWebauthnUserByHandle miss and permanently breaks
-- discoverable login for that account (deviation ID11).
INSERT INTO webauthn_users (rp_id, user_id, user_handle, created) VALUES ($1, $2, $3, $4)
ON CONFLICT (rp_id, user_id) DO NOTHING;

-- name: GetWebauthnUserHandle :one
SELECT user_handle FROM webauthn_users WHERE rp_id = $1 AND user_id = $2;

-- name: GetWebauthnUserByHandle :one
SELECT user_id FROM webauthn_users WHERE rp_id = $1 AND user_handle = $2;

-- name: PutWebauthnCredential :exec
INSERT INTO webauthn_credentials (cred_id, rp_id, user_id, public_key, sign_count, attestation_type, attestation_format, transports, flags, extensions_json, name, created, last_used)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13);

-- name: ListWebauthnCredentials :many
SELECT * FROM webauthn_credentials WHERE rp_id = $1 AND user_id = $2 ORDER BY created;

-- name: GetWebauthnCredential :one
SELECT * FROM webauthn_credentials WHERE cred_id = $1;

-- name: UpdateWebauthnCredential :exec
UPDATE webauthn_credentials SET sign_count = $1, flags = $2, last_used = $3 WHERE cred_id = $4;

-- name: PutCeremony :exec
INSERT INTO webauthn_ceremonies (id, kind, user_id, session_json, created, expires)
VALUES ($1, $2, $3, $4, $5, $6);

-- name: GetCeremony :one
SELECT * FROM webauthn_ceremonies WHERE id = $1 AND expires > $2;

-- name: DeleteCeremony :execrows
DELETE FROM webauthn_ceremonies WHERE id = $1;

-- name: PruneCeremonies :execrows
DELETE FROM webauthn_ceremonies WHERE expires <= $1;

-- name: CountOpenDiscoverableLogins :one
SELECT COUNT(*) FROM webauthn_ceremonies WHERE user_id IS NULL AND kind = 1 AND expires > $1;

-- name: CountOpenUserCeremonies :one
SELECT COUNT(*) FROM webauthn_ceremonies WHERE user_id = $1 AND expires > $2;

-- name: EvictOldestDiscoverableLogins :execrows
DELETE FROM webauthn_ceremonies WHERE id IN (
  SELECT c.id FROM webauthn_ceremonies c
  WHERE c.user_id IS NULL AND c.kind = 1 AND c.expires > sqlc.arg(now) AND c.id <> sqlc.arg(keep)
  ORDER BY c.created, c.id LIMIT sqlc.arg(n)::bigint
);

-- name: EvictOldestUserCeremonies :execrows
DELETE FROM webauthn_ceremonies WHERE id IN (
  SELECT c.id FROM webauthn_ceremonies c
  WHERE c.user_id = sqlc.arg(user_id) AND c.expires > sqlc.arg(now) AND c.id <> sqlc.arg(keep)
  ORDER BY c.created, c.id LIMIT sqlc.arg(n)::bigint
);

-- name: LockCeremonies :exec
SELECT pg_advisory_xact_lock(sqlc.arg(key)::bigint);

-- name: PutOIDCIdentity :exec
INSERT INTO oidc_identities (issuer, subject, user_id, created) VALUES ($1, $2, $3, $4)
ON CONFLICT (issuer, subject) DO NOTHING;

-- name: GetOIDCIdentity :one
SELECT user_id FROM oidc_identities WHERE issuer = $1 AND subject = $2;

-- name: RecordLoginAttempt :exec
-- An attempt that ends after the account was deleted counts for the address alone, as one for a name nobody has.
-- FOR KEY SHARE waits for a deletion that is under way, and then sees it.
INSERT INTO login_attempts (user_id, ip, method, ok, at) VALUES (
  (SELECT u.id FROM users u WHERE u.id = sqlc.narg(user_id) AND u.deleted_at IS NULL FOR KEY SHARE),
  sqlc.arg(ip), sqlc.arg(method), sqlc.arg(ok), sqlc.arg(at));

-- name: CountLoginFailures :one
SELECT count(*) FROM login_attempts WHERE user_id = $1 AND ok = 0 AND at >= $2;

-- name: PruneLoginAttempts :execrows
-- Among the max_rows oldest rows alone, which the primary key finds: rows get their ids in the order of time. So the sweep
-- never reads the table, and needs no index on `at`. A row from after `later` was written by a clock that ran ahead; it
-- goes too, because it would stand before all that comes after it.
-- SKIP LOCKED: a sign-in or a deletion that is removing the same rows is not waited for, so the two cannot deadlock.
WITH oldest AS MATERIALIZED (
  SELECT id FROM login_attempts ORDER BY id LIMIT sqlc.arg(max_rows)::bigint FOR UPDATE SKIP LOCKED
)
DELETE FROM login_attempts
WHERE id IN (SELECT oldest.id FROM oldest) AND (at < sqlc.arg(before)::bigint OR at > sqlc.arg(later)::bigint);

-- name: ClearLoginFailures :exec
DELETE FROM login_attempts WHERE user_id = $1 AND ok = 0;

-- name: DeleteLoginAttemptsByUser :execrows
DELETE FROM login_attempts WHERE user_id = $1;

-- name: AddSignInChange :one
INSERT INTO sign_in_changes (user_id, kind, name, device_id, passkey, at) VALUES (
  sqlc.arg(user_id), sqlc.arg(kind), sqlc.narg(name), sqlc.narg(device_id), sqlc.narg(passkey), sqlc.arg(at))
RETURNING id;

-- name: ListSignInChanges :many
-- New backup codes (kind 4) take the places that the other kinds leave: one old code buys a whole set of new ones, so a
-- hundred such rows are cheap and would push the passkey that somebody added out of the list.
SELECT * FROM sign_in_changes WHERE id IN (
  SELECT c.id FROM sign_in_changes c WHERE c.user_id = sqlc.arg(user_id) ORDER BY c.kind = 4, c.id DESC LIMIT sqlc.arg(max_rows)::bigint
) ORDER BY id DESC;

-- name: PruneSignInChanges :execrows
-- It reads the whole table, once an hour. Nothing limits how many rows an account makes, but each is a confirmed request.
-- SKIP LOCKED: a deletion that is removing the same rows is not waited for, so the two cannot deadlock.
WITH old AS MATERIALIZED (
  SELECT id FROM sign_in_changes WHERE at < sqlc.arg(before)::bigint FOR UPDATE SKIP LOCKED
)
DELETE FROM sign_in_changes WHERE id IN (SELECT old.id FROM old);

-- name: DeleteSignInChangesByUser :execrows
DELETE FROM sign_in_changes WHERE user_id = $1;

-- name: DeleteTOTP :execrows
DELETE FROM totp_secrets WHERE user_id = $1;

-- name: DeleteWebauthnCredential :execrows
-- Only the caller's own row: a credential id another account holds deletes nothing.
DELETE FROM webauthn_credentials WHERE user_id = $1 AND cred_id = $2;

-- name: DeleteWebauthnCredentialsByUser :execrows
DELETE FROM webauthn_credentials WHERE user_id = $1;

-- name: DeletePasswordCredential :execrows
DELETE FROM password_credentials WHERE user_id = $1;

-- name: DeleteWebauthnUsersByUser :execrows
DELETE FROM webauthn_users WHERE user_id = $1;

-- name: DeleteCeremoniesByUser :execrows
DELETE FROM webauthn_ceremonies WHERE user_id = $1;

-- name: DeleteOIDCIdentitiesByUser :execrows
DELETE FROM oidc_identities WHERE user_id = $1;
