-- +goose Up
-- Voice moderation (batch 4): a member's server mute and deafen, set by a moderator with mute_members at
-- community level. The row hangs off the community, not the membership, so leaving and rejoining the
-- community does not clear it; both flags false is no row. by_user is the moderator who set it last.
CREATE TABLE voice_moderation (
  community_id BYTEA    NOT NULL CHECK (octet_length(community_id) = 16)
                        REFERENCES communities(id) ON DELETE CASCADE,
  user_id      BYTEA    NOT NULL CHECK (octet_length(user_id) = 16)
                        REFERENCES users(id) ON DELETE CASCADE,
  muted        SMALLINT NOT NULL CHECK (muted IN (0, 1)),
  deafened     SMALLINT NOT NULL CHECK (deafened IN (0, 1)),
  by_user      BYTEA    NOT NULL CHECK (octet_length(by_user) = 16)
                        REFERENCES users(id) ON DELETE RESTRICT,
  updated      BIGINT   NOT NULL CHECK (updated >= 0),
  PRIMARY KEY (community_id, user_id)
);
-- Every voice moderation action (1 mute, 2 unmute, 3 deafen, 4 undeafen, 5 move, 6 disconnect): the
-- feed the Bot seals into moderation cases. seq orders the feed; channel_id is all zero for the
-- community-wide mute and deafen. Rows older than 30 days go as new ones are written. seq is an
-- identity column like audit_log.id, so a restore moves its sequence past the rows it copied
-- (resetIdentities in internal/store/dump.go reads only identity columns).
CREATE TABLE voice_moderation_events (
  seq           BIGINT   GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  event_id      BYTEA    NOT NULL UNIQUE CHECK (octet_length(event_id) = 16),
  community_id  BYTEA    NOT NULL CHECK (octet_length(community_id) = 16)
                         REFERENCES communities(id) ON DELETE CASCADE,
  actor         BYTEA    NOT NULL CHECK (octet_length(actor) = 16),
  target        BYTEA    NOT NULL CHECK (octet_length(target) = 16),
  action        SMALLINT NOT NULL CHECK (action BETWEEN 1 AND 6),
  channel_id    BYTEA    NOT NULL CHECK (octet_length(channel_id) = 16),
  to_channel_id BYTEA    CHECK (to_channel_id IS NULL OR octet_length(to_channel_id) = 16),
  at            BIGINT   NOT NULL CHECK (at >= 0)
);
CREATE INDEX voice_moderation_events_by_community ON voice_moderation_events(community_id, seq);
-- +goose Down
DROP INDEX voice_moderation_events_by_community;
DROP TABLE voice_moderation_events;
DROP TABLE voice_moderation;
