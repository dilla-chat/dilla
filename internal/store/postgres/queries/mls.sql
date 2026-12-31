-- name: CreateGroup :exec
INSERT INTO mls_groups (group_id, binding, kind, community_id, target_id, call_id, ciphersuite,
                        epoch, seq, group_info_blob, tree_hash, public_group_state,
                        external_sender_key_id, e2ee_version, media_version, policy_version,
                        epoch_unknown, heal_deadline, created, closed_at)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20);

-- name: GetGroup :one
SELECT * FROM mls_groups WHERE group_id = $1;

-- name: ListOpenGroups :many
SELECT * FROM mls_groups WHERE closed_at IS NULL AND group_id > $1
ORDER BY group_id LIMIT sqlc.arg(max_rows)::bigint;

-- name: ListGroupsForRetention :many
-- The retention walk, and deliberately NOT `ListOpenGroups`: invariant 10 caps application
-- ciphertext at thirty days for every group, and a group invariant 11 closed is still ciphertext
-- on the disk. Filtering on `closed_at IS NULL` here would mean a closed group's blobs are never
-- swept again by either half of retention -- neither the delivery floor nor archival `expires` --
-- and no other path reclaims them, so the promise inverts into "kept forever" at exactly the
-- moment the group stops being useful.
SELECT * FROM mls_groups WHERE group_id > $1
ORDER BY group_id LIMIT sqlc.arg(max_rows)::bigint;

-- name: GroupsForTarget :many
-- Plan 2's P2-D3 (task 4): the open groups bound to one target, of one kind, over
-- mls_groups_by_target. A membership change finds the text and call groups of a channel
-- here instead of scanning every open group of the instance.
SELECT * FROM mls_groups
WHERE target_id = $1 AND kind = $2 AND closed_at IS NULL
ORDER BY created, group_id;

-- name: ListIdleCallGroups :many
-- web-3 (L-HTTP-105, RV-2): the idle call-group close. The open call groups (kind 1) that no live
-- voice session names and that were created at or before the cutoff, oldest first; the caller
-- closes at most max_rows of them per pass.
SELECT * FROM mls_groups g
WHERE g.kind = 1 AND g.closed_at IS NULL AND g.created <= $1
  AND NOT EXISTS (
    SELECT 1 FROM voice_sessions v WHERE v.group_id = g.group_id AND v.ended IS NULL
  )
ORDER BY g.created, g.group_id LIMIT sqlc.arg(max_rows)::bigint;

-- name: GetGroupHead :one
-- GetGroup without its two large columns, the group's state and its GroupInfo.
SELECT group_id, binding, kind, community_id, target_id, call_id, ciphersuite, epoch, seq, tree_hash,
       external_sender_key_id, e2ee_version, media_version, policy_version, epoch_unknown, heal_deadline,
       created, closed_at, pruned_below, handshakes_pruned_through
FROM mls_groups WHERE group_id = $1;

-- name: CloseGroup :exec
UPDATE mls_groups SET closed_at = $1 WHERE group_id = $2;

-- name: BumpGroupSeq :one
UPDATE mls_groups SET seq = seq + 1 WHERE group_id = $1 RETURNING seq;

-- name: PutGroupState :exec
UPDATE mls_groups
SET epoch = $1, public_group_state = $2, group_info_blob = $3, tree_hash = $4, epoch_unknown = 0
WHERE group_id = $5;

-- name: PutQueuedState :exec
-- The state after a proposal was queued: the epoch, the tree and the GroupInfo are what they were.
UPDATE mls_groups SET public_group_state = $1 WHERE group_id = $2;

-- name: SetGroupHealing :exec
UPDATE mls_groups SET epoch_unknown = $1, heal_deadline = $2 WHERE group_id = $3;

