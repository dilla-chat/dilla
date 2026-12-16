-- +goose Up
-- Profile pictures (docs/superpowers/specs/2026-12-15-avatars-and-server-icons-design.md § Server side): a
-- user's reference to the blob that holds their sealed picture, as community_blob_refs is a community's. One
-- reference per (user, blob); at most two live per user (the current picture and the one replacing it), which
-- the route counts under the user's avatar lock. confirmed_at is NULL while the reference is pending; the
-- sweeper drops a pending one after blobs.pending_ttl, and every reference of a deleted or disabled account.
-- user_id carries no foreign key, so the sweeper, not a cascade, removes the rows and marks their blobs
-- unreferenced; blobs names the bytes with ON DELETE RESTRICT, as for blob_refs.
CREATE TABLE user_avatar_refs (
  blob_id         BYTEA   NOT NULL CHECK (octet_length(blob_id) = 32)
                          REFERENCES blobs(blob_id) ON DELETE RESTRICT,
  user_id         BYTEA   NOT NULL CHECK (octet_length(user_id) = 16),
  uploader_device BYTEA   NOT NULL CHECK (octet_length(uploader_device) = 16),
  size            BIGINT  NOT NULL CHECK (size >= 0),
  created_at      BIGINT  NOT NULL,
  confirmed_at    BIGINT,
  PRIMARY KEY (user_id, blob_id)
);
CREATE INDEX user_avatar_refs_pending ON user_avatar_refs(confirmed_at) WHERE confirmed_at IS NULL;
CREATE INDEX user_avatar_refs_by_blob ON user_avatar_refs(blob_id);
-- The read rule's DM arm (UsersShareCommunityOrDM) asks whether the owner has posted in a DM: a class-0
-- (or legacy, class NULL) fingerprint of the channel naming the owner as uploader.
CREATE INDEX message_fingerprints_owner_posts ON message_fingerprints(channel_id, uploader_user) WHERE class = 0 OR class IS NULL;

-- +goose Down
-- A blob only a user's picture referenced keeps its row and file here; the sweeper of a binary from before
-- 00069 cannot know it is unreferenced, so it is marked now and collected after blobs.gc_grace.
UPDATE blobs SET unref_since = EXTRACT(EPOCH FROM now())::bigint
WHERE unref_since IS NULL
  AND blob_id IN (SELECT a.blob_id FROM user_avatar_refs a)
  AND NOT EXISTS (SELECT 1 FROM blob_refs r WHERE r.blob_id = blobs.blob_id)
  AND NOT EXISTS (SELECT 1 FROM community_blob_refs c WHERE c.blob_id = blobs.blob_id)
  AND NOT EXISTS (SELECT 1 FROM backups k WHERE k.blob_id = blobs.blob_id);
DROP INDEX message_fingerprints_owner_posts;
DROP TABLE user_avatar_refs;
