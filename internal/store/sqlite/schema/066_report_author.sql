-- Reports: whom one is about and when it was closed (protocol/09 § Reports, § Admin).
--
-- reports.author_user is the user who wrote the reported message, NULL when the instance does not know: a
-- report is never shown to them. closed_at is unix SECONDS, as created is, NULL while the report is open: a
-- report goes 90 days after it. audit_log.about_user is the author of the message a report.* row is about: the
-- row outlives its report and must stay withheld. It is cleared when that account is deleted.
--
-- The table is rebuilt so that the envelope is its last column. SQLite reads a row front to back, so a column
-- after an envelope of up to 200 KB costs reading it, and the time of a list would tell an admin how many reports
-- are withheld from them.
CREATE TABLE reports_next (
  id                  BLOB    NOT NULL PRIMARY KEY CHECK (length(id) = 16),
  reporter            BLOB    NOT NULL CHECK (length(reporter) = 16),
  author_user         BLOB    CHECK (author_user IS NULL OR length(author_user) = 16),
  group_id            BLOB    NOT NULL CHECK (length(group_id) = 16),
  seq                 INTEGER NOT NULL,
  k_f                 BLOB    NOT NULL CHECK (length(k_f) = 32),
  franking_key_id     BLOB    NOT NULL CHECK (length(franking_key_id) = 16),
  verification_result TEXT    NOT NULL,
  status              INTEGER NOT NULL,
  created             INTEGER NOT NULL,
  closed_at           INTEGER,
  revealed_envelope   BLOB    NOT NULL
) STRICT;
INSERT INTO reports_next (id, reporter, group_id, seq, k_f, franking_key_id, verification_result, status, created,
                          closed_at, revealed_envelope)
SELECT id, reporter, group_id, seq, k_f, franking_key_id, verification_result, status, created,
       CASE WHEN status <> 0 THEN unixepoch() END, revealed_envelope
  FROM reports;
DROP TABLE reports;
ALTER TABLE reports_next RENAME TO reports;
ALTER TABLE audit_log ADD COLUMN about_user BLOB CHECK (about_user IS NULL OR length(about_user) = 16);
-- GET /v1/reports: newest first; the author is in the index, so a withheld report costs no row read.
CREATE INDEX reports_by_created ON reports(created, id, author_user);
-- The sweep: the reports whose time is over, and the notes about each of them.
CREATE INDEX reports_by_closed_at ON reports(closed_at) WHERE closed_at IS NOT NULL;
CREATE INDEX audit_log_by_report ON audit_log(target)
 WHERE action IN ('report.reopen', 'report.resolve', 'report.dismiss');
-- One open report of one reporter, message and result: a report whose answer was lost is sent again, and is the same
-- report. Until now each of them was a row. The first stays open and the others are dismissed, not deleted: an
-- envelope that did not verify may differ from the first one's. They go after their 90 days.
UPDATE reports SET status = 2, closed_at = unixepoch()
 WHERE id IN (SELECT o.id FROM (
   SELECT id, row_number() OVER (PARTITION BY reporter, group_id, seq, verification_result ORDER BY created, id) AS nth
     FROM reports WHERE status = 0) AS o WHERE o.nth > 1);
CREATE UNIQUE INDEX reports_open_once ON reports(reporter, group_id, seq, verification_result) WHERE status = 0;
-- The author comes from the fingerprint row, else from the uploading device, else from a readable channel's row.
-- A report already closed has its 90 days from now on, so none goes at once.
UPDATE reports SET author_user = COALESCE(
  (SELECT f.uploader_user FROM message_fingerprints f
    WHERE f.group_id = reports.group_id AND f.seq = reports.seq AND f.uploader_user <> x'00000000000000000000000000000000'),
  (SELECT d.user_id FROM mls_app_messages m JOIN devices d ON d.id = m.uploader_device
    WHERE m.group_id = reports.group_id AND m.seq = reports.seq),
  (SELECT r.sender FROM readable_messages r
    WHERE r.channel_id = reports.group_id AND r.seq = reports.seq));
-- No report has been deleted before this migration first runs, so every report.* row still has its report. After a
-- Down and a second Up that is not so: a row whose report the sweep has deleted stays about nobody, and its author
-- is shown it. The target is the report's id in lowercase hex.
UPDATE audit_log SET about_user = (
  SELECT r.author_user FROM reports r JOIN users u ON u.id = r.author_user
   WHERE lower(hex(r.id)) = audit_log.target AND u.deleted_at IS NULL)
 WHERE action IN ('report.reopen', 'report.resolve', 'report.dismiss');
