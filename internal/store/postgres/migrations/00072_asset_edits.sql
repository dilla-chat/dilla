-- +goose Up
-- Asset edits (protocol/04 § Asset edit, protocol/09 § Server assets): at most one per community asset
-- reference, a sound's new name and icon as sealed bytes the instance cannot read. rev counts the edits of
-- the reference: an edit is stored only over the rev it was made on. edited_at is unix milliseconds.
-- editor_user and editor_device carry no foreign key, so an edit survives its editor's account and device,
-- as a reference does its uploader's. An edit goes with its reference.
CREATE TABLE community_asset_edits (
  community_id  BYTEA  NOT NULL,
  blob_id       BYTEA  NOT NULL,
  rev           BIGINT NOT NULL CHECK (rev >= 1),
  editor_user   BYTEA  NOT NULL CHECK (octet_length(editor_user) = 16),
  editor_device BYTEA  NOT NULL CHECK (octet_length(editor_device) = 16),
  edited_at     BIGINT NOT NULL,
  sealed        BYTEA  NOT NULL CHECK (octet_length(sealed) BETWEEN 1 AND 512),
  PRIMARY KEY (community_id, blob_id),
  FOREIGN KEY (community_id, blob_id) REFERENCES community_blob_refs(community_id, blob_id) ON DELETE CASCADE
);

-- +goose Down
DROP TABLE community_asset_edits;
