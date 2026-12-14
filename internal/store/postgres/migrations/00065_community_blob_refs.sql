-- +goose Up
-- The soundboard (docs/superpowers/specs/2026-12-13-server-assets-and-soundboard-design.md § 2): a
-- community's reference to a blob, as blob_refs is a channel's. kind is the asset kind (0 sound). One
-- reference per (community, blob). confirmed_at is NULL while the reference is pending; the sweeper drops
-- a pending one after blobs.pending_ttl. uploader_user and uploader_device carry no foreign key, so a
-- reference survives its uploader's account and device. The rows go with their community, and blobs
-- names the bytes with ON DELETE RESTRICT, as for blob_refs.
CREATE TABLE community_blob_refs (
  blob_id         BYTEA   NOT NULL CHECK (octet_length(blob_id) = 32)
                          REFERENCES blobs(blob_id) ON DELETE RESTRICT,
  community_id    BYTEA   NOT NULL CHECK (octet_length(community_id) = 16)
                          REFERENCES communities(id) ON DELETE CASCADE,
  kind            BIGINT  NOT NULL CHECK (kind BETWEEN 0 AND 255),
  uploader_user   BYTEA   NOT NULL CHECK (octet_length(uploader_user) = 16),
  uploader_device BYTEA   NOT NULL CHECK (octet_length(uploader_device) = 16),
  size            BIGINT  NOT NULL CHECK (size >= 0),
  created_at      BIGINT  NOT NULL,
  confirmed_at    BIGINT,
  PRIMARY KEY (community_id, blob_id)
);
CREATE INDEX community_blob_refs_by_kind ON community_blob_refs(community_id, kind, created_at, blob_id);
CREATE INDEX community_blob_refs_pending ON community_blob_refs(confirmed_at) WHERE confirmed_at IS NULL;

-- +goose Down
-- A blob only a community referenced keeps its row and file here; the sweeper of a binary from before
-- 00065 cannot know it is unreferenced, so it is marked now and collected after blobs.gc_grace.
UPDATE blobs SET unref_since = EXTRACT(EPOCH FROM now())::bigint
WHERE unref_since IS NULL
  AND blob_id IN (SELECT c.blob_id FROM community_blob_refs c)
  AND NOT EXISTS (SELECT 1 FROM blob_refs r WHERE r.blob_id = blobs.blob_id)
  AND NOT EXISTS (SELECT 1 FROM backups k WHERE k.blob_id = blobs.blob_id);
DROP TABLE community_blob_refs;
