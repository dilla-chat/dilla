-- A timeout outlasts the membership (protocol/10 § Role delegation and human moderation API): it stood on the members
-- row, so leaving and joining again ended it. It stands on the community and the account now. A row may be about
-- somebody who left; the hourly sweep deletes the ended ones.
ALTER TABLE community_member_timeouts DROP CONSTRAINT community_member_timeouts_community_id_user_id_fkey;
ALTER TABLE community_member_timeouts
  ADD CONSTRAINT community_member_timeouts_community_id_fkey FOREIGN KEY (community_id) REFERENCES communities(id) ON DELETE CASCADE,
  ADD CONSTRAINT community_member_timeouts_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE;
