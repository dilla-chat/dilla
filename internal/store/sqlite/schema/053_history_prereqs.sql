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
