-- name: CreateSession :exec
INSERT INTO sessions (token_hash, device_id, user_id, scope, tier, created, expires, idle_expires)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8);

-- name: GetSessionByHash :one
-- The account's factor_owed rides along on the one primary-key join, so Sessions.Resolve learns
-- whether the account owes a second factor without a second query (web3.6 S1). So does the end of a password that the
-- host reset, which the gateway watches.
SELECT s.*, u.factor_owed, p.reset_expires FROM sessions s JOIN users u ON u.id = s.user_id
LEFT JOIN password_credentials p ON p.user_id = s.user_id
WHERE s.token_hash = $1 AND s.expires > $2 AND s.idle_expires > $3;

-- name: SetSessionVersions :execrows
UPDATE sessions SET wire_version = $1, e2ee_version = $2, media_version = $3 WHERE token_hash = $4;

-- name: TouchSession :exec
UPDATE sessions SET idle_expires = $1 WHERE token_hash = $2;

-- name: DeleteSession :exec
DELETE FROM sessions WHERE token_hash = $1;

-- name: DeleteSessionsByDevice :execrows
DELETE FROM sessions WHERE device_id = $1;

-- name: DeleteSessionsByUser :execrows
DELETE FROM sessions WHERE user_id = $1;

-- name: CountSessionsByDevice :one
SELECT count(*) FROM sessions WHERE device_id = $1;

-- name: DeviceHasSession :one
-- Whether the device holds a session of the scope that is still good.
SELECT EXISTS (SELECT 1 FROM sessions WHERE device_id = $1 AND scope = $2 AND expires > $3 AND idle_expires > $4);

-- name: DeleteOldestSessionForDevice :exec
DELETE FROM sessions WHERE token_hash = (
  SELECT s.token_hash FROM sessions s WHERE s.device_id = $1 ORDER BY s.created LIMIT 1
);

-- name: PruneSessions :execrows
DELETE FROM sessions WHERE expires <= $1 OR idle_expires <= $2;
