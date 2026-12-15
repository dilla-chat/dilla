-- Wire 9 (profile pictures and server icons): sessions admit wire 9, the only wire dillad offers
-- from this release; a session that negotiated wire 8 stays readable until it renegotiates, and is
-- told E_UPGRADE_REQUIRED meanwhile. The column swap of 00063 (wire 8), again.
ALTER TABLE sessions ADD COLUMN wire_version_next INTEGER NOT NULL DEFAULT 0 CHECK (wire_version_next IN (0, 2, 3, 4, 5, 6, 7, 8, 9));
UPDATE sessions SET wire_version_next = wire_version;
ALTER TABLE sessions DROP COLUMN wire_version;
ALTER TABLE sessions RENAME COLUMN wire_version_next TO wire_version;
