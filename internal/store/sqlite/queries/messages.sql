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

-- name: DeleteEndedCallMessages :execrows
-- Invariant 10: the messages of a call are not kept once its group (kind 1) is closed. At most max_rows of them,
-- oldest first.
DELETE FROM mls_app_messages
 WHERE mls_app_messages.group_id = sqlc.arg(group_id)
   AND mls_app_messages.seq IN (
     SELECT m.seq FROM mls_app_messages m JOIN mls_groups g ON g.group_id = m.group_id
      WHERE m.group_id = sqlc.arg(group_id) AND g.kind = 1 AND g.closed_at IS NOT NULL
      ORDER BY m.seq LIMIT sqlc.arg(max_rows));

-- name: ListEndedCallsWithMessages :many
-- The closed call groups (kind 1) after `after` that still hold a message, in group order.
SELECT g.group_id FROM mls_groups g
 WHERE g.kind = 1 AND g.closed_at IS NOT NULL AND g.group_id > sqlc.arg(after)
   AND EXISTS (SELECT 1 FROM mls_app_messages m WHERE m.group_id = g.group_id)
 ORDER BY g.group_id LIMIT sqlc.arg(max_rows);

-- name: PruneAppMessages :execrows
-- Invariant 10 has TWO independent deletion triggers (R28/D14); a row goes when EITHER fires.
--   (1) DELIVERY retention: every ELIGIBLE cursor has passed the row (cursor_floor), or the row
--       is older than MessageRetention (delivery_floor). cursor_floor = 0 means one of two
--       things: no device of the group is eligible, or an eligible member device has
--       acknowledged nothing yet (it has no cursor row, or one at 0). Either must delete NOTHING
--       rather than everything -- hence the guard. `seq` is 1-based, so `seq <= 0` already
--       matches nothing and the guard is belt-and-braces: it is kept because it states the rule
--       where the rule is enforced, and because it stops a future 0-based or signed cursor from
--       emptying a group silently.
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
-- MONOTONE by the `<`: a later sweep whose eligible devices have gone (every one revoked, of a
-- disabled user, or neither seen nor acknowledging for 90 days, so the floor falls back to 0)
-- must not walk the high-water back down and un-say a deletion that happened.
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
-- The retention floor: the lowest seq an ELIGIBLE device has acknowledged in this group, or 0 when
-- nothing is eligible. A device is eligible when it is not revoked, its user is not disabled, and
-- it is inside the 90-day inactivity horizon, `active_since`.
--
-- A CURRENT MEMBER device (a leaf with no `removed_epoch`) is inside the horizon while it is SEEN
-- OR ACKNOWLEDGING: its `devices.last_seen` is inside it, or its cursor row's `updated` is. Either
-- is enough, and each covers what the other loses (Task 10's two fix rounds):
--   * `updated` alone moves only on an acknowledgement at or above the last one, so in a group silent
--     for 90 days every cursor is idle, and the next message was pruned as soon as its sender's
--     device acknowledged it.
--   * `last_seen` alone is what the gateway last recorded about the device's connection (at
--     `ready`, at `resumed`, and once a day while the connection stays up). A device is reading
--     when its cursor moves, whatever that record says, and must not be dropped while it is.
-- It holds the floor at its cursor's `last_seq`, or at 0 with no cursor row in the group (Task 10,
-- Jonas 2026-12-24: "count cursorless as 0"): a device has no cursor row until its first
-- POST /cursor, so a Bot that had just joined, or a device added while offline, was absent from
-- the aggregate, the sweep deleted past it, and its first catch-up read E_PRUNED for good. A
-- cursorless member has `last_seen` alone. A member that is neither seen nor acknowledging does
-- not hold the floor -- one abandoned phone must not pin a community's storage forever.
--
-- Every other cursor row has its own `updated` alone. Its `devices` row is missing: there is no
-- `last_seen` to read, and an orphan must not hold the floor for ever. Or its device is not a
-- current member of the group: nothing deletes a cursor row when its device leaves or is removed,
-- so such rows exist, and being seen says nothing about a group the device is no longer in.
--
-- The first half drops no ROW that `c.updated >= active_since` counted on its own: that test is
-- one side of the OR, under the same revoked and disabled tests. The claim is per counted row, not
-- about every group's floor. A group in which the earlier test counted nobody had floor 0, which
-- deletes nothing by cursor; when its only candidates are seen members with idle cursors, the
-- floor is now the lowest of those cursors, so it ROSE. The rise reaches only rows the delivery
-- floor has already deleted by age: a cursor at L says seqs up to L existed when it was written,
-- an idle one was written more than 90 days ago, and MessageRetention is at most 30 days. It
-- would reach live rows if ciphertext could outlive the inactivity horizon.
--
-- The joins are LEFT joins on purpose: a cursor or a member whose `devices` or `users` row is
-- missing passes the revoked and disabled tests, and a member with neither a `devices` row nor a
-- cursor row HOLDS the floor at 0, which is the conservative direction. Holding costs storage (at
-- most MessageRetention of it: the delivery floor still deletes by age); dropping costs
-- ciphertext a device never received.
--
-- The member set in the first half is an uncorrelated IN on purpose: both engines build it once a
-- call, from the group's own leaves. Written as a correlated EXISTS it took more than three times
-- as long on both. SQLite probed `mls_members_by_device` once per cursor row and walked every
-- group that device is in, and Postgres hashed the whole member table.
SELECT CAST(COALESCE(MIN(f.seq), 0) AS INTEGER) AS min_seq
FROM (
  SELECT c.last_seq AS seq
  FROM device_cursors c
  LEFT JOIN devices d ON d.id = c.device_id
  LEFT JOIN users u ON u.id = d.user_id
  WHERE c.group_id = sqlc.arg(group_id)
    AND d.revoked_at IS NULL
    AND u.disabled_at IS NULL
    AND (c.updated >= sqlc.arg(active_since)
         OR (d.last_seen >= sqlc.arg(active_since)
             AND c.device_id IN (SELECT y.device_id FROM mls_members y
                                  WHERE y.group_id = sqlc.arg(group_id)
                                    AND y.removed_epoch IS NULL)))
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

-- name: DeleteCursorsByUser :execrows
DELETE FROM device_cursors WHERE device_id IN (SELECT d.id FROM devices d WHERE d.user_id = ?);

-- name: DeleteSlowmodeMarksByUser :execrows
DELETE FROM slowmode_marks WHERE user_id = ?;
