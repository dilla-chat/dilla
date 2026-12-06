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
-- Task 21: the bytes are what the instance measured and charged to the claims (history_claims.bytes),
-- never the parts_bytes a claimant reported done.
SELECT CAST((SELECT COUNT(*) FROM history_claims c
             WHERE c.channel_id = sqlc.arg(channel_id) AND c.claimant_user = sqlc.arg(claimant_user)
               AND c.claimed >= sqlc.arg(since)) AS BIGINT) AS shares,
       CAST((SELECT COALESCE(SUM(c.bytes), 0) FROM history_claims c
             WHERE c.channel_id = sqlc.arg(channel_id) AND c.claimant_user = sqlc.arg(claimant_user)
               AND c.claimed >= sqlc.arg(since)) AS BIGINT) AS bytes,
       CAST((SELECT COALESCE(MIN(c.claimed), 0) FROM history_claims c
             WHERE c.channel_id = sqlc.arg(channel_id) AND c.claimant_user = sqlc.arg(claimant_user)
               AND c.claimed >= sqlc.arg(since)) AS BIGINT) AS oldest;

-- name: PutHistoryClaim :exec
INSERT INTO history_claims (request_id, channel_id, claimant_user, claimant_device, claimed)
VALUES (sqlc.arg(request_id), sqlc.arg(channel_id), sqlc.arg(claimant_user), sqlc.arg(claimant_device), sqlc.arg(claimed));

-- name: ChargeHistoryClaim :execrows
-- Task 21: adds bytes the instance stored under a claim to the claim's record.
UPDATE history_claims SET bytes = bytes + sqlc.arg(spent)
WHERE request_id = sqlc.arg(request_id) AND claimant_device = sqlc.arg(claimant_device)
  AND claimed = sqlc.arg(claimed);

-- name: GetLiveHistoryClaim :one
-- Task 21: the device's oldest claim in the channel that has not lapsed at now.
SELECT * FROM history_requests
WHERE channel_id = sqlc.arg(channel_id) AND claimant_device = sqlc.arg(claimant_device) AND state = 1
  AND claim_expires > sqlc.arg(now)
ORDER BY claimed, request_id LIMIT 1;

-- name: PutHistoryBlobRef :execrows
-- Task 21: a history bundle part's reference, confirmed, expiring at history_expires. A repeat
-- keeps the first row, whatever it is.
INSERT INTO blob_refs (blob_id, channel_id, uploader_device, mime, created, confirmed, history_expires)
VALUES (sqlc.arg(blob_id), sqlc.arg(channel_id), sqlc.arg(uploader_device), '', sqlc.arg(created), 1,
        CAST(sqlc.arg(history_expires) AS BIGINT))
ON CONFLICT (blob_id, channel_id) DO NOTHING;

-- name: GetBlobRefHistoryExpires :one
-- Task 21: when a reference expires as a history blob's; NULL for an attachment's.
SELECT history_expires FROM blob_refs WHERE blob_id = sqlc.arg(blob_id) AND channel_id = sqlc.arg(channel_id);

-- name: ListExpiredHistoryBlobRefs :many
-- Task 21: the history blob references that expired at or before now, the oldest expiry first.
SELECT blob_refs.blob_id, blob_refs.channel_id, blob_refs.uploader_device, blob_refs.mime,
       blob_refs.created, blob_refs.confirmed
FROM blob_refs
WHERE blob_refs.history_expires IS NOT NULL AND blob_refs.history_expires <= CAST(sqlc.arg(now) AS BIGINT)
ORDER BY blob_refs.history_expires, blob_refs.channel_id, blob_refs.blob_id
LIMIT sqlc.arg(max_rows)::bigint;

-- name: PruneHistoryClaims :execrows
DELETE FROM history_claims WHERE claimed < sqlc.arg(before);

-- name: CountMembershipHistoryRequests :one
SELECT COUNT(*) FROM history_requests
WHERE channel_id = sqlc.arg(channel_id) AND joiner_user = sqlc.arg(joiner_user)
  AND membership_added = sqlc.arg(membership_added);

-- name: ExpireChannelHistoryRequests :execrows
UPDATE history_requests SET state = 3 WHERE channel_id = sqlc.arg(channel_id) AND state IN (0, 1);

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
