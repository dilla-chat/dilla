-- The feed of signed file removals (protocol/10 § Removing files of a message), beside the one of message removals.
-- One message can lose its files one by one, so its sequence may stand in several rows.
CREATE TABLE moderation_file_removal_heads (
  group_id BLOB NOT NULL CHECK (length(group_id) = 16) REFERENCES mls_groups(group_id) ON DELETE CASCADE,
  revision INTEGER NOT NULL CHECK (revision >= 0),
  PRIMARY KEY (group_id)
) STRICT;

CREATE TABLE moderation_file_removals (
  request_id BLOB NOT NULL CHECK (length(request_id) = 16),
  action_id BLOB NOT NULL CHECK (length(action_id) = 16),
  community_id BLOB NOT NULL CHECK (length(community_id) = 16) REFERENCES communities(id) ON DELETE CASCADE,
  group_id BLOB NOT NULL CHECK (length(group_id) = 16) REFERENCES mls_groups(group_id) ON DELETE CASCADE,
  target_seq INTEGER NOT NULL CHECK (target_seq > 0),
  revision INTEGER NOT NULL CHECK (revision > 0),
  proof BLOB NOT NULL CHECK (length(proof) BETWEEN 1 AND 446),
  signature BLOB NOT NULL CHECK (length(signature) = 64),
  accepted_at INTEGER NOT NULL CHECK (accepted_at > 0),
  PRIMARY KEY (request_id),
  UNIQUE (group_id, revision)
) STRICT;
