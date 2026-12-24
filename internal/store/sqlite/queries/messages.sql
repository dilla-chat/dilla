-- name: PutAppMessage :exec
INSERT INTO mls_app_messages (group_id, seq, epoch, uploader_device, blob, commitment_c,
                              franking_tag, size, created, expires, deleted_at, franking_key_id, class)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?);

-- name: ListAppMessages :many
SELECT * FROM mls_app_messages WHERE group_id = ? AND seq >= ?
ORDER BY seq LIMIT sqlc.arg(max_rows);

-- name: GetAppMessage :one
SELECT * FROM mls_app_messages WHERE group_id = ? AND seq = ?;

-- name: LastClassZeroUploadAt :one
-- Slow mode's read for end-to-end encrypted posts (web3.7 SB1): the user's durable mark in the
-- channel, the time of their last accepted class-0 upload into any of its text groups from any
-- device. Neither a tombstone nor a retention prune moves it.
SELECT last_post_at FROM slowmode_marks WHERE channel_id = ? AND user_id = ?;

-- name: PutSlowmodeMark :exec
-- Upload's write of the mark, in the upload's own transaction. Monotone: an older time never
-- replaces a newer one.
INSERT INTO slowmode_marks (channel_id, user_id, last_post_at) VALUES (?, ?, ?)
ON CONFLICT (channel_id, user_id) DO UPDATE
SET last_post_at = max(slowmode_marks.last_post_at, excluded.last_post_at);

-- name: PutFingerprint :exec
-- Part C wave 1 (053_history_prereqs.sql): a message's fingerprint row, written in the upload's own
-- transaction beside its mls_app_messages row. It outlives the ciphertext: neither a tombstone nor
-- a retention prune touches it, only the channel's removal. Part C wave 4 (Task 21): it names the
-- uploading session's user and the upload's class too.
INSERT INTO message_fingerprints (group_id, seq, channel_id, epoch, uploader_device, commitment_c,
                                  franking_tag, recv_ts, franking_key_id, uploader_user, class)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?);

-- name: ListFingerprints :many
-- A group's fingerprint rows from from_seq on, received at or after since, oldest first.
SELECT * FROM message_fingerprints
 WHERE group_id = sqlc.arg(group_id) AND seq >= sqlc.arg(from_seq) AND recv_ts >= sqlc.arg(since)
ORDER BY seq LIMIT sqlc.arg(max_rows);

-- name: ListHistoryFingerprints :many
-- Part C wave 4 (Task 21): what the history fingerprint route serves of a group, its rows from
-- from_seq on, received at or after since, in an epoch below below_epoch, oldest first, and never a
-- history envelope's (class 2, ruling R80).
SELECT * FROM message_fingerprints
 WHERE group_id = sqlc.arg(group_id) AND seq >= sqlc.arg(from_seq) AND recv_ts >= sqlc.arg(since)
   AND epoch < sqlc.arg(below_epoch) AND (class IS NULL OR class <> 2)
ORDER BY seq LIMIT sqlc.arg(max_rows);

-- name: DeleteChannelFingerprints :exec
-- The explicit delete in the transaction that soft-deletes a channel: the tombstone keeps the
-- channels row, so the ON DELETE CASCADE never fires.
DELETE FROM message_fingerprints WHERE channel_id = ?;

-- name: DeleteCommunityFingerprints :exec
-- The same for every channel of a community being deleted.
DELETE FROM message_fingerprints
 WHERE channel_id IN (SELECT id FROM channels WHERE community_id = sqlc.arg(community_id));

-- name: TombstoneAppMessage :exec
UPDATE mls_app_messages SET blob = NULL, deleted_at = ?
WHERE group_id = ? AND seq = ? AND deleted_at IS NULL;

-- name: PruneAppMessages :execrows
-- Invariant 10 has TWO independent deletion triggers (R28/D14); a row goes when EITHER fires.
--   (1) DELIVERY retention: every ELIGIBLE cursor has passed the row (cursor_floor), or the row
--       is older than MessageRetention (delivery_floor). cursor_floor = 0 means "no eligible
--       device has acknowledged anything in this group", which must delete NOTHING rather than
--       everything -- hence the guard. `seq` is 1-based, so `seq <= 0` already matches nothing
--       and the guard is belt-and-braces: it is kept because it states the rule where the rule
--       is enforced, and because it stops a future 0-based or signed cursor from emptying a
--       group silently.
--   (2) ARCHIVAL retention: `expires` is a wall-clock deadline compared against NOW, never
--       against the delivery floor. NULL -- the value Upload writes -- means retained
--       indefinitely, and this half never touches such a row.
DELETE FROM mls_app_messages
 WHERE group_id = sqlc.arg(group_id)
   AND ((CAST(sqlc.arg(cursor_floor) AS INTEGER) > 0
         AND seq <= CAST(sqlc.arg(cursor_floor) AS INTEGER))
        OR created < CAST(sqlc.arg(delivery_floor) AS INTEGER)
        OR (expires IS NOT NULL AND expires <= CAST(sqlc.arg(now) AS INTEGER)));