-- name: MarkAllGroupsEpochUnknown :exec
-- Invariant 11's first half, as ONE statement rather than a paged loop: a restore runs once and
-- correctness, not latency, governs it, while a loop that stopped at a fixed batch would leave
-- every group past the batch serving state the restored database no longer matches. Closed groups
-- are skipped -- a closed group has nothing left to heal.
UPDATE mls_groups SET epoch_unknown = 1, heal_deadline = sqlc.arg(heal_deadline)::bigint
WHERE closed_at IS NULL;

-- name: ClearEpochUnknown :exec
-- An adopted heal. The deadline goes with the flag: closeUnhealedGroups reads the pair, and a
-- healed group that kept its deadline would be one restart away from looking overdue again.
UPDATE mls_groups SET epoch_unknown = 0, heal_deadline = NULL WHERE group_id = $1;

-- name: EndAllVoiceSessions :exec
-- Invariant 11's "Live calls end." A live call IS its call group (R9 puts the call id in the
-- companion column), and `voice_sessions` is Plan 2's table -- so on a Plan-1 database the whole
-- of "end every live call" is closing the call groups. Plan 2 task 1 extends the same statement
-- to `voice_sessions` rather than declaring a second method (deviation B13, P2-D19).
UPDATE mls_groups SET closed_at = sqlc.arg(at)::bigint
WHERE call_id IS NOT NULL AND closed_at IS NULL;

-- name: AppendHandshake :exec
INSERT INTO mls_handshakes (group_id, seq, epoch, kind, sender_leaf, sender_device, blob, created)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8);

-- name: ListHandshakes :many
SELECT * FROM mls_handshakes WHERE group_id = $1 AND seq >= $2
ORDER BY seq LIMIT sqlc.arg(max_rows)::bigint;

-- name: OldestHandshakeSeq :one
SELECT seq FROM mls_handshakes WHERE group_id = $1 ORDER BY seq LIMIT 1;

-- name: LastHandshakeSeq :one
-- The highest seq of the group's stored handshakes, or 0.
SELECT CAST(COALESCE(MAX(seq), 0) AS BIGINT) AS seq FROM mls_handshakes WHERE group_id = sqlc.arg(group_id);

-- name: GetCommitAtEpoch :one
SELECT * FROM mls_handshakes
WHERE group_id = $1 AND epoch = $2 AND kind IN (1, 2)
ORDER BY seq LIMIT 1;

-- name: RaiseHandshakesPrunedThrough :exec
-- Runs in PruneHandshakes' transaction, BEFORE the DELETE with the same cutoff: every group whose
-- handshakes the DELETE is about to take records the highest seq it loses. MONOTONE by the `<`.
UPDATE mls_groups
   SET handshakes_pruned_through = (SELECT MAX(h.seq) FROM mls_handshakes h
                                     WHERE h.group_id = mls_groups.group_id
                                       AND h.created < sqlc.arg(created)::bigint)
 WHERE handshakes_pruned_through < (SELECT COALESCE(MAX(h.seq), 0) FROM mls_handshakes h
                                     WHERE h.group_id = mls_groups.group_id
                                       AND h.created < sqlc.arg(created)::bigint);

-- name: PruneHandshakes :execrows
DELETE FROM mls_handshakes WHERE created < $1;

-- name: PutProposal :exec
INSERT INTO mls_pending_proposals (group_id, ref, epoch, kind, target_leaf, target_device,
                                   key_package, origin, action_id, issued_at, ttl, void_at)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12);

-- name: GetProposal :one
SELECT * FROM mls_pending_proposals WHERE group_id = $1 AND ref = $2;

-- name: ListDeviceProposals :many
SELECT * FROM mls_pending_proposals WHERE group_id = $1 AND epoch = $2 AND target_device = $3
ORDER BY issued_at, ref;

-- name: ListLiveProposals :many
SELECT * FROM mls_pending_proposals WHERE group_id = $1 AND epoch = $2 AND void_at IS NULL
ORDER BY issued_at, ref;

-- name: ListAllProposals :many
SELECT * FROM mls_pending_proposals WHERE group_id = $1 AND epoch = $2
ORDER BY issued_at, ref;

