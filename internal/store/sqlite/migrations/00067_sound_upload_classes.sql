-- +goose Up
-- ==== Wire 8: upload classes 3 to 5 (schema 060_sound_upload_classes.sql) ====
-- Wire 8's sound plays, stops and asset messages (docs/superpowers/specs/2026-12-13-server-assets-and-soundboard-design.md
-- § 5, protocol/02 § Upload class): an application message's upload class admits 3 (a sound play), 4 (a
-- sound stop) and 5 (an asset message), beside 0, 1, 2 and the legacy NULL. message_fingerprints is
-- unaffected: only text groups write fingerprints, and they never take a class above 2. SQLite cannot
-- alter a CHECK, so the table is rebuilt with its rows, its columns in their order and its one index,
-- as 00061 did. Nothing references mls_app_messages, so the rebuild is safe in goose's transaction with
-- foreign_keys on: dropping it cascades nowhere.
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
  class           INTEGER CHECK (class IS NULL OR class IN (0, 1, 2, 3, 4, 5)),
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
-- ==== Wire 8: back to classes 0 to 2 ====
-- A 00066 binary knows no class above 2: the plays, stops and asset messages go first, then the table
-- is rebuilt with the old CHECK.
DELETE FROM mls_app_messages WHERE class IN (3, 4, 5);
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
  class           INTEGER CHECK (class IS NULL OR class IN (0, 1, 2)),
  PRIMARY KEY (group_id, seq)
) STRICT;
INSERT INTO mls_app_messages_prev (group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag,
                                   size, created, expires, deleted_at, franking_key_id, class)
SELECT group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag,
       size, created, expires, deleted_at, franking_key_id, class FROM mls_app_messages;
DROP TABLE mls_app_messages;
ALTER TABLE mls_app_messages_prev RENAME TO mls_app_messages;
CREATE INDEX mls_app_messages_expiry ON mls_app_messages(expires) WHERE expires IS NOT NULL;
