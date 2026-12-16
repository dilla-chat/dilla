-- Wire 10 (custom server emoji and token reactions): sessions admit wire 10, the only wire dillad
-- offers from this release; a session that negotiated wire 9 stays readable until it renegotiates,
-- and is told E_UPGRADE_REQUIRED meanwhile. The column swap of 00068 (wire 9), again.
ALTER TABLE sessions ADD COLUMN wire_version_next INTEGER NOT NULL DEFAULT 0 CHECK (wire_version_next IN (0, 2, 3, 4, 5, 6, 7, 8, 9, 10));
UPDATE sessions SET wire_version_next = wire_version;
ALTER TABLE sessions DROP COLUMN wire_version;
ALTER TABLE sessions RENAME COLUMN wire_version_next TO wire_version;
