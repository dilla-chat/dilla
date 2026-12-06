-- +goose Up
-- ==== Part C wave 4, task 19: the history policy, class 2 and wire 7 (schema 054_history_requests.sql) ====
-- Part C wave 4, task 19 (wire 7): sessions admit wire 7, the only wire dillad offers from this
-- release; a session that negotiated wire 6 stays readable until it renegotiates, and is told
-- E_UPGRADE_REQUIRED meanwhile.
ALTER TABLE sessions ADD COLUMN wire_version_next INTEGER NOT NULL DEFAULT 0 CHECK (wire_version_next IN (0, 2, 3, 4, 5, 6, 7));
UPDATE sessions SET wire_version_next = wire_version;
ALTER TABLE sessions DROP COLUMN wire_version;
ALTER TABLE sessions RENAME COLUMN wire_version_next TO wire_version;
-- Part C wave 4, task 19 (class 2): an application message's upload class admits 2, a history
-- envelope (protocol/02 § Upload class), beside 0 (a post), 1 (anything else) and the legacy NULL.
-- message_fingerprints is unaffected. SQLite cannot alter a CHECK, so the table is rebuilt with its
-- rows, its columns in their order and its one index; nothing references mls_app_messages.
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
  class           INTEGER CHECK (class IS NULL OR class IN (0, 1, 2)),
  PRIMARY KEY (group_id, seq)
) STRICT;
INSERT INTO mls_app_messages_next (group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag,
                                   size, created, expires, deleted_at, franking_key_id, class)
SELECT group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag,
       size, created, expires, deleted_at, franking_key_id, class FROM mls_app_messages;
DROP TABLE mls_app_messages;
ALTER TABLE mls_app_messages_next RENAME TO mls_app_messages;
CREATE INDEX mls_app_messages_expiry ON mls_app_messages(expires) WHERE expires IS NOT NULL;
-- Part C wave 4, task 19 (policy): how far back a sharing device reaches for a channel's newcomer.
-- depth_days is 0 (off), 7, 30 or -1 (all). A channel with no row reads 30, a DM or group DM too
-- (shared only with every member's opt-in, dm_optins_required); no row is written at upgrade, so
-- existing channels read 30 like new ones. The row goes with its channel. by_user is who set it.
CREATE TABLE channel_history_policy (
  channel_id         BLOB    NOT NULL CHECK (length(channel_id) = 16)
                             REFERENCES channels(id) ON DELETE CASCADE PRIMARY KEY,
  depth_days         INTEGER NOT NULL CHECK (depth_days IN (-1, 0, 7, 30)),
  dm_optins_required INTEGER NOT NULL DEFAULT 1 CHECK (dm_optins_required IN (0, 1)),
  updated            INTEGER NOT NULL,
  by_user            BLOB    NOT NULL CHECK (length(by_user) = 16)
) STRICT;
-- ==== end of task 19's Up ====

-- +goose Down
-- ==== Part C wave 4, task 19: back to class 0 and 1 and wire 6 ====
DROP TABLE channel_history_policy;
-- A 00060 binary knows no class 2, and an alpha.12 core refuses such a row: the history envelopes
-- go first, then the table is rebuilt with the old CHECK.
DELETE FROM mls_app_messages WHERE class = 2;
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
  class           INTEGER CHECK (class IS NULL OR class IN (0, 1)),
  PRIMARY KEY (group_id, seq)
) STRICT;
INSERT INTO mls_app_messages_prev (group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag,
                                   size, created, expires, deleted_at, franking_key_id, class)
SELECT group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag,
       size, created, expires, deleted_at, franking_key_id, class FROM mls_app_messages;
DROP TABLE mls_app_messages;
ALTER TABLE mls_app_messages_prev RENAME TO mls_app_messages;
CREATE INDEX mls_app_messages_expiry ON mls_app_messages(expires) WHERE expires IS NOT NULL;
-- A rollback to a wire-6 binary: wire 7 selections become wire 6, the newest wire that binary speaks.
UPDATE sessions SET wire_version = 6 WHERE wire_version = 7;
ALTER TABLE sessions ADD COLUMN wire_version_prev INTEGER NOT NULL DEFAULT 0 CHECK (wire_version_prev IN (0, 2, 3, 4, 5, 6));
UPDATE sessions SET wire_version_prev = wire_version;
ALTER TABLE sessions DROP COLUMN wire_version;
ALTER TABLE sessions RENAME COLUMN wire_version_prev TO wire_version;
-- ==== end of task 19's Down ====
