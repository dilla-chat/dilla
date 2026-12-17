-- +goose Up
-- ==== Wire 10: sessions admit wire 10 (schema 063_wire10.sql) ====
-- Wire 10 (custom server emoji and token reactions): sessions admit wire 10, the only wire dillad
-- offers from this release; a session that negotiated wire 9 stays readable until it renegotiates,
-- and is told E_UPGRADE_REQUIRED meanwhile. The column swap of 00068 (wire 9), again.
ALTER TABLE sessions ADD COLUMN wire_version_next INTEGER NOT NULL DEFAULT 0 CHECK (wire_version_next IN (0, 2, 3, 4, 5, 6, 7, 8, 9, 10));
UPDATE sessions SET wire_version_next = wire_version;
ALTER TABLE sessions DROP COLUMN wire_version;
ALTER TABLE sessions RENAME COLUMN wire_version_next TO wire_version;

-- +goose Down
-- ==== Wire 10: back to wire 9 ====
-- A wire-10 session is mapped back to 9 (as 00068 mapped 9 to 8), so a rolled-back wire-9 binary
-- keeps its bearer sessions; then the CHECK refuses 10 again.
UPDATE sessions SET wire_version = 9 WHERE wire_version = 10;
ALTER TABLE sessions ADD COLUMN wire_version_next INTEGER NOT NULL DEFAULT 0 CHECK (wire_version_next IN (0, 2, 3, 4, 5, 6, 7, 8, 9));
UPDATE sessions SET wire_version_next = wire_version;
ALTER TABLE sessions DROP COLUMN wire_version;
ALTER TABLE sessions RENAME COLUMN wire_version_next TO wire_version;
