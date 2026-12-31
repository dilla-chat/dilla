-- name: CreateSession :exec
INSERT INTO sessions (token_hash, device_id, user_id, scope, tier, created, expires, idle_expires)
VALUES (?, ?, ?, ?, ?, ?, ?, ?);

-- name: GetSessionByHash :one
-- The account's factor_owed rides along on the one primary-key join, so Sessions.Resolve learns
-- whether the account owes a second factor without a second query (web3.6 S1). So does the end of a password that the
-- host reset, which the gateway watches.
SELECT s.*, u.factor_owed, p.reset_expires FROM sessions s JOIN users u ON u.id = s.user_id
LEFT JOIN password_credentials p ON p.user_id = s.user_id
WHERE s.token_hash = ? AND s.expires > ? AND s.idle_expires > ?;

-- name: SetSessionVersions :execrows
UPDATE sessions SET wire_version = ?, e2ee_version = ?, media_version = ? WHERE token_hash = ?;

-- name: TouchSession :exec
UPDATE sessions SET idle_expires = ? WHERE token_hash = ?;

-- name: DeleteSession :exec
DELETE FROM sessions WHERE token_hash = ?;

-- name: DeleteSessionsByDevice :execrows
DELETE FROM sessions WHERE device_id = ?;

-- name: DeleteSessionsByUser :execrows
DELETE FROM sessions WHERE user_id = ?;

-- name: CountSessionsByDevice :one
SELECT count(*) FROM sessions WHERE device_id = ?;

-- name: DeviceHasSession :one
-- Whether the device holds a session of the scope that is still good.
SELECT EXISTS (SELECT 1 FROM sessions WHERE device_id = ? AND scope = ? AND expires > ? AND idle_expires > ?);

-- name: DeleteOldestSessionForDevice :exec
DELETE FROM sessions WHERE token_hash = (
  SELECT s.token_hash FROM sessions s WHERE s.device_id = ? ORDER BY s.created LIMIT 1
);

-- name: PruneSessions :execrows
DELETE FROM sessions WHERE expires <= ? OR idle_expires <= ?;
