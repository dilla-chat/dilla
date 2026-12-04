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
