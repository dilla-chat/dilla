-- +goose Up
-- ==== The author and the end of a report (schema 066_report_author.sql) ====
-- Reports: whom one is about and when it was closed (protocol/09 § Reports, § Admin).
--
-- reports.author_user is the user who wrote the reported message, NULL when the instance does not know: a
-- report is never shown to them. closed_at is unix SECONDS, as created is, NULL while the report is open: a
-- report goes 90 days after it. audit_log.about_user is the author of the message a report.* row is about: the
-- row outlives its report and must stay withheld. It is cleared when that account is deleted.
--
ALTER TABLE reports ADD COLUMN author_user BYTEA CHECK (author_user IS NULL OR octet_length(author_user) = 16);
ALTER TABLE reports ADD COLUMN closed_at BIGINT;
ALTER TABLE audit_log ADD COLUMN about_user BYTEA CHECK (about_user IS NULL OR octet_length(about_user) = 16);
-- GET /v1/reports: newest first; the author is in the index, so a withheld report costs no row read.
DROP INDEX reports_by_created;
CREATE INDEX reports_by_created ON reports(created, id, author_user);
-- The sweep: the reports whose time is over, and the notes about each of them.
CREATE INDEX reports_by_closed_at ON reports(closed_at) WHERE closed_at IS NOT NULL;
CREATE INDEX audit_log_by_report ON audit_log(target)
 WHERE action IN ('report.reopen', 'report.resolve', 'report.dismiss');
-- floor: a cast to bigint rounds, and would close a report up to half a second from now.
-- One open report of one reporter, message and result: a report whose answer was lost is sent again, and is the same
-- report. Until now each of them was a row. The first stays open and the others are dismissed, not deleted: an
-- envelope that did not verify may differ from the first one's. They go after their 90 days.
UPDATE reports SET status = 2, closed_at = floor(EXTRACT(EPOCH FROM now()))::bigint
 WHERE id IN (SELECT o.id FROM (
   SELECT id, row_number() OVER (PARTITION BY reporter, group_id, seq, verification_result ORDER BY created, id) AS nth
     FROM reports WHERE status = 0) AS o WHERE o.nth > 1);
CREATE UNIQUE INDEX reports_open_once ON reports(reporter, group_id, seq, verification_result) WHERE status = 0;
-- The author comes from the fingerprint row, else from the uploading device, else from a readable channel's row.
-- A report already closed has its 90 days from now on, so none goes at once.
UPDATE reports SET closed_at = floor(EXTRACT(EPOCH FROM now()))::bigint WHERE status <> 0;
UPDATE reports SET author_user = COALESCE(
  (SELECT f.uploader_user FROM message_fingerprints f
    WHERE f.group_id = reports.group_id AND f.seq = reports.seq AND f.uploader_user <> '\x00000000000000000000000000000000'::bytea),
  (SELECT d.user_id FROM mls_app_messages m JOIN devices d ON d.id = m.uploader_device
    WHERE m.group_id = reports.group_id AND m.seq = reports.seq),
  (SELECT r.sender FROM readable_messages r
    WHERE r.channel_id = reports.group_id AND r.seq = reports.seq));
-- No report has been deleted before this migration first runs, so every report.* row still has its report. After a
-- Down and a second Up that is not so: a row whose report the sweep has deleted stays about nobody, and its author
-- is shown it. The target is the report's id in lowercase hex.
UPDATE audit_log SET about_user = (
  SELECT r.author_user FROM reports r JOIN users u ON u.id = r.author_user
   WHERE encode(r.id, 'hex') = audit_log.target AND u.deleted_at IS NULL)
 WHERE action IN ('report.reopen', 'report.resolve', 'report.dismiss');

-- ==== The removal of files (schema 067_moderation_file_removals.sql) ====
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

-- ==== A timeout outlasts the membership (schema 068_member_timeouts_outlast.sql) ====
-- A timeout outlasts the membership (protocol/10 § Role delegation and human moderation API): it stood on the members
-- row, so leaving and joining again ended it. It stands on the community and the account now. A row may be about
-- somebody who left; the hourly sweep deletes the ended ones.
ALTER TABLE community_member_timeouts DROP CONSTRAINT community_member_timeouts_community_id_user_id_fkey;
ALTER TABLE community_member_timeouts
  ADD CONSTRAINT community_member_timeouts_community_id_fkey FOREIGN KEY (community_id) REFERENCES communities(id) ON DELETE CASCADE,
  ADD CONSTRAINT community_member_timeouts_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE;

-- +goose Down
-- ==== A timeout outlasts the membership ====
-- The older table cannot hold the timeout of somebody who left: those rows go.
DELETE FROM community_member_timeouts t
 WHERE NOT EXISTS (SELECT 1 FROM members m WHERE m.community_id = t.community_id AND m.user_id = t.user_id);
ALTER TABLE community_member_timeouts
  DROP CONSTRAINT community_member_timeouts_community_id_fkey,
  DROP CONSTRAINT community_member_timeouts_user_id_fkey,
  ADD CONSTRAINT community_member_timeouts_community_id_user_id_fkey
    FOREIGN KEY (community_id, user_id) REFERENCES members(community_id, user_id) ON DELETE CASCADE;
-- ==== The removal of files ====
DROP TABLE moderation_file_removals;
DROP TABLE moderation_file_removal_heads;
-- ==== The author and the end of a report ====
DROP INDEX reports_open_once;
DROP INDEX audit_log_by_report;
DROP INDEX reports_by_closed_at;
DROP INDEX reports_by_created;
ALTER TABLE audit_log DROP COLUMN about_user;
ALTER TABLE reports DROP COLUMN closed_at;
ALTER TABLE reports DROP COLUMN author_user;
CREATE INDEX reports_by_created ON reports(created, id);
