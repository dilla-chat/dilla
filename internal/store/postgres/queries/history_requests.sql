-- name: GetChannelMemberAdded :one
SELECT added FROM channel_members WHERE channel_id = sqlc.arg(channel_id) AND user_id = sqlc.arg(user_id);

-- name: PutHistoryRequest :execrows
INSERT INTO history_requests (request_id, channel_id, group_id, joiner_user, joiner_device, join_epoch,
                              membership_added, created, state)
VALUES (sqlc.arg(request_id), sqlc.arg(channel_id), sqlc.arg(group_id), sqlc.arg(joiner_user),
        sqlc.arg(joiner_device), sqlc.arg(join_epoch), sqlc.arg(membership_added), sqlc.arg(created), 0)
ON CONFLICT (channel_id, joiner_device, membership_added) DO NOTHING;

-- name: GetHistoryRequest :one
SELECT * FROM history_requests WHERE request_id = sqlc.arg(request_id);

-- name: ListJoinHistoryRequests :many
SELECT * FROM history_requests
WHERE group_id = sqlc.arg(group_id) AND join_epoch = sqlc.arg(join_epoch) AND state = 0
ORDER BY request_id;

-- name: ListOpenHistoryRequests :many
SELECT * FROM history_requests
WHERE request_id > sqlc.arg(after)
  AND (state = 0 OR (state = 1 AND claim_expires <= sqlc.arg(now)))
ORDER BY request_id LIMIT sqlc.arg(max_rows)::bigint;

-- name: ClaimHistoryRequest :execrows
UPDATE history_requests
SET state = 1, claimant_user = sqlc.arg(claimant_user), claimant_device = sqlc.arg(claimant_device),
    claimed = sqlc.arg(now), claim_expires = sqlc.arg(claim_expires)
WHERE request_id = sqlc.arg(request_id)
  AND (state = 0 OR (state = 1 AND claim_expires <= sqlc.arg(now)));

-- name: FinishHistoryRequest :execrows
UPDATE history_requests SET state = 2, parts_bytes = sqlc.arg(parts_bytes)
WHERE request_id = sqlc.arg(request_id) AND state = 1 AND claimant_device = sqlc.arg(claimant_device)
  AND claim_expires > sqlc.arg(now);

-- name: CountLiveHistoryClaims :one
SELECT COUNT(*) AS claims, CAST(COALESCE(MIN(claim_expires), 0) AS BIGINT) AS first_expiry
FROM history_requests
WHERE channel_id = sqlc.arg(channel_id) AND state = 1 AND claim_expires > sqlc.arg(now);

-- name: HistoryShareUsage :one
SELECT COUNT(*) AS shares, CAST(COALESCE(SUM(parts_bytes), 0) AS BIGINT) AS bytes,
       CAST(COALESCE(MIN(claimed), 0) AS BIGINT) AS oldest
FROM history_requests
WHERE channel_id = sqlc.arg(channel_id) AND claimant_user = sqlc.arg(claimant_user) AND state IN (1, 2)
  AND claimed >= sqlc.arg(since);

-- name: ExpireHistoryRequest :execrows
UPDATE history_requests SET state = 3 WHERE request_id = sqlc.arg(request_id) AND state IN (0, 1);

-- name: ExpireHistoryRequests :execrows
UPDATE history_requests SET state = 3 WHERE state IN (0, 1) AND created < sqlc.arg(before);

-- name: ListPendingHistoryRequests :many
SELECT * FROM history_requests WHERE request_id > sqlc.arg(after) AND state IN (0, 1)
ORDER BY request_id LIMIT sqlc.arg(max_rows)::bigint;

-- name: ReopenLapsedHistoryClaims :execrows
UPDATE history_requests
SET state = 0, claimant_user = NULL, claimant_device = NULL, claim_expires = NULL, claimed = NULL
WHERE state = 1 AND claim_expires <= sqlc.arg(now);
