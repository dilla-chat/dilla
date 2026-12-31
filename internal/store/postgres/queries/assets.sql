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
UPDATE community_blob_refs SET confirmed_at = COALESCE(community_blob_refs.confirmed_at, sqlc.arg(at)::bigint)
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
WHERE community_blob_refs.confirmed_at IS NULL AND community_blob_refs.created_at < sqlc.arg(before)::bigint
ORDER BY community_blob_refs.created_at, community_blob_refs.community_id, community_blob_refs.blob_id
LIMIT sqlc.arg(max_rows)::bigint;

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
LIMIT sqlc.arg(max_rows)::bigint;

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

-- Asset edits (00072_asset_edits.sql): the sealed name and icon a sound is shown with.

-- name: InsertAssetEdit :execrows
-- A reference's first edit; zero rows when it already has one.
INSERT INTO community_asset_edits (community_id, blob_id, rev, editor_user, editor_device, edited_at, sealed)
VALUES (sqlc.arg(community_id), sqlc.arg(blob_id), 1, sqlc.arg(editor_user), sqlc.arg(editor_device),
        sqlc.arg(edited_at), sqlc.arg(sealed))
ON CONFLICT (community_id, blob_id) DO NOTHING;

-- name: ReplaceAssetEdit :execrows
-- An edit made on rev base; zero rows when base is not the stored rev.
UPDATE community_asset_edits
SET rev = community_asset_edits.rev + 1, editor_user = sqlc.arg(editor_user), editor_device = sqlc.arg(editor_device),
    edited_at = sqlc.arg(edited_at), sealed = sqlc.arg(sealed)
WHERE community_asset_edits.community_id = sqlc.arg(community_id) AND community_asset_edits.blob_id = sqlc.arg(blob_id)
  AND community_asset_edits.rev = sqlc.arg(base);

-- name: ListAssetEdits :many
-- GET /v1/communities/{id}/asset-edits?kind=: the edits of the community's references of one kind, by blob_id.
SELECT community_asset_edits.community_id, community_asset_edits.blob_id, community_asset_edits.rev,
       community_asset_edits.editor_user, community_asset_edits.editor_device, community_asset_edits.edited_at,
       community_asset_edits.sealed
FROM community_asset_edits
JOIN community_blob_refs ON community_blob_refs.community_id = community_asset_edits.community_id
  AND community_blob_refs.blob_id = community_asset_edits.blob_id
WHERE community_asset_edits.community_id = sqlc.arg(community_id) AND community_blob_refs.kind = sqlc.arg(kind)
ORDER BY community_asset_edits.blob_id;

-- User avatar references (profile pictures, 00069_user_avatar_refs.sql): a user's reference to the blob
-- that holds their sealed picture. At most two live per user, counted under LockUserAvatars.

-- name: LockUserAvatars :one
-- The user's avatar lock: the upload's count and insert take it first, so two uploads cannot both take the
-- last place. FOR NO KEY UPDATE, as LockCommunity; a deleted or disabled account holds no lock.
SELECT id FROM users WHERE id = sqlc.arg(user_id) AND deleted_at IS NULL AND disabled_at IS NULL FOR NO KEY UPDATE;

-- name: PutUserAvatarRef :execrows
-- A pending reference; a repeat keeps the first row, pending or confirmed. One row is a new reference.
INSERT INTO user_avatar_refs (blob_id, user_id, uploader_device, size, created_at, confirmed_at)
VALUES (sqlc.arg(blob_id), sqlc.arg(user_id), sqlc.arg(uploader_device), sqlc.arg(size), sqlc.arg(created_at), NULL)
ON CONFLICT (user_id, blob_id) DO NOTHING;

-- name: CountUserAvatarRefs :one
-- The user's live references, pending and confirmed alike: what the two-reference cap bounds.
SELECT COUNT(*) FROM user_avatar_refs WHERE user_avatar_refs.user_id = sqlc.arg(user_id);

-- name: GetUserAvatarRef :one
SELECT blob_id, user_id, uploader_device, size, created_at, confirmed_at
FROM user_avatar_refs
WHERE user_avatar_refs.user_id = sqlc.arg(user_id) AND user_avatar_refs.blob_id = sqlc.arg(blob_id);

-- name: ConfirmUserAvatarRef :execrows
-- Idempotent: a confirmed reference keeps its first confirmation time.
UPDATE user_avatar_refs SET confirmed_at = COALESCE(user_avatar_refs.confirmed_at, sqlc.arg(at)::bigint)
WHERE user_avatar_refs.user_id = sqlc.arg(user_id) AND user_avatar_refs.blob_id = sqlc.arg(blob_id);

-- name: DeleteUserAvatarRef :exec
DELETE FROM user_avatar_refs
WHERE user_avatar_refs.user_id = sqlc.arg(user_id) AND user_avatar_refs.blob_id = sqlc.arg(blob_id);

