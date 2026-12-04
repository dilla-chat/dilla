-- Part C wave 1, task 1 (backups): kinds 2 to 7 (2 archive chunk, 3 archive manifest, 4 settings,
-- 5 read markers, 6 blocks, 7 verifications) and the version compare-and-swap counts. Only kind 2
-- names a device (backups_check, unchanged); every other kind carries the all-zero id.
ALTER TABLE backups DROP CONSTRAINT backups_kind_check;
ALTER TABLE backups ADD CONSTRAINT backups_kind_check CHECK (kind BETWEEN 0 AND 7);
ALTER TABLE backups ADD COLUMN version BIGINT NOT NULL DEFAULT 0;
