-- The feed of signed file removals (protocol/10 § Removing files of a message), beside the one of message removals.
-- One message can lose its files one by one, so its sequence may stand in several rows.
CREATE TABLE moderation_file_removal_heads (
  group_id BYTEA NOT NULL CHECK (octet_length(group_id) = 16) REFERENCES mls_groups(group_id) ON DELETE CASCADE,
  revision BIGINT NOT NULL CHECK (revision >= 0),
  PRIMARY KEY (group_id)
);

CREATE TABLE moderation_file_removals (
  request_id BYTEA NOT NULL CHECK (octet_length(request_id) = 16),
  action_id BYTEA NOT NULL CHECK (octet_length(action_id) = 16),
  community_id BYTEA NOT NULL CHECK (octet_length(community_id) = 16) REFERENCES communities(id) ON DELETE CASCADE,
  group_id BYTEA NOT NULL CHECK (octet_length(group_id) = 16) REFERENCES mls_groups(group_id) ON DELETE CASCADE,
  target_seq BIGINT NOT NULL CHECK (target_seq > 0),
  revision BIGINT NOT NULL CHECK (revision > 0),
  proof BYTEA NOT NULL CHECK (octet_length(proof) BETWEEN 1 AND 446),
  signature BYTEA NOT NULL CHECK (octet_length(signature) = 64),
  accepted_at BIGINT NOT NULL CHECK (accepted_at > 0),
  PRIMARY KEY (request_id),
  UNIQUE (group_id, revision)
);