-- name: ListUserAvatarRefs :many
-- GET /v1/users/{user_id}/avatar for anyone but the owner: the confirmed references, by confirmed_at, then blob_id.
SELECT blob_id, user_id, uploader_device, size, created_at, confirmed_at
FROM user_avatar_refs
WHERE user_avatar_refs.user_id = sqlc.arg(user_id) AND user_avatar_refs.confirmed_at IS NOT NULL
ORDER BY user_avatar_refs.confirmed_at, user_avatar_refs.blob_id;

-- name: ListOwnUserAvatarRefs :many
-- GET /v1/users/{user_id}/avatar for the owner: the pending references too, first (confirmed_at as 0).
SELECT blob_id, user_id, uploader_device, size, created_at, confirmed_at
FROM user_avatar_refs
WHERE user_avatar_refs.user_id = sqlc.arg(user_id)
ORDER BY COALESCE(user_avatar_refs.confirmed_at, 0), user_avatar_refs.blob_id;

-- name: ListPendingUserAvatarRefs :many
-- References their owner never confirmed, created strictly before the cutoff, oldest first; the sweeper
-- drops them after blobs.pending_ttl.
SELECT blob_id, user_id, uploader_device, size, created_at, confirmed_at
FROM user_avatar_refs
WHERE user_avatar_refs.confirmed_at IS NULL AND user_avatar_refs.created_at < sqlc.arg(before)::bigint
ORDER BY user_avatar_refs.created_at, user_avatar_refs.user_id, user_avatar_refs.blob_id
LIMIT sqlc.arg(max_rows)::bigint;

-- name: ListUserAvatarRefsOfGoneUsers :many
-- Accounts are tombstoned or disabled, not removed, and user_id has no foreign key: the sweeper drops the
-- references of an account that is deleted, disabled or absent itself.
SELECT user_avatar_refs.blob_id, user_avatar_refs.user_id, user_avatar_refs.uploader_device, user_avatar_refs.size,
       user_avatar_refs.created_at, user_avatar_refs.confirmed_at
FROM user_avatar_refs
LEFT JOIN users ON users.id = user_avatar_refs.user_id
WHERE users.id IS NULL OR users.deleted_at IS NOT NULL OR users.disabled_at IS NOT NULL
ORDER BY user_avatar_refs.created_at, user_avatar_refs.user_id, user_avatar_refs.blob_id
LIMIT sqlc.arg(max_rows)::bigint;

-- name: CountUserAvatarRefsOfBlob :one
-- How many users' pictures reference the blob; CountBlobRefs adds it to the channel and community references.
SELECT COUNT(*) FROM user_avatar_refs WHERE user_avatar_refs.blob_id = sqlc.arg(blob_id);

-- name: UserAvatarReferencesBlob :one
-- Whether the user's own picture references the blob; UserReferencesBlob adds it to the other references.
SELECT COUNT(*) FROM user_avatar_refs
WHERE user_avatar_refs.blob_id = sqlc.arg(blob_id) AND user_avatar_refs.user_id = sqlc.arg(user_id);

-- name: DeleteAllUserAvatarRefs :execrows
-- The admin purge removes every user's reference to the blob too (DeleteAllBlobRefs).
DELETE FROM user_avatar_refs WHERE user_avatar_refs.blob_id = sqlc.arg(blob_id);

-- name: UsersShareCommunityOrDM :one
-- The avatar read rule: 1 when the requester and the owner share a live community (a members row each),
-- or a live DM (a channel_members row each in a channel with no community) in which the owner has posted
-- at least once, else 0. Anyone can open a DM with a known user id, so an open DM alone admits nobody
-- (Jonas, 2026-12-15). A post is a class-0 upload (or a legacy one with no class) whose fingerprint names
-- the owner as the uploading session's user; the fingerprint outlives the ciphertext, so retention does not
-- end the DM's admission. COUNT over a LIMIT 1, so it stops at the first shared place; COUNT, not EXISTS,
-- for the reason GetBlobTombstone gives.
SELECT COUNT(*) FROM (
  SELECT 1 AS shared FROM members mr
  JOIN members mo ON mo.community_id = mr.community_id
  JOIN communities c ON c.id = mr.community_id
  WHERE mr.user_id = sqlc.arg(requester) AND mo.user_id = sqlc.arg(owner) AND c.deleted_at IS NULL
  UNION ALL
  SELECT 1 AS shared FROM channel_members cr
  JOIN channel_members co ON co.channel_id = cr.channel_id
  JOIN channels ch ON ch.id = cr.channel_id
  WHERE cr.user_id = sqlc.arg(requester) AND co.user_id = sqlc.arg(owner)
    AND ch.community_id IS NULL AND ch.deleted_at IS NULL
    AND EXISTS (SELECT 1 FROM message_fingerprints f
                WHERE f.channel_id = ch.id AND f.uploader_user = sqlc.arg(owner)
                  AND (f.class = 0 OR f.class IS NULL))
  LIMIT 1
) places;
