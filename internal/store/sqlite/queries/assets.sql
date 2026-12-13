-- Community blob references (the soundboard, 00065_community_blob_refs.sql): a community's reference
-- to a blob, of one asset kind (0 sound). Every column in a statement with a subquery is qualified, as
-- in blobs.sql.

-- name: PutCommunityBlobRef :execrows
-- A pending reference; a repeat keeps the first row, pending or confirmed. One row is a new reference.
INSERT INTO community_blob_refs (blob_id, community_id, kind, uploader_user, uploader_device, size, created_at, confirmed_at)
VALUES (sqlc.arg(blob_id), sqlc.arg(community_id), sqlc.arg(kind), sqlc.arg(uploader_user), sqlc.arg(uploader_device),
        sqlc.arg(size), sqlc.arg(created_at), NULL)
ON CONFLICT (community_id, blob_id) DO NOTHING;

-- name: CountCommunityBlobRefs :one
-- The community's live references of one kind, pending and confirmed alike: what the kind's count cap bounds.
SELECT COUNT(*) FROM community_blob_refs
WHERE community_blob_refs.community_id = sqlc.arg(community_id) AND community_blob_refs.kind = sqlc.arg(kind);

-- name: GetCommunityBlobRef :one
SELECT blob_id, community_id, kind, uploader_user, uploader_device, size, created_at, confirmed_at
FROM community_blob_refs
WHERE community_blob_refs.community_id = sqlc.arg(community_id) AND community_blob_refs.blob_id = sqlc.arg(blob_id);

-- name: ConfirmCommunityBlobRef :execrows
-- Idempotent: a confirmed reference keeps its first confirmation time.
UPDATE community_blob_refs SET confirmed_at = COALESCE(community_blob_refs.confirmed_at, CAST(sqlc.arg(at) AS INTEGER))
WHERE community_blob_refs.community_id = sqlc.arg(community_id) AND community_blob_refs.blob_id = sqlc.arg(blob_id);

-- name: DeleteCommunityBlobRef :exec
DELETE FROM community_blob_refs
WHERE community_blob_refs.community_id = sqlc.arg(community_id) AND community_blob_refs.blob_id = sqlc.arg(blob_id);

-- name: ListCommunityBlobRefs :many
-- GET /v1/communities/{id}/assets?kind=: sorted by created_at, then blob_id.
SELECT blob_id, community_id, kind, uploader_user, uploader_device, size, created_at, confirmed_at
FROM community_blob_refs
WHERE community_blob_refs.community_id = sqlc.arg(community_id) AND community_blob_refs.kind = sqlc.arg(kind)
ORDER BY community_blob_refs.created_at, community_blob_refs.blob_id;

-- name: ListPendingCommunityBlobRefs :many
-- References their uploader never confirmed, created strictly before the cutoff, oldest first; the
-- sweeper drops them after blobs.pending_ttl.
SELECT blob_id, community_id, kind, uploader_user, uploader_device, size, created_at, confirmed_at
FROM community_blob_refs
WHERE community_blob_refs.confirmed_at IS NULL AND community_blob_refs.created_at < CAST(sqlc.arg(before) AS INTEGER)
ORDER BY community_blob_refs.created_at, community_blob_refs.community_id, community_blob_refs.blob_id
LIMIT sqlc.arg(max_rows);

-- name: ListCommunityBlobRefsOfDeletedCommunities :many
-- Communities are tombstoned, never removed, so the ON DELETE CASCADE never fires: the sweeper drops a
-- deleted community's references itself.
SELECT community_blob_refs.blob_id, community_blob_refs.community_id, community_blob_refs.kind,
       community_blob_refs.uploader_user, community_blob_refs.uploader_device, community_blob_refs.size,
       community_blob_refs.created_at, community_blob_refs.confirmed_at
FROM community_blob_refs
JOIN communities ON communities.id = community_blob_refs.community_id
WHERE communities.deleted_at IS NOT NULL
ORDER BY community_blob_refs.created_at, community_blob_refs.community_id, community_blob_refs.blob_id
LIMIT sqlc.arg(max_rows);

-- name: CountCommunityRefsOfBlob :one
-- How many communities reference the blob; CountBlobRefs adds it to the channel references.
SELECT COUNT(*) FROM community_blob_refs WHERE community_blob_refs.blob_id = sqlc.arg(blob_id);

-- name: UserCommunityReferencesBlob :one
-- Whether the user already references the blob in some community; UserReferencesBlob adds it to the
-- channel references. COUNT, not EXISTS, for the reason GetBlobTombstone gives.
SELECT COUNT(*) FROM community_blob_refs
WHERE community_blob_refs.blob_id = sqlc.arg(blob_id) AND community_blob_refs.uploader_user = sqlc.arg(user_id);

-- name: DeleteAllCommunityBlobRefs :execrows
-- The admin purge removes every community's reference to the blob too (DeleteAllBlobRefs).
DELETE FROM community_blob_refs WHERE community_blob_refs.blob_id = sqlc.arg(blob_id);
