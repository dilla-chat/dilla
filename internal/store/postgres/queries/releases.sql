-- name: GetCommunityReleases :one
SELECT * FROM community_releases WHERE community_id = $1;

-- name: PutCommunityReleases :exec
INSERT INTO community_releases (community_id, enabled, channel_id, enabled_at, updated_by, updated_at)
VALUES ($1, $2, $3, $4, $5, $6)
ON CONFLICT (community_id) DO UPDATE SET enabled = excluded.enabled, channel_id = excluded.channel_id,
  enabled_at = excluded.enabled_at, updated_by = excluded.updated_by, updated_at = excluded.updated_at;

-- name: ListEnabledReleaseCommunities :many
SELECT * FROM community_releases WHERE enabled = 1 AND channel_id IS NOT NULL ORDER BY community_id;

-- name: PutReleasePost :execrows
INSERT INTO release_posts (community_id, channel_id, tag, event, kind, created_at, posted_at)
VALUES ($1, $2, $3, $4, $5, $6, $7)
ON CONFLICT (community_id, channel_id, tag, event) DO NOTHING;

-- name: ListPendingReleasePosts :many
SELECT * FROM release_posts WHERE community_id = $1 AND posted_at IS NULL AND given_up_at IS NULL
ORDER BY created_at, channel_id, tag, event;

-- name: MarkReleasePosted :execrows
UPDATE release_posts SET posted_at = $1
WHERE community_id = $2 AND channel_id = $3 AND tag = $4 AND event = $5 AND posted_at IS NULL;

-- name: MarkReleaseGivenUp :execrows
UPDATE release_posts SET given_up_at = $1
WHERE community_id = $2 AND channel_id = $3 AND tag = $4 AND event = $5 AND posted_at IS NULL AND given_up_at IS NULL;

-- name: CountGivenUpReleasePosts :one
SELECT count(*) FROM release_posts WHERE given_up_at IS NOT NULL AND posted_at IS NULL;