-- name: ListClosedGroupLiveProposals :many
-- The non-void proposals, any epoch, of the CLOSED groups: no commit can land in a closed group and
-- no group is ever reopened, so the sweep voids them (every other proposal walk reads open groups).
SELECT p.* FROM mls_pending_proposals p
JOIN mls_groups g ON g.group_id = p.group_id
WHERE g.closed_at IS NOT NULL AND p.void_at IS NULL
ORDER BY p.group_id, p.ref LIMIT sqlc.arg(max_rows)::bigint;

-- name: CountLiveInstanceProposals :many
-- The gauge counts current-epoch instance proposals in open groups and all epochs in closed
-- groups, whose rows the closed-group void clears. Old open-group rows cannot be committed.
SELECT p.kind::bigint AS kind, count(*)::bigint AS n FROM mls_pending_proposals p
JOIN mls_groups g ON g.group_id = p.group_id
WHERE p.origin = 0 AND p.void_at IS NULL AND (g.closed_at IS NOT NULL OR p.epoch = g.epoch)
GROUP BY p.kind ORDER BY p.kind;

-- name: VoidProposal :exec
UPDATE mls_pending_proposals SET void_at = $1 WHERE group_id = $2 AND ref = $3;

-- name: DeleteProposal :exec
DELETE FROM mls_pending_proposals WHERE group_id = $1 AND ref = $2;

-- name: DeleteMembers :exec
DELETE FROM mls_members WHERE group_id = $1;

-- name: PutMemberLeaf :exec
INSERT INTO mls_members (group_id, leaf_index, user_id, device_id, signature_key, added_epoch,
                         removed_epoch)
VALUES ($1, $2, $3, $4, $5, $6, $7);

-- name: ListMembers :many
SELECT * FROM mls_members WHERE group_id = $1 AND removed_epoch IS NULL ORDER BY leaf_index;

-- name: ListBarredMembers :many
SELECT m.* FROM mls_members m JOIN devices d ON d.id = m.device_id
  JOIN users u ON u.id = d.user_id
WHERE m.group_id = $1 AND m.removed_epoch IS NULL
  AND (d.quarantined_at IS NOT NULL OR d.revoked_at IS NOT NULL OR u.deleted_at IS NOT NULL)
ORDER BY m.leaf_index;

-- name: ListUnwelcomedMembers :many
-- The live leaves that a commit brought in with a withdrawn Add, so without a Welcome. The commit keeps the
-- Add's row, with a TTL of 0 that no other row has (ds.keepUnwelcomedTx); a leaf taken later has another added_epoch.
SELECT m.* FROM mls_members m JOIN mls_pending_proposals p
  ON p.group_id = m.group_id AND p.target_device = m.device_id AND p.epoch = m.added_epoch - 1
WHERE m.group_id = $1 AND m.removed_epoch IS NULL AND p.kind = 1 AND p.origin = 0 AND p.ttl = 0
  AND p.void_at IS NOT NULL
ORDER BY m.leaf_index;

-- name: DeleteSettledOwedAdds :execrows
-- The rows ListUnwelcomedMembers reads (an instance Add of TTL 0) that owe nothing any more: the device holds no
-- leaf of that membership, or the group is closed. At most max_rows of them.
DELETE FROM mls_pending_proposals
 WHERE (group_id, ref) IN (
   SELECT p.group_id, p.ref FROM mls_pending_proposals p
    WHERE p.kind = 1 AND p.origin = 0 AND p.ttl = 0 AND p.void_at IS NOT NULL
      AND (NOT EXISTS (SELECT 1 FROM mls_members m
                        WHERE m.group_id = p.group_id AND m.device_id = p.target_device
                          AND m.added_epoch = p.epoch + 1 AND m.removed_epoch IS NULL)
           OR EXISTS (SELECT 1 FROM mls_groups g WHERE g.group_id = p.group_id AND g.closed_at IS NOT NULL))
    LIMIT sqlc.arg(max_rows)::bigint);

