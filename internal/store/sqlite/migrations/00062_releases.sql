-- +goose Up
-- The releases channel (docs/superpowers/specs/2026-12-06-releases-channel-design.md): per community, whether
-- the Bot posts dilla's release notes and into which channel. A community with no row has it off. enabled_at
-- is when it was last turned on; updated_by and updated_at are the last change. The row goes with its community.
CREATE TABLE community_releases (
  community_id BLOB    NOT NULL CHECK (length(community_id) = 16)
                          REFERENCES communities(id) ON DELETE CASCADE PRIMARY KEY,
  enabled      INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
  channel_id   BLOB    CHECK (channel_id IS NULL OR length(channel_id) = 16),
  enabled_at   INTEGER NOT NULL DEFAULT 0,
  updated_by   BLOB    NOT NULL CHECK (length(updated_by) = 16),
  updated_at   INTEGER NOT NULL
) STRICT;
-- One row per release event a community's channel has been told of, the exactly-once key of the Bot's
-- posts: event 0 is a release published, 1 is the running server's version (what the instance now runs).
-- kind is the release kind, 0 server or 1 desktop, so the Bot knows which notes it posts; created_at orders
-- the pending rows. posted_at is NULL until the Bot confirms the post; the baseline row written when the
-- feature is enabled is written already posted. given_up_at is set instead when the Bot gave the post up
-- (it can never be sent): the row is retired, not posted, and no longer pending.
CREATE TABLE release_posts (
  community_id BLOB    NOT NULL CHECK (length(community_id) = 16)
                          REFERENCES communities(id) ON DELETE CASCADE,
  channel_id   BLOB    NOT NULL CHECK (length(channel_id) = 16),
  tag          TEXT    NOT NULL CHECK (length(tag) BETWEEN 1 AND 64),
  event        INTEGER NOT NULL CHECK (event IN (0, 1)),
  kind         INTEGER NOT NULL CHECK (kind IN (0, 1)),
  created_at   INTEGER NOT NULL,
  posted_at    INTEGER,
  given_up_at  INTEGER,
  PRIMARY KEY (community_id, channel_id, tag, event)
) STRICT;
CREATE INDEX release_posts_pending ON release_posts(community_id) WHERE posted_at IS NULL AND given_up_at IS NULL;
-- +goose Down
DROP TABLE release_posts;
DROP TABLE community_releases;
