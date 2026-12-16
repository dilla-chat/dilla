-- Blobs, blob references and tombstones (Plan 2 task 10, 00010_blobs.sql). Every column in a
-- statement with a subquery is qualified: sqlc's analyser calls a bare blob_id ambiguous as soon
-- as a second table is in scope (gap-47 section 19.4, C11).

-- name: PutBlob :exec
-- Content addressing makes a second insert of the same id the same object, so it is a no-op
-- rather than a conflict: two uploads of the same bytes may race to here.
INSERT INTO blobs (blob_id, size, storage_ref, created, unref_since)
VALUES ($1, $2, $3, $4, $5)
ON CONFLICT (blob_id) DO NOTHING;

-- name: GetBlob :one
SELECT blob_id, size, storage_ref, created, unref_since FROM blobs WHERE blob_id = $1;

-- name: PutBlobRef :exec
-- One reference per (blob, channel); a repeat keeps the first uploader.
INSERT INTO blob_refs (blob_id, channel_id, uploader_device, mime, created)
VALUES ($1, $2, $3, $4, $5)
ON CONFLICT (blob_id, channel_id) DO NOTHING;

-- name: PutPendingBlobRef :exec
-- dilla-web-2b (L-SQL-31): a PUT's reference, pending until its uploader confirms it. A repeat
-- keeps the first row, pending or confirmed.
INSERT INTO blob_refs (blob_id, channel_id, uploader_device, mime, created, confirmed)
VALUES ($1, $2, $3, $4, $5, 0)
ON CONFLICT (blob_id, channel_id) DO NOTHING;

-- name: ConfirmBlobRef :execrows
UPDATE blob_refs SET confirmed = 1 WHERE blob_id = $1 AND channel_id = $2;

-- name: GetBlobRef :one
SELECT blob_id, channel_id, uploader_device, mime, created, confirmed
FROM blob_refs WHERE blob_id = $1 AND channel_id = $2;

-- name: DeleteBlobRef :exec
DELETE FROM blob_refs WHERE blob_id = $1 AND channel_id = $2;

-- name: CountBlobRefs :one
SELECT COUNT(*) FROM blob_refs WHERE blob_id = $1;

-- name: MarkBlobUnreferenced :exec
-- Sets the mark only when no reference is left, and only when it is not already set, so a
-- repeated delete cannot push collection back.
UPDATE blobs SET unref_since = sqlc.arg(at)
WHERE blobs.blob_id = sqlc.arg(blob_id)
  AND blobs.unref_since IS NULL
  AND NOT EXISTS (SELECT 1 FROM blob_refs WHERE blob_refs.blob_id = blobs.blob_id)
  AND NOT EXISTS (SELECT 1 FROM community_blob_refs WHERE community_blob_refs.blob_id = blobs.blob_id)
  AND NOT EXISTS (SELECT 1 FROM user_avatar_refs WHERE user_avatar_refs.blob_id = blobs.blob_id);

-- name: ClearBlobUnreferenced :exec
UPDATE blobs SET unref_since = NULL WHERE blobs.blob_id = $1;

-- name: ListCollectableBlobs :many
-- dilla-web-2a (L-SQL-21): a blob a backups row names is never collectable; backups have no blob_refs row.
SELECT blobs.blob_id, blobs.size, blobs.storage_ref, blobs.created, blobs.unref_since FROM blobs
WHERE blobs.unref_since IS NOT NULL AND blobs.unref_since < sqlc.arg(before)::bigint
  AND NOT EXISTS (SELECT 1 FROM blob_refs WHERE blob_refs.blob_id = blobs.blob_id)
  AND NOT EXISTS (SELECT 1 FROM community_blob_refs WHERE community_blob_refs.blob_id = blobs.blob_id)
  AND NOT EXISTS (SELECT 1 FROM user_avatar_refs WHERE user_avatar_refs.blob_id = blobs.blob_id)
  AND NOT EXISTS (SELECT 1 FROM backups WHERE backups.blob_id = blobs.blob_id)
ORDER BY blobs.unref_since
LIMIT sqlc.arg(max_rows)::bigint;

-- name: ListBlobs :many
-- Plan 2 task 12: the backup's walk over every blob row, in blob_id byte order (bytea compares
-- bytewise), resumed after the last id of the previous page. An empty after sorts first.
SELECT blobs.blob_id, blobs.size, blobs.storage_ref, blobs.created, blobs.unref_since FROM blobs
WHERE blobs.blob_id > sqlc.arg(after)
ORDER BY blobs.blob_id
LIMIT sqlc.arg(max_rows)::bigint;

-- name: DeleteBlob :execrows
DELETE FROM blobs WHERE blob_id = $1;

