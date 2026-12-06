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
-- Part C wave 4, task 20 (requests): one row per device that gained a channel and wants its history
-- (protocol/09 § History). It is raised in the transaction of the commit that adds the device to the
-- channel's text group, for a person (joiner_user) whose channel_members row is membership_added;
-- the unique key is what keeps a resync, a heal, a re-join or a second commit of one bulk grant from
-- raising a second request for the same device and membership. state is 0 open, 1 claimed, 2 done,
-- 3 expired. A claim names the claimant's user and device, when it was taken (claimed, which the
-- sharer's daily limits count from) and when it lapses (claim_expires); a lapsed claim is open again.
-- parts_bytes is what the claimant reported uploading when it was done. The row goes with its
-- channel. No content, key or envelope is ever stored here.
CREATE TABLE history_requests (
  request_id       BYTEA  NOT NULL CHECK (octet_length(request_id) = 16) PRIMARY KEY,
  channel_id       BYTEA  NOT NULL CHECK (octet_length(channel_id) = 16)
                          REFERENCES channels(id) ON DELETE CASCADE,
  group_id         BYTEA  NOT NULL CHECK (octet_length(group_id) = 16),
  joiner_user      BYTEA  NOT NULL CHECK (octet_length(joiner_user) = 16),
  joiner_device    BYTEA  NOT NULL CHECK (octet_length(joiner_device) = 16),
  join_epoch       BIGINT NOT NULL CHECK (join_epoch >= 0),
  membership_added BIGINT NOT NULL,
  created          BIGINT NOT NULL,
  state            BIGINT NOT NULL DEFAULT 0 CHECK (state IN (0, 1, 2, 3)),
  claimant_user    BYTEA  CHECK (claimant_user IS NULL OR octet_length(claimant_user) = 16),
  claimant_device  BYTEA  CHECK (claimant_device IS NULL OR octet_length(claimant_device) = 16),
  claim_expires    BIGINT,
  claimed          BIGINT,
  parts_bytes      BIGINT CHECK (parts_bytes IS NULL OR parts_bytes >= 0),
  UNIQUE (channel_id, joiner_device, membership_added),
  CHECK (state NOT IN (1, 2) OR (claimant_user IS NOT NULL AND claimant_device IS NOT NULL
                                 AND claim_expires IS NOT NULL AND claimed IS NOT NULL)),
  CHECK (state <> 2 OR parts_bytes IS NOT NULL)
);
CREATE INDEX history_requests_by_join ON history_requests(group_id, join_epoch);
CREATE INDEX history_requests_by_state ON history_requests(state, channel_id);
-- One row per claim taken (Task 20 fix round 1, M4): what a sharer's daily share count reads. A
-- lapsed claim reopens its request and clears the request's claim columns; its row here stays, so
-- churning claims still counts. The sweep prunes rows older than two days.
CREATE TABLE history_claims (
  request_id      BYTEA  NOT NULL CHECK (octet_length(request_id) = 16)
                         REFERENCES history_requests(request_id) ON DELETE CASCADE,
  channel_id      BYTEA  NOT NULL CHECK (octet_length(channel_id) = 16),
  claimant_user   BYTEA  NOT NULL CHECK (octet_length(claimant_user) = 16),
  claimant_device BYTEA  NOT NULL CHECK (octet_length(claimant_device) = 16),
  claimed         BIGINT NOT NULL,
  PRIMARY KEY (request_id, claimant_device, claimed)
);
CREATE INDEX history_claims_by_sharer ON history_claims(channel_id, claimant_user, claimed);
-- ==== end of tasks 19 and 20's Up ====

-- +goose Down
-- ==== Part C wave 4, task 19: back to class 0 and 1 and wire 6 ====
-- Task 20: the history requests go first; they reference channels, nothing references them.
DROP TABLE history_claims;
DROP TABLE history_requests;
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
