-- +goose Up
-- ==== Wire 8: the assets group kind (schema 059_assets_group_kind.sql) ====
-- Wire 8's assets group (docs/superpowers/specs/2026-12-13-server-assets-and-soundboard-design.md § 1):
-- mls_groups.kind admits 4, a community's one assets group. The column's inline CHECK of 00002_mls.sql
-- is Postgres's mls_groups_kind_check, swapped in place; no row moves.
ALTER TABLE mls_groups DROP CONSTRAINT mls_groups_kind_check;
ALTER TABLE mls_groups ADD CONSTRAINT mls_groups_kind_check CHECK (kind IN (0, 1, 2, 3, 4));

-- +goose Down
-- ==== Wire 8: back to kinds 0 to 3 ====
-- The assets groups go first, with their rows (every reference to mls_groups cascades); then the old
-- CHECK.
DELETE FROM mls_groups WHERE kind = 4;
ALTER TABLE mls_groups DROP CONSTRAINT mls_groups_kind_check;
ALTER TABLE mls_groups ADD CONSTRAINT mls_groups_kind_check CHECK (kind IN (0, 1, 2, 3));
