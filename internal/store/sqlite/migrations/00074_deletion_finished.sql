-- +goose Up
-- 065_deletion_finished.sql: which deleted accounts have nothing left to delete, migration 00074_deletion_finished.sql.
-- deletion_finished_at is set by the hourly pass (internal/ops/finish_deletions.go) once it has been over the account. The
-- index holds only the accounts it still has to look at, so the finished ones cost it nothing. A Bot's account ends with
-- its installation and is not in it.
ALTER TABLE users ADD COLUMN deletion_finished_at INTEGER;
CREATE INDEX users_deletion_unfinished ON users(id) WHERE kind = 0 AND deleted_at IS NOT NULL AND deletion_finished_at IS NULL;

-- +goose Down
DROP INDEX users_deletion_unfinished;
ALTER TABLE users DROP COLUMN deletion_finished_at;
