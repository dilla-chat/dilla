-- A timeout outlasts the membership (protocol/10 § Role delegation and human moderation API): it stood on the members
-- row, so leaving and joining again ended it. It stands on the community and the account now. A row may be about
-- somebody who left; the hourly sweep deletes the ended ones.
CREATE TABLE community_member_timeouts_next (
  community_id BLOB NOT NULL CHECK (length(community_id) = 16),
  user_id BLOB NOT NULL CHECK (length(user_id) = 16),
  by_user BLOB NOT NULL CHECK (length(by_user) = 16),
  created INTEGER NOT NULL CHECK (created >= 0),
  expires INTEGER NOT NULL CHECK (expires > created),
  PRIMARY KEY (community_id, user_id),
  FOREIGN KEY (community_id) REFERENCES communities(id) ON DELETE CASCADE,
  FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE,
  FOREIGN KEY (by_user) REFERENCES users(id) ON DELETE RESTRICT
) STRICT;
INSERT INTO community_member_timeouts_next (community_id, user_id, by_user, created, expires)
SELECT community_id, user_id, by_user, created, expires FROM community_member_timeouts;
DROP TABLE community_member_timeouts;
ALTER TABLE community_member_timeouts_next RENAME TO community_member_timeouts;
