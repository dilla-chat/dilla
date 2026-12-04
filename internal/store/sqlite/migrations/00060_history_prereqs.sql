-- +goose Up
-- ==== Part C wave 1, task 1: backups kinds 2 to 7 with a version (schema 053_history_prereqs.sql) ====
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

-- +goose Down
-- ==== Part C wave 1, task 1: backups back to kinds 0 to 2 ====
-- An older binary serves kinds 0 and 1 only and keeps kind 2 rows, so those stay as they are. The
-- rows of kinds 3 to 7 go; their bytes, when nothing else names them, are marked unreferenced so
-- the sweeper collects them after blobs.gc_grace.
UPDATE blobs SET unref_since = CAST(strftime('%s', 'now') AS INTEGER)
WHERE unref_since IS NULL
  AND blob_id IN (SELECT blob_id FROM backups WHERE kind BETWEEN 3 AND 7)
  AND NOT EXISTS (SELECT 1 FROM backups k WHERE k.blob_id = blobs.blob_id AND k.kind BETWEEN 0 AND 2)
  AND NOT EXISTS (SELECT 1 FROM blob_refs r WHERE r.blob_id = blobs.blob_id);
CREATE TABLE backups_prev (
  user_id      BLOB    NOT NULL CHECK (length(user_id) = 16)
                       REFERENCES users(id) ON DELETE CASCADE,
  kind         INTEGER NOT NULL CHECK (kind IN (0, 1, 2)),
  device_id    BLOB    NOT NULL CHECK (length(device_id) = 16),
  chunk_seq    INTEGER NOT NULL,
  blob_id      BLOB    NOT NULL CHECK (length(blob_id) = 32),
  manifest_sig BLOB,
  created      INTEGER NOT NULL,
  -- kind 0 (root) and kind 1 (state) are not device scoped and carry the
  -- all-zero id; kind 2 (chunk) carries a real device id.
  CHECK (kind = 2 OR device_id = x'00000000000000000000000000000000'),
  PRIMARY KEY (user_id, kind, device_id, chunk_seq)
) STRICT;
INSERT INTO backups_prev (user_id, kind, device_id, chunk_seq, blob_id, manifest_sig, created)
SELECT user_id, kind, device_id, chunk_seq, blob_id, manifest_sig, created FROM backups WHERE kind <= 2;
DROP TABLE backups;
ALTER TABLE backups_prev RENAME TO backups;
-- ==== end of task 1's Down ====
