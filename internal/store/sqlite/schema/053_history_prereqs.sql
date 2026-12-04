-- Part C wave 1, task 1 (backups): kinds 2 to 7 (2 archive chunk, 3 archive manifest, 4 settings,
-- 5 read markers, 6 blocks, 7 verifications) and the version compare-and-swap counts. Only kind 2
-- names a device; every other kind carries the all-zero id. SQLite cannot alter a CHECK, so the
-- table is rebuilt with its rows; nothing references backups.
CREATE TABLE backups_next (
  user_id      BLOB    NOT NULL CHECK (length(user_id) = 16)
                       REFERENCES users(id) ON DELETE CASCADE,
  kind         INTEGER NOT NULL CHECK (kind BETWEEN 0 AND 7),
  device_id    BLOB    NOT NULL CHECK (length(device_id) = 16),
  chunk_seq    INTEGER NOT NULL,
  blob_id      BLOB    NOT NULL CHECK (length(blob_id) = 32),
  manifest_sig BLOB,
  created      INTEGER NOT NULL,
  version      INTEGER NOT NULL DEFAULT 0,
  CHECK (kind = 2 OR device_id = x'00000000000000000000000000000000'),
  PRIMARY KEY (user_id, kind, device_id, chunk_seq)
) STRICT;
INSERT INTO backups_next (user_id, kind, device_id, chunk_seq, blob_id, manifest_sig, created)
SELECT user_id, kind, device_id, chunk_seq, blob_id, manifest_sig, created FROM backups;
DROP TABLE backups;
ALTER TABLE backups_next RENAME TO backups;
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
  group_id        BLOB    NOT NULL CHECK (length(group_id) = 16),
  seq             INTEGER NOT NULL,
  channel_id      BLOB    NOT NULL CHECK (length(channel_id) = 16)
                          REFERENCES channels(id) ON DELETE CASCADE,
  epoch           INTEGER NOT NULL,
  uploader_device BLOB    NOT NULL CHECK (length(uploader_device) = 16),
  commitment_c    BLOB    NOT NULL CHECK (length(commitment_c) = 32),
  franking_tag    BLOB    NOT NULL CHECK (length(franking_tag) = 32),
  recv_ts         INTEGER NOT NULL,
  franking_key_id BLOB    NOT NULL CHECK (length(franking_key_id) = 16),
  PRIMARY KEY (group_id, seq)
) STRICT;
CREATE INDEX message_fingerprints_by_channel ON message_fingerprints(channel_id, recv_ts);