-- name: PutBlobTombstone :exec
-- The first purge's record stands.
INSERT INTO blob_tombstones (blob_id, reason, by_user, created)
VALUES ($1, $2, $3, $4)
ON CONFLICT (blob_id) DO NOTHING;

-- name: GetBlobTombstone :one
-- COUNT, not EXISTS: EXISTS is int64 on SQLite and bool on Postgres, and the two Querier
-- interfaces must stay identical.
SELECT COUNT(*) FROM blob_tombstones WHERE blob_id = $1;

-- name: UserBlobBytes :one
-- The quota counts each distinct blob a user uploaded once, however many
-- channels they published it into, and the user's own backup objects with them (dilla-web-2a
-- boundary ruling 2): a replaced state object leaves the count with its row. SUM over BIGINT is
-- NUMERIC on Postgres; the cast keeps it int64 like the SQLite twin. The archive (kinds 2 and 3)
-- is not counted here but by UserArchiveBytes (Part C wave 3). A history blob's reference counts
-- like an attachment's, on top of the claim's daily volume (Part C wave 4 final review I1).
-- A community asset and a profile picture count too, except for a deleted account.
SELECT CAST(COALESCE(SUM(b.size), 0) AS BIGINT) FROM blobs b
WHERE b.blob_id IN (
  SELECT r.blob_id FROM blob_refs r
  JOIN devices d ON d.id = r.uploader_device
  WHERE d.user_id = sqlc.arg(user_id)
  UNION
  SELECT k.blob_id FROM backups k
  WHERE k.user_id = sqlc.arg(user_id) AND k.kind NOT IN (2, 3)
  UNION
  SELECT c.blob_id FROM community_blob_refs c
  JOIN users u ON u.id = c.uploader_user
  WHERE c.uploader_user = sqlc.arg(user_id) AND u.deleted_at IS NULL
  UNION
  SELECT a.blob_id FROM user_avatar_refs a
  JOIN users ua ON ua.id = a.user_id
  WHERE a.user_id = sqlc.arg(user_id) AND ua.deleted_at IS NULL
);

-- name: UserArchiveBytes :one
-- What backups.archive_quota_bytes_per_user bounds: each distinct blob the user's archive rows
-- (kind 2 chunks of every device, the kind 3 manifest) name, counted once. A range of the
-- backups primary key (user_id, kind, ...) and a blobs primary-key probe per row: no column.
SELECT CAST(COALESCE(SUM(b.size), 0) AS BIGINT) FROM blobs b
WHERE b.blob_id IN (
  SELECT k.blob_id FROM backups k
  WHERE k.user_id = sqlc.arg(user_id) AND k.kind IN (2, 3)
);

-- name: UserReferencesBlob :one
-- Whether the user already references the blob in some channel, so the bytes already count
-- toward their quota. COUNT, not EXISTS, for the reason GetBlobTombstone gives. A history blob's
-- reference is one: it counts toward the quota too (Part C wave 4 final review I1).
SELECT COUNT(*) FROM blob_refs r
JOIN devices d ON d.id = r.uploader_device
WHERE r.blob_id = sqlc.arg(blob_id) AND d.user_id = sqlc.arg(user_id);

-- name: InstanceBlobBytes :one
-- Fix wave C7: blobs.store_max_bytes. Every row counts, referenced or not: an orphaned or
-- unreferenced blob's file is on disk until the sweeper collects it. The cast keeps SUM's
-- NUMERIC an int64, as UserBlobBytes does.
SELECT CAST(COALESCE(SUM(size), 0) AS BIGINT) FROM blobs;

-- name: DeleteAllBlobRefs :execrows
-- P2-D18 (Plan 2 task 11): the admin purge removes every reference to the blob, in every
-- channel, in one statement.
DELETE FROM blob_refs WHERE blob_id = $1;

-- name: ListBlobRetentionPolicies :many
-- Plan 2 task 11, R28: the policy of every live community that still holds a reference in a
-- live channel, so the sweeper parses one policy per community rather than one per reference.
SELECT communities.id, communities.policy_json FROM communities
WHERE communities.deleted_at IS NULL
  AND EXISTS (
    SELECT 1 FROM channels JOIN blob_refs ON blob_refs.channel_id = channels.id
    WHERE channels.community_id = communities.id AND channels.deleted_at IS NULL
  )
ORDER BY communities.id;

-- name: ListExpiredBlobRefs :many
-- A community's references created strictly before the retention cutoff, oldest first.
SELECT blob_refs.blob_id, blob_refs.channel_id, blob_refs.uploader_device, blob_refs.mime,
       blob_refs.created, blob_refs.confirmed
FROM blob_refs
JOIN channels ON channels.id = blob_refs.channel_id
JOIN communities ON communities.id = channels.community_id
WHERE communities.id = sqlc.arg(community_id)
  AND blob_refs.created < sqlc.arg(before)::bigint
