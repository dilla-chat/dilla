-- +goose Up
-- ==== Part C wave 1, task 1: backups kinds 2 to 7 with a version (schema 053_history_prereqs.sql) ====
-- Part C wave 1, task 1 (backups): kinds 2 to 7 (2 archive chunk, 3 archive manifest, 4 settings,
-- 5 read markers, 6 blocks, 7 verifications) and the version compare-and-swap counts. Only kind 2
-- names a device (backups_check, unchanged); every other kind carries the all-zero id.
ALTER TABLE backups DROP CONSTRAINT backups_kind_check;
ALTER TABLE backups ADD CONSTRAINT backups_kind_check CHECK (kind BETWEEN 0 AND 7);
ALTER TABLE backups ADD COLUMN version BIGINT NOT NULL DEFAULT 0;
-- ==== end of task 1's Up ====

-- +goose Down
-- ==== Part C wave 1, task 1: backups back to kinds 0 to 2 ====
-- An older binary serves kinds 0 and 1 only and keeps kind 2 rows, so those stay as they are. The
-- rows of kinds 3 to 7 go; their bytes, when nothing else names them, are marked unreferenced so
-- the sweeper collects them after blobs.gc_grace.
UPDATE blobs SET unref_since = EXTRACT(EPOCH FROM now())::bigint
WHERE unref_since IS NULL
  AND blob_id IN (SELECT blob_id FROM backups WHERE kind BETWEEN 3 AND 7)
  AND NOT EXISTS (SELECT 1 FROM backups k WHERE k.blob_id = blobs.blob_id AND k.kind BETWEEN 0 AND 2)
  AND NOT EXISTS (SELECT 1 FROM blob_refs r WHERE r.blob_id = blobs.blob_id);
DELETE FROM backups WHERE kind BETWEEN 3 AND 7;
ALTER TABLE backups DROP COLUMN version;
ALTER TABLE backups DROP CONSTRAINT backups_kind_check;
ALTER TABLE backups ADD CONSTRAINT backups_kind_check CHECK (kind IN (0, 1, 2));
-- ==== end of task 1's Down ====
