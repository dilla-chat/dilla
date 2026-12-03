-- +goose Up
-- Voice moderation (batch 4): a member's server mute and deafen, set by a moderator with mute_members at
-- community level. The row hangs off the community, not the membership, so leaving and rejoining the
-- community does not clear it; both flags false is no row. by_user is the moderator who set it last.
CREATE TABLE voice_moderation (
  community_id BLOB    NOT NULL CHECK (length(community_id) = 16)
                       REFERENCES communities(id) ON DELETE CASCADE,
  user_id      BLOB    NOT NULL CHECK (length(user_id) = 16)
                       REFERENCES users(id) ON DELETE CASCADE,
  muted        INTEGER NOT NULL CHECK (muted IN (0, 1)),
  deafened     INTEGER NOT NULL CHECK (deafened IN (0, 1)),
  by_user      BLOB    NOT NULL CHECK (length(by_user) = 16)
                       REFERENCES users(id) ON DELETE RESTRICT,
  updated      INTEGER NOT NULL CHECK (updated >= 0),
  PRIMARY KEY (community_id, user_id)
) STRICT;
-- Every voice moderation action (1 mute, 2 unmute, 3 deafen, 4 undeafen, 5 move, 6 disconnect): the
-- feed the Bot seals into moderation cases. seq orders the feed; channel_id is all zero for the
-- community-wide mute and deafen. Rows older than 30 days go as new ones are written.
CREATE TABLE voice_moderation_events (
  seq           INTEGER PRIMARY KEY AUTOINCREMENT,
  event_id      BLOB    NOT NULL UNIQUE CHECK (length(event_id) = 16),
  community_id  BLOB    NOT NULL CHECK (length(community_id) = 16)
                        REFERENCES communities(id) ON DELETE CASCADE,
  actor         BLOB    NOT NULL CHECK (length(actor) = 16),
  target        BLOB    NOT NULL CHECK (length(target) = 16),
  action        INTEGER NOT NULL CHECK (action BETWEEN 1 AND 6),
  channel_id    BLOB    NOT NULL CHECK (length(channel_id) = 16),
  to_channel_id BLOB    CHECK (to_channel_id IS NULL OR length(to_channel_id) = 16),
  at            INTEGER NOT NULL CHECK (at >= 0)
) STRICT;
CREATE INDEX voice_moderation_events_by_community ON voice_moderation_events(community_id, seq);
-- +goose Down
DROP INDEX voice_moderation_events_by_community;
DROP TABLE voice_moderation_events;
DROP TABLE voice_moderation;
