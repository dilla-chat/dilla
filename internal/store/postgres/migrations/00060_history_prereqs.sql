-- +goose Up
-- ==== Part C wave 1, task 1: backups kinds 2 to 7 with a version (schema 053_history_prereqs.sql) ====
-- Part C wave 1, task 1 (backups): kinds 2 to 7 (2 archive chunk, 3 archive manifest, 4 settings,
-- 5 read markers, 6 blocks, 7 verifications) and the version compare-and-swap counts. Only kind 2
-- names a device (backups_check, unchanged); every other kind carries the all-zero id.
ALTER TABLE backups DROP CONSTRAINT backups_kind_check;
ALTER TABLE backups ADD CONSTRAINT backups_kind_check CHECK (kind BETWEEN 0 AND 7);
ALTER TABLE backups ADD COLUMN version BIGINT NOT NULL DEFAULT 0;
-- ==== end of task 1's Up ====
-- ==== Part C wave 1, task 2: message fingerprints kept past the ciphertext (schema 053_history_prereqs.sql) ====
-- Part C wave 1, task 2 (fingerprints): each message's fingerprint row, (seq, epoch, uploader_device,
-- C, T, recv_ts) and the franking key id, kept past the ciphertext's retention so a newcomer's
-- shared history can be checked against it (protocol/02 § Retention). About 150 bytes of data a
-- message, 200 to 300 bytes on disk with its indexes, and no content. A delete (tombstone) and retention pruning never touch it; the row goes only
-- with its channel: the cascade below on a hard delete, or the store's explicit delete in the
-- transaction that soft-deletes the channel or deletes its community. Only an upload whose group
-- has a live channel (a text group of a channel, DM or group DM) writes one.
CREATE TABLE message_fingerprints (
  group_id        BYTEA  NOT NULL CHECK (octet_length(group_id) = 16),
  seq             BIGINT NOT NULL,
  channel_id      BYTEA  NOT NULL CHECK (octet_length(channel_id) = 16)
                         REFERENCES channels(id) ON DELETE CASCADE,
  epoch           BIGINT NOT NULL,
  uploader_device BYTEA  NOT NULL CHECK (octet_length(uploader_device) = 16),
  commitment_c    BYTEA  NOT NULL CHECK (octet_length(commitment_c) = 32),
  franking_tag    BYTEA  NOT NULL CHECK (octet_length(franking_tag) = 32),
  recv_ts         BIGINT NOT NULL,
  franking_key_id BYTEA  NOT NULL CHECK (octet_length(franking_key_id) = 16),
  PRIMARY KEY (group_id, seq)
);
CREATE INDEX message_fingerprints_by_channel ON message_fingerprints(channel_id, recv_ts);
-- The backfill: every stored message that has a commitment (a tombstoned one keeps it), in a text
-- group (kind 0) whose channel is live. A row without commitment_c has nothing to check against and
-- is skipped. ON CONFLICT makes a rerun a no-op.
INSERT INTO message_fingerprints (group_id, seq, channel_id, epoch, uploader_device, commitment_c,
                                  franking_tag, recv_ts, franking_key_id)
SELECT m.group_id, m.seq, c.id, m.epoch, m.uploader_device, m.commitment_c,
       m.franking_tag, m.created, m.franking_key_id
  FROM mls_app_messages m
  JOIN mls_groups g ON g.group_id = m.group_id
  JOIN channels c ON c.id = g.target_id
 WHERE g.kind = 0 AND c.deleted_at IS NULL AND m.commitment_c IS NOT NULL
ON CONFLICT (group_id, seq) DO NOTHING;
-- ==== end of task 2's Up ====

-- +goose Down
-- ==== Part C wave 1, task 2: the fingerprint rows go (first: the reverse of the Up) ====
-- Nothing else references message_fingerprints, so this is independent of task 1's rebuild.
DROP TABLE message_fingerprints;
-- ==== end of task 2's Down ====

-- ==== Part C wave 1, task 1: backups back to kinds 0 to 2 ====
-- An older binary serves kinds 0 and 1 only and keeps kind 2 rows, so those stay as they are. The
-- rows of kinds 3 to 7 go; their bytes, when nothing else names them, are marked unreferenced so
-- the sweeper collects them after blobs.gc_grace.
UPDATE blobs SET unref_since = EXTRACT(EPOCH FROM now())::bigint
WHERE unref_since IS NULL
  AND blob_id IN (SELECT blob_id FROM backups WHERE kind BETWEEN 3 AND 7)
  AND NOT EXISTS (SELECT 1 FROM backups k WHERE k.blob_id = blobs.blob_id AND k.kind BETWEEN 0 AND 2)
  AND NOT EXISTS (SELECT 1 FROM blob_refs r WHERE r.blob_id = blobs.blob_id);
DELETE FROM backups WHERE kind BETWEEN 3 AND 7;
ALTER TABLE backups DROP COLUMN version;
ALTER TABLE backups DROP CONSTRAINT backups_kind_check;
ALTER TABLE backups ADD CONSTRAINT backups_kind_check CHECK (kind IN (0, 1, 2));
-- ==== end of task 1's Down ====