ORDER BY blob_refs.created, blob_refs.channel_id, blob_refs.blob_id
LIMIT sqlc.arg(max_rows)::bigint;

-- name: ListBlobRefsOfDeletedChannels :many
-- Channels are tombstoned, never removed, so the ON DELETE CASCADE on blob_refs never fires:
-- the sweeper drops a deleted channel's references itself.
SELECT blob_refs.blob_id, blob_refs.channel_id, blob_refs.uploader_device, blob_refs.mime,
       blob_refs.created, blob_refs.confirmed
FROM blob_refs
JOIN channels ON channels.id = blob_refs.channel_id
WHERE channels.deleted_at IS NOT NULL
ORDER BY blob_refs.created, blob_refs.channel_id, blob_refs.blob_id
LIMIT sqlc.arg(max_rows)::bigint;

-- name: ListPendingBlobRefs :many
-- dilla-web-2b (L-SQL-31): references their uploader never confirmed, created strictly before the
-- cutoff, oldest first; the sweeper drops them after blobs.pending_ttl.
SELECT blob_refs.blob_id, blob_refs.channel_id, blob_refs.uploader_device, blob_refs.mime,
       blob_refs.created, blob_refs.confirmed
FROM blob_refs
WHERE blob_refs.confirmed = 0 AND blob_refs.created < sqlc.arg(before)::bigint
ORDER BY blob_refs.created, blob_refs.channel_id, blob_refs.blob_id
LIMIT sqlc.arg(max_rows)::bigint;

-- name: PutBackup :exec
-- One row per (user, kind, device, chunk); a re-upload of the same chunk replaces it. The caller
-- decides the version (Part C: compare-and-swap for kinds 3 to 7, under the user lock).
INSERT INTO backups (user_id, kind, device_id, chunk_seq, blob_id, manifest_sig, created, version)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
ON CONFLICT (user_id, kind, device_id, chunk_seq) DO UPDATE SET
  blob_id = excluded.blob_id, manifest_sig = excluded.manifest_sig, created = excluded.created,
  version = excluded.version;

-- name: ListBackups :many
SELECT user_id, kind, device_id, chunk_seq, blob_id, manifest_sig, created, version
FROM backups WHERE user_id = $1 AND kind = $2
ORDER BY device_id, chunk_seq;

-- name: InsertBackup :exec
-- dilla-web-2a (L-SQL-21, F3, Q27): the root object is written once. No ON CONFLICT: a taken
-- (user_id, kind, device_id, chunk_seq) is a unique violation, which the adapters map to ErrConflict.
INSERT INTO backups (user_id, kind, device_id, chunk_seq, blob_id, manifest_sig, created, version)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8);

-- name: GetBackup :one
SELECT user_id, kind, device_id, chunk_seq, blob_id, manifest_sig, created, version
FROM backups WHERE user_id = $1 AND kind = $2 AND device_id = $3 AND chunk_seq = $4;

-- name: ListBackupIndex :many
-- Part C: GET /v1/backups/index, one page of the user's kinds 2 to 7 by kind, device and chunk,
-- strictly after the cursor (after_kind, after_device, after_seq), each with its blob's size. A
-- first page passes kind 1, which every row of kinds 2 to 7 is after. LEFT JOIN: a row whose blob
-- row is missing is listed with no size, never dropped.
SELECT k.user_id, k.kind, k.device_id, k.chunk_seq, k.blob_id, k.manifest_sig, k.created, k.version, b.size
FROM backups k LEFT JOIN blobs b ON b.blob_id = k.blob_id
WHERE k.user_id = sqlc.arg(user_id) AND k.kind BETWEEN 2 AND 7
  AND (k.kind > sqlc.arg(after_kind)
    OR (k.kind = sqlc.arg(after_kind) AND (k.device_id > sqlc.arg(after_device)
      OR (k.device_id = sqlc.arg(after_device) AND k.chunk_seq > sqlc.arg(after_seq)))))
ORDER BY k.kind, k.device_id, k.chunk_seq
LIMIT sqlc.arg(max_rows)::bigint;

-- name: DeleteBackup :execrows
-- Part C: DELETE /v1/backups/2/{chunk_seq}, one row by its full key.
DELETE FROM backups WHERE user_id = $1 AND kind = $2 AND device_id = $3 AND chunk_seq = $4;

-- name: BackupRefersToBlob :one
-- COUNT, not EXISTS, for the reason GetBlobTombstone gives.
SELECT COUNT(*) FROM backups WHERE backups.blob_id = sqlc.arg(blob_id);

-- name: LockBlob :exec
-- The per-blob lock the recording transactions take before their cross-table checks: the blobs
-- row FOR UPDATE until Tx commits (the caller inserted it first if it was absent).
SELECT blob_id FROM blobs WHERE blob_id = sqlc.arg(blob_id) FOR UPDATE;
