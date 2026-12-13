-- +goose Up
-- The soundboard (docs/superpowers/specs/2026-12-13-server-assets-and-soundboard-design.md § 7): every
-- existing community's @everyone role (position 0) gains bit 27 manage_sounds and bit 28 use_soundboard,
-- 402653184 = 1<<27 | 1<<28, as a new community's does. The OR is idempotent: a role that already holds
-- them is unchanged, and no other role is touched.
UPDATE roles SET allow = allow | 402653184 WHERE position = 0;

-- +goose Down
-- The bits stay on the roles: a binary from before 00064 masks bits 27 and 28 away on read.
