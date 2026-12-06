-- name: GetChannelHistoryPolicy :one
SELECT depth_days FROM channel_history_policy WHERE channel_id = $1;

-- name: SetChannelHistoryPolicy :exec
INSERT INTO channel_history_policy (channel_id, depth_days, updated, by_user)
VALUES ($1, $2, $3, $4)
ON CONFLICT (channel_id) DO UPDATE SET depth_days = excluded.depth_days, updated = excluded.updated, by_user = excluded.by_user;
