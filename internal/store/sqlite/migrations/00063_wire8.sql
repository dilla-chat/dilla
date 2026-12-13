-- +goose Up
-- ==== Wire 8: sessions admit wire 8 (schema 056_wire8.sql) ====
-- Wire 8 (the server assets group and sound plays): sessions admit wire 8, the only wire dillad
-- offers from this release; a session that negotiated wire 7 stays readable until it renegotiates,
-- and is told E_UPGRADE_REQUIRED meanwhile. The column swap of 00061 (wire 7), again.
ALTER TABLE sessions ADD COLUMN wire_version_next INTEGER NOT NULL DEFAULT 0 CHECK (wire_version_next IN (0, 2, 3, 4, 5, 6, 7, 8));
UPDATE sessions SET wire_version_next = wire_version;
ALTER TABLE sessions DROP COLUMN wire_version;
ALTER TABLE sessions RENAME COLUMN wire_version_next TO wire_version;

-- +goose Down
-- ==== Wire 8: back to wire 7 ====
-- A wire-8 session is mapped back to 7 (as 00061 mapped 7 to 6), so a rolled-back wire-7 binary
-- keeps its bearer sessions; then the CHECK refuses 8 again.
UPDATE sessions SET wire_version = 7 WHERE wire_version = 8;
ALTER TABLE sessions ADD COLUMN wire_version_next INTEGER NOT NULL DEFAULT 0 CHECK (wire_version_next IN (0, 2, 3, 4, 5, 6, 7));
UPDATE sessions SET wire_version_next = wire_version;
ALTER TABLE sessions DROP COLUMN wire_version;
ALTER TABLE sessions RENAME COLUMN wire_version_next TO wire_version;