-- name: GetLiveLeaf :one
SELECT * FROM mls_members WHERE group_id = $1 AND device_id = $2 AND removed_epoch IS NULL
ORDER BY leaf_index LIMIT 1;

-- name: ListGroupsOwedARemove :many
-- Where the reconcile sweep starts: the open groups in which a revoked device holds a live leaf and no instance Remove of
-- that leaf (origin 0, kind 3: a Remove) stands at the current epoch. The groups of deleted accounts come first, so that
-- nobody pushes them back by revoking devices of their own; then those of the device revoked last. A group in
-- which the Remove stands is not in it, so the list empties as the sweep works. Kinds 0, 1 and 4 are the ones the instance
-- governs (isGovernedGroupKind in internal/ds), and a group of an unknown epoch heals first.
SELECT g.group_id FROM devices d
JOIN users u ON u.id = d.user_id
JOIN mls_members m ON m.device_id = d.id AND m.removed_epoch IS NULL
JOIN mls_groups g ON g.group_id = m.group_id
WHERE d.revoked_at IS NOT NULL AND g.closed_at IS NULL AND g.epoch_unknown = 0 AND g.kind IN (0, 1, 4)
  AND NOT EXISTS (SELECT 1 FROM mls_pending_proposals p
                  WHERE p.group_id = m.group_id AND p.epoch = g.epoch AND p.void_at IS NULL
                    AND p.origin = 0 AND p.kind = 3 AND p.target_leaf = m.leaf_index)
GROUP BY g.group_id
ORDER BY MAX(CASE WHEN u.deleted_at IS NULL THEN 0 ELSE 1 END) DESC, MAX(d.revoked_at) DESC, g.group_id LIMIT sqlc.arg(max_rows)::bigint;

-- name: GroupsForDevice :many
SELECT DISTINCT group_id FROM mls_members WHERE device_id = $1 AND removed_epoch IS NULL
ORDER BY group_id;

-- name: PutKeyPackage :exec
INSERT INTO key_packages (device_id, kp_ref, blob, last_resort, expires, created, consumed_at)
VALUES ($1, $2, $3, $4, $5, $6, $7)
ON CONFLICT (device_id, kp_ref) DO NOTHING;

-- name: DeleteOtherLastResortKeyPackages :exec
DELETE FROM key_packages
WHERE device_id = $1 AND last_resort = 1 AND kp_ref <> $2;

-- name: DeleteKeyPackagesByUser :execrows
DELETE FROM key_packages WHERE device_id IN (SELECT d.id FROM devices d WHERE d.user_id = sqlc.arg(user_id));

-- name: DeleteKeyPackage :exec
DELETE FROM key_packages WHERE device_id = $1 AND kp_ref = $2;

-- name: ReturnKeyPackage :exec
UPDATE key_packages SET consumed_at = NULL WHERE device_id = $1 AND kp_ref = $2;

-- name: TakeKeyPackage :one
-- FOR UPDATE SKIP LOCKED is the one difference from the SQLite form: on Postgres two concurrent
-- takes for one device read the same snapshot, and a join storm makes that routine.
UPDATE key_packages SET consumed_at = sqlc.arg(now)
WHERE key_packages.device_id = sqlc.arg(device_id) AND key_packages.kp_ref = (
  SELECT kp.kp_ref FROM key_packages kp
  WHERE kp.device_id = sqlc.arg(device_id) AND kp.consumed_at IS NULL AND kp.last_resort = 0
        AND kp.expires > sqlc.arg(outlives)
  ORDER BY kp.expires DESC, kp.kp_ref LIMIT 1
  FOR UPDATE SKIP LOCKED)
RETURNING *;

-- name: GetLastResortKeyPackage :one
SELECT * FROM key_packages
WHERE device_id = $1 AND consumed_at IS NULL AND last_resort = 1 AND expires > $2
ORDER BY expires DESC, kp_ref LIMIT 1;

