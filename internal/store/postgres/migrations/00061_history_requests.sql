-- +goose Up
-- ==== Part C wave 4, task 19: the history policy, class 2 and wire 7 (schema 054_history_requests.sql) ====
-- Part C wave 4, task 19 (wire 7): sessions admit wire 7, the only wire dillad offers from this
-- release; a session that negotiated wire 6 stays readable until it renegotiates, and is told
-- E_UPGRADE_REQUIRED meanwhile.
ALTER TABLE sessions ADD COLUMN wire_version_next BIGINT NOT NULL DEFAULT 0 CHECK (wire_version_next IN (0, 2, 3, 4, 5, 6, 7));
UPDATE sessions SET wire_version_next = wire_version;
ALTER TABLE sessions DROP COLUMN wire_version;
ALTER TABLE sessions RENAME COLUMN wire_version_next TO wire_version;
-- Part C wave 4, task 19 (class 2): an application message's upload class admits 2, a history
-- envelope (protocol/02 § Upload class), beside 0 (a post), 1 (anything else) and the legacy NULL.
-- message_fingerprints is unaffected. Postgres swaps the CHECK in place; the new one is validated
-- by one scan, and no row is rewritten.
ALTER TABLE mls_app_messages DROP CONSTRAINT mls_app_messages_class_check;
ALTER TABLE mls_app_messages ADD CONSTRAINT mls_app_messages_class_check CHECK (class IS NULL OR class IN (0, 1, 2));
-- Part C wave 4, task 19 (policy): how far back a sharing device reaches for a channel's newcomer.
-- depth_days is 0 (off), 7, 30 or -1 (all). A channel with no row reads 30, a DM or group DM too
-- (shared only with every member's opt-in, dm_optins_required); no row is written at upgrade, so
-- existing channels read 30 like new ones. The row goes with its channel. by_user is who set it.
CREATE TABLE channel_history_policy (
  channel_id         BYTEA  NOT NULL CHECK (octet_length(channel_id) = 16)
                            REFERENCES channels(id) ON DELETE CASCADE PRIMARY KEY,
  depth_days         BIGINT NOT NULL CHECK (depth_days IN (-1, 0, 7, 30)),
  dm_optins_required BIGINT NOT NULL DEFAULT 1 CHECK (dm_optins_required IN (0, 1)),
  updated            BIGINT NOT NULL,
  by_user            BYTEA  NOT NULL CHECK (octet_length(by_user) = 16)
);
-- ==== end of task 19's Up ====

-- +goose Down
-- ==== Part C wave 4, task 19: back to class 0 and 1 and wire 6 ====
DROP TABLE channel_history_policy;
-- A 00060 binary knows no class 2, and an alpha.12 core refuses such a row: the history envelopes
-- go first, then the old CHECK is restored.
DELETE FROM mls_app_messages WHERE class = 2;
ALTER TABLE mls_app_messages DROP CONSTRAINT mls_app_messages_class_check;
ALTER TABLE mls_app_messages ADD CONSTRAINT mls_app_messages_class_check CHECK (class IS NULL OR class IN (0, 1));
-- A rollback to a wire-6 binary: wire 7 selections become wire 6, the newest wire that binary speaks.
UPDATE sessions SET wire_version = 6 WHERE wire_version = 7;
ALTER TABLE sessions ADD COLUMN wire_version_prev BIGINT NOT NULL DEFAULT 0 CHECK (wire_version_prev IN (0, 2, 3, 4, 5, 6));
UPDATE sessions SET wire_version_prev = wire_version;
ALTER TABLE sessions DROP COLUMN wire_version;
ALTER TABLE sessions RENAME COLUMN wire_version_prev TO wire_version;
-- ==== end of task 19's Down ====
