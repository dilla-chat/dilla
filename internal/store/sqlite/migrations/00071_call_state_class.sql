-- +goose Up
-- ==== Wire 10: upload class 6 (schema 064_call_state_class.sql) ====
-- Wire 10's call-state messages (share quality badge Task 1b, protocol/02 § Upload class): an
-- application message's upload class admits 6 (a call state, in a call group), beside 0 to 5 and
-- the legacy NULL. message_fingerprints is unaffected: only text groups write fingerprints. SQLite
-- cannot alter a CHECK, so the table is rebuilt with its rows, its columns in their order and its
-- one index, as 00067 did.
CREATE TABLE mls_app_messages_next (
  group_id        BLOB    NOT NULL CHECK (length(group_id) = 16)
                  REFERENCES mls_groups(group_id) ON DELETE CASCADE,
  seq             INTEGER NOT NULL,
  epoch           INTEGER NOT NULL,
  uploader_device BLOB    NOT NULL CHECK (length(uploader_device) = 16),
  blob            BLOB,                                   -- NULL once tombstoned
  commitment_c    BLOB             CHECK (commitment_c IS NULL OR length(commitment_c) = 32),
  franking_tag    BLOB    NOT NULL CHECK (length(franking_tag) = 32),
  size            INTEGER NOT NULL,
  created         INTEGER NOT NULL,                       -- recv_ts
  expires         INTEGER,                                -- NULL = retained (archival policy)
  deleted_at      INTEGER,
  franking_key_id BLOB    NOT NULL DEFAULT x'00000000000000000000000000000000'
                  CHECK (length(franking_key_id) = 16),
  class           INTEGER CHECK (class IS NULL OR class IN (0, 1, 2, 3, 4, 5, 6)),
  PRIMARY KEY (group_id, seq)
) STRICT;
INSERT INTO mls_app_messages_next (group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag,
                                   size, created, expires, deleted_at, franking_key_id, class)
SELECT group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag,
       size, created, expires, deleted_at, franking_key_id, class FROM mls_app_messages;
DROP TABLE mls_app_messages;
ALTER TABLE mls_app_messages_next RENAME TO mls_app_messages;
CREATE INDEX mls_app_messages_expiry ON mls_app_messages(expires) WHERE expires IS NOT NULL;

-- +goose Down
-- ==== Wire 10: back to classes 0 to 5 ====
-- A 00070 binary knows no class above 5: the call states go first, then the table is rebuilt with
-- the old CHECK.
DELETE FROM mls_app_messages WHERE class = 6;
CREATE TABLE mls_app_messages_prev (
  group_id        BLOB    NOT NULL CHECK (length(group_id) = 16)
                  REFERENCES mls_groups(group_id) ON DELETE CASCADE,
  seq             INTEGER NOT NULL,
  epoch           INTEGER NOT NULL,
  uploader_device BLOB    NOT NULL CHECK (length(uploader_device) = 16),
  blob            BLOB,                                   -- NULL once tombstoned
  commitment_c    BLOB             CHECK (commitment_c IS NULL OR length(commitment_c) = 32),
  franking_tag    BLOB    NOT NULL CHECK (length(franking_tag) = 32),
  size            INTEGER NOT NULL,
  created         INTEGER NOT NULL,                       -- recv_ts
  expires         INTEGER,                                -- NULL = retained (archival policy)
  deleted_at      INTEGER,
  franking_key_id BLOB    NOT NULL DEFAULT x'00000000000000000000000000000000'
                  CHECK (length(franking_key_id) = 16),
  class           INTEGER CHECK (class IS NULL OR class IN (0, 1, 2, 3, 4, 5)),
  PRIMARY KEY (group_id, seq)
) STRICT;
INSERT INTO mls_app_messages_prev (group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag,
                                   size, created, expires, deleted_at, franking_key_id, class)
SELECT group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag,
       size, created, expires, deleted_at, franking_key_id, class FROM mls_app_messages;
DROP TABLE mls_app_messages;
ALTER TABLE mls_app_messages_prev RENAME TO mls_app_messages;
CREATE INDEX mls_app_messages_expiry ON mls_app_messages(expires) WHERE expires IS NOT NULL;