-- name: CountKeyPackages :one
SELECT count(*) FROM key_packages
WHERE device_id = $1 AND consumed_at IS NULL AND last_resort = 0 AND expires > $2;

-- name: PurgeKeyPackagesKeepingLastResort :execrows
DELETE FROM key_packages WHERE last_resort = 0;

-- name: PurgeAllKeyPackages :execrows
DELETE FROM key_packages;

-- name: PutWelcomePayload :exec
INSERT INTO mls_welcome_payloads (blob_sha256, group_id, epoch, blob, created)
VALUES ($1, $2, $3, $4, $5)
ON CONFLICT (blob_sha256) DO NOTHING;

-- name: PutEpochTree :exec
INSERT INTO mls_epoch_trees (group_id, epoch, ratchet_tree, tree_hash, created)
VALUES ($1, $2, $3, $4, $5)
ON CONFLICT (group_id, epoch) DO NOTHING;

-- name: PutWelcome :exec
INSERT INTO mls_welcomes (device_id, group_id, epoch, commit_seq, blob_sha256, created, expires,
                          delivered_at)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
ON CONFLICT (device_id, blob_sha256) DO NOTHING;

-- name: ListWelcomes :many
SELECT mls_welcomes.welcome_id, mls_welcomes.device_id, mls_welcomes.group_id, mls_welcomes.epoch,
       mls_welcomes.commit_seq, mls_welcomes.blob_sha256, mls_welcomes.created,
       mls_welcomes.expires, mls_welcomes.delivered_at, mls_welcome_payloads.blob,
       mls_epoch_trees.ratchet_tree, mls_epoch_trees.tree_hash
FROM mls_welcomes
JOIN mls_welcome_payloads ON mls_welcome_payloads.blob_sha256 = mls_welcomes.blob_sha256
LEFT JOIN mls_epoch_trees ON mls_epoch_trees.group_id = mls_welcomes.group_id
                         AND mls_epoch_trees.epoch = mls_welcomes.epoch
WHERE mls_welcomes.device_id = $1 AND mls_welcomes.delivered_at IS NULL
      AND mls_welcomes.welcome_id > $2
ORDER BY mls_welcomes.welcome_id LIMIT sqlc.arg(max_rows)::bigint;

-- name: DeleteWelcome :exec
UPDATE mls_welcomes SET delivered_at = $1 WHERE device_id = $2 AND welcome_id = $3;

-- name: PruneWelcomes :execrows
DELETE FROM mls_welcomes WHERE expires < $1;

-- name: PutForkReport :exec
INSERT INTO fork_reports (group_id, seq, reporter_device, epoch, reason, created)
VALUES ($1, $2, $3, $4, $5, $6)
ON CONFLICT (group_id, seq, reporter_device) DO NOTHING;

-- name: CountForkReporters :one
SELECT count(*) FROM fork_reports WHERE group_id = $1 AND seq = $2;

-- name: QuarantineDevice :exec
UPDATE devices SET quarantined_at = $1, quarantine_reason = $2 WHERE id = $3;

-- name: QueuePendingJoin :exec
-- pending_joins (Plan 1 follow-up card 8, Plan 2 task 7): one device waiting for a slice of a join
-- storm. A device already queued keeps its row and its place.
INSERT INTO pending_joins (group_id, device_id, queued) VALUES ($1, $2, $3)
ON CONFLICT (group_id, device_id) DO NOTHING;

-- name: ListPendingJoins :many
SELECT device_id FROM pending_joins WHERE group_id = $1
ORDER BY queued, device_id LIMIT sqlc.arg(max_rows)::bigint;

-- name: DeletePendingJoin :exec
DELETE FROM pending_joins WHERE group_id = $1 AND device_id = $2;

-- name: CountPendingJoins :one
SELECT count(*) FROM pending_joins WHERE group_id = $1;

-- name: ListPendingJoinGroups :many
SELECT DISTINCT group_id FROM pending_joins WHERE group_id > $1
ORDER BY group_id LIMIT sqlc.arg(max_rows)::bigint;
