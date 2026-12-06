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
  request_id       BLOB    NOT NULL CHECK (length(request_id) = 16) PRIMARY KEY,
  channel_id       BLOB    NOT NULL CHECK (length(channel_id) = 16)
                           REFERENCES channels(id) ON DELETE CASCADE,
  group_id         BLOB    NOT NULL CHECK (length(group_id) = 16),
  joiner_user      BLOB    NOT NULL CHECK (length(joiner_user) = 16),
  joiner_device    BLOB    NOT NULL CHECK (length(joiner_device) = 16),
  join_epoch       INTEGER NOT NULL CHECK (join_epoch >= 0),
  membership_added INTEGER NOT NULL,
  created          INTEGER NOT NULL,
  state            INTEGER NOT NULL DEFAULT 0 CHECK (state IN (0, 1, 2, 3)),
  claimant_user    BLOB    CHECK (claimant_user IS NULL OR length(claimant_user) = 16),
  claimant_device  BLOB    CHECK (claimant_device IS NULL OR length(claimant_device) = 16),
  claim_expires    INTEGER,
  claimed          INTEGER,
  parts_bytes      INTEGER CHECK (parts_bytes IS NULL OR parts_bytes >= 0),
  UNIQUE (channel_id, joiner_device, membership_added),
  CHECK (state NOT IN (1, 2) OR (claimant_user IS NOT NULL AND claimant_device IS NOT NULL
                                 AND claim_expires IS NOT NULL AND claimed IS NOT NULL)),
  CHECK (state <> 2 OR parts_bytes IS NOT NULL)
) STRICT;
CREATE INDEX history_requests_by_join ON history_requests(group_id, join_epoch);
CREATE INDEX history_requests_by_state ON history_requests(state, channel_id);
-- One row per claim taken (Task 20 fix round 1, M4): what a sharer's daily share count reads. A
-- lapsed claim reopens its request and clears the request's claim columns; its row here stays, so
-- churning claims still counts. The sweep prunes rows older than two days. bytes (Task 21) is what
-- the claim spent of the sharer's daily volume: the sizes the instance measured of the history blobs
-- it stored and the history envelopes it accepted under the claim, never a size a client reported.
CREATE TABLE history_claims (
  request_id      BLOB    NOT NULL CHECK (length(request_id) = 16)
                          REFERENCES history_requests(request_id) ON DELETE CASCADE,
  channel_id      BLOB    NOT NULL CHECK (length(channel_id) = 16),
  claimant_user   BLOB    NOT NULL CHECK (length(claimant_user) = 16),
  claimant_device BLOB    NOT NULL CHECK (length(claimant_device) = 16),
  claimed         INTEGER NOT NULL,
  bytes           INTEGER NOT NULL DEFAULT 0 CHECK (bytes >= 0),
  PRIMARY KEY (request_id, claimant_device, claimed)
) STRICT;
CREATE INDEX history_claims_by_sharer ON history_claims(channel_id, claimant_user, claimed);
-- Part C wave 4, task 21 (fingerprints, ruling R78): a fingerprint row names the uploading user as
-- well as the device, taken from the uploading session when the row is written, so the row stays the
-- instance's word on who sent the message after the device row is gone. Rows written before are
-- filled from their device's user; a row whose device is gone keeps the all-zero id, which matches no
-- sender. class is the upload's class (NULL in a row written before, which is never 2): the
-- fingerprint route leaves history envelopes, class 2, out (ruling R80).
ALTER TABLE message_fingerprints ADD COLUMN uploader_user BLOB NOT NULL
  DEFAULT x'00000000000000000000000000000000' CHECK (length(uploader_user) = 16);
ALTER TABLE message_fingerprints ADD COLUMN class INTEGER CHECK (class IS NULL OR class IN (0, 1, 2));
UPDATE message_fingerprints
   SET uploader_user = (SELECT d.user_id FROM devices d WHERE d.id = message_fingerprints.uploader_device)
 WHERE EXISTS (SELECT 1 FROM devices d WHERE d.id = message_fingerprints.uploader_device);
-- Part C wave 4, task 21 (history blobs): the reference of a history bundle part, PUT by the device
-- holding a live claim (protocol/09 § History). It is confirmed when written and expires at
-- history_expires, 30 days on, when the blob sweeper drops it like any expired reference; an
-- attachment's reference holds NULL. Its bytes count against the claim's daily volume
-- (history_claims.bytes) and, like an attachment's, toward blobs.quota_bytes_per_user; a claim
-- that lapses without done loses its parts at the next sweep (final review I1).
ALTER TABLE blob_refs ADD COLUMN history_expires INTEGER;
CREATE INDEX blob_refs_history_expiry ON blob_refs(history_expires) WHERE history_expires IS NOT NULL;
-- ==== end of tasks 19 to 21's Up ====

-- +goose Down
-- ==== Part C wave 4, task 21: the history blob references and the fingerprint columns go ====
-- A history blob's bytes that nothing else names are marked unreferenced, so the sweeper collects
-- them after blobs.gc_grace; then the references go.
UPDATE blobs SET unref_since = CAST(strftime('%s', 'now') AS INTEGER)
WHERE unref_since IS NULL
  AND blob_id IN (SELECT h.blob_id FROM blob_refs h WHERE h.history_expires IS NOT NULL)
  AND NOT EXISTS (SELECT 1 FROM blob_refs r WHERE r.blob_id = blobs.blob_id AND r.history_expires IS NULL)
  AND NOT EXISTS (SELECT 1 FROM backups k WHERE k.blob_id = blobs.blob_id);
DELETE FROM blob_refs WHERE history_expires IS NOT NULL;
DROP INDEX blob_refs_history_expiry;
ALTER TABLE blob_refs DROP COLUMN history_expires;
ALTER TABLE message_fingerprints DROP COLUMN class;
ALTER TABLE message_fingerprints DROP COLUMN uploader_user;
-- ==== end of task 21's Down ====

-- ==== Part C wave 4, task 19: back to class 0 and 1 and wire 6 ====
-- Task 20: the history requests go first; they reference channels, nothing references them.
DROP TABLE history_claims;
DROP TABLE history_requests;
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
