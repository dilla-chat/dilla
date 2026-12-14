-- Wire 8's assets group (docs/superpowers/specs/2026-12-13-server-assets-and-soundboard-design.md § 1):
-- mls_groups.kind admits 4, a community's one assets group. The column's inline CHECK of 00002_mls.sql
-- is Postgres's mls_groups_kind_check, swapped in place; no row moves.
ALTER TABLE mls_groups DROP CONSTRAINT mls_groups_kind_check;
ALTER TABLE mls_groups ADD CONSTRAINT mls_groups_kind_check CHECK (kind IN (0, 1, 2, 3, 4));