-- name: MaxPrunableAppMessageSeq :one
-- The highest seq PruneAppMessages' DELIVERY triggers are about to delete with the same arguments,
-- or 0. The store runs it in PruneAppMessages' transaction and raises pruned_below to it before the
-- DELETE, so the high-water records exactly what delivery retention took.
--
-- The archival trigger is deliberately NOT in this predicate (Plan 2 task 8's retention ruling):
-- `expires` is not monotone in seq -- a community that shortens its retention makes newer messages
-- expire before older ones -- so a mark raised to the highest expired seq would stand above
-- messages that still exist, and the catch-up would answer E_PRUNED for a range it can serve. An
-- archival deletion removes the row for every device alike; it never moves the mark.
SELECT CAST(COALESCE(MAX(seq), 0) AS BIGINT) AS max_seq FROM mls_app_messages
 WHERE group_id = sqlc.arg(group_id)
   AND ((CAST(sqlc.arg(cursor_floor) AS INTEGER) > 0 AND seq <= CAST(sqlc.arg(cursor_floor) AS INTEGER))
        OR created < CAST(sqlc.arg(delivery_floor) AS INTEGER));

-- name: RaisePrunedBelow :exec
-- The record of what the DELIVERY-CURSOR trigger above actually deleted at, kept on the group
-- because nothing can recompute it afterwards: `MinCursor` aggregates rows that move, and a device
-- has no cursor row at all until its first POST /cursor. The catch-up predicate reads this column,
-- never a freshly recomputed floor.
--
-- MONOTONE by the `<`: a later sweep whose eligible cursors have gone (every one revoked, disabled
-- or 90 days idle, so the floor falls back to 0) must not walk the high-water back down and
-- un-say a deletion that happened.
UPDATE mls_groups
   SET pruned_below = CAST(sqlc.arg(pruned_below) AS INTEGER)
 WHERE group_id = sqlc.arg(group_id)
   AND pruned_below < CAST(sqlc.arg(pruned_below) AS INTEGER);

-- name: PutCursor :exec
INSERT INTO device_cursors (device_id, group_id, last_seq, last_epoch, updated)
VALUES (?, ?, ?, ?, ?)
ON CONFLICT (device_id, group_id) DO UPDATE
SET last_seq = excluded.last_seq, last_epoch = excluded.last_epoch, updated = excluded.updated;

-- name: GetCursor :one
SELECT * FROM device_cursors WHERE device_id = ? AND group_id = ?;

-- name: MinCursor :one
-- The retention floor: the lowest seq an ELIGIBLE device has acknowledged in this group, where an
-- eligible CURRENT MEMBER device with no cursor row counts as 0 (Task 10, Jonas 2026-12-24: "count
-- cursorless as 0"), or 0 when nothing is eligible. A device has no cursor row until its first
-- POST /cursor; without the second half a member that has not posted one yet (a Bot that has just
-- joined, a device added while offline) was absent from the aggregate, the sweep deleted past it,
-- and its first catch-up read E_PRUNED for good.
--
-- Eligibility is the same for both halves: the device is not revoked and its user is not disabled.
-- The 90-day inactivity horizon is the cursor's `updated` for a cursor row, and the device's
-- `last_seen` for a member with no cursor row -- one abandoned phone must not pin a community's
-- storage forever. A member is current when its leaf has no `removed_epoch`. A member that HAS a
-- cursor row is decided by that row alone, so an idle cursor is not brought back through the
-- member half.
--
-- The joins are LEFT joins on purpose: a cursor or a member whose `devices` or `users` row is
-- missing counts as eligible and so HOLDS the floor, which is the conservative direction. Holding
-- costs storage (at most MessageRetention of it: the delivery floor still deletes by age);
-- dropping costs ciphertext a device never received.
SELECT CAST(COALESCE(MIN(f.seq), 0) AS INTEGER) AS min_seq
FROM (
  SELECT c.last_seq AS seq
  FROM device_cursors c
  LEFT JOIN devices d ON d.id = c.device_id
  LEFT JOIN users u ON u.id = d.user_id
  WHERE c.group_id = sqlc.arg(group_id) AND c.updated >= sqlc.arg(active_since)
    AND d.revoked_at IS NULL
    AND u.disabled_at IS NULL
  UNION ALL
  SELECT CAST(0 AS INTEGER) AS seq
  FROM mls_members m
  LEFT JOIN devices d ON d.id = m.device_id
  LEFT JOIN users u ON u.id = d.user_id
  WHERE m.group_id = sqlc.arg(group_id) AND m.removed_epoch IS NULL
    AND NOT EXISTS (SELECT 1 FROM device_cursors x
                     WHERE x.device_id = m.device_id AND x.group_id = m.group_id)
    AND (d.id IS NULL OR d.last_seen >= sqlc.arg(active_since))
    AND d.revoked_at IS NULL
    AND u.disabled_at IS NULL
) f;
