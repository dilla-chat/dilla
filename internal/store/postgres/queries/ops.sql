-- name: PutReport :execrows
-- No row when the reporter has an open report of the same message and result (reports_open_once).
INSERT INTO reports (id, reporter, author_user, group_id, seq, k_f, franking_key_id, verification_result, status, created, revealed_envelope)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
ON CONFLICT (reporter, group_id, seq, verification_result) WHERE status = 0 DO NOTHING;

-- name: GetOpenReport :one
-- The open report a new one with the same reporter, message and result is folded into.
SELECT id FROM reports
 WHERE reporter = sqlc.arg(reporter) AND group_id = sqlc.arg(group_id) AND seq = sqlc.arg(seq)
   AND verification_result = sqlc.arg(verification_result) AND status = 0;

-- name: GetReport :one
-- One report, unless the reader wrote the reported message: then there is none, as for an unknown id.
SELECT id, reporter, author_user, group_id, seq, k_f, franking_key_id, verification_result, status, created, closed_at, revealed_envelope
  FROM reports
 WHERE id = sqlc.arg(id) AND (author_user IS NULL OR author_user <> sqlc.arg(reader));

-- name: ListReportSizes :many
-- The size of each envelope on the page ListReports would answer, in its order: the page is cut at its byte
-- budget before an envelope is read.
SELECT CAST(octet_length(r.revealed_envelope) AS BIGINT) AS size FROM reports r
 WHERE (r.author_user IS NULL OR r.author_user <> sqlc.arg(reader))
   AND (r.created < sqlc.arg(before_created) OR (r.created = sqlc.arg(before_created) AND r.id < sqlc.arg(before_id)))
 ORDER BY r.created DESC, r.id DESC LIMIT sqlc.arg(max_rows)::bigint;

-- name: ListReports :many
-- GET /v1/reports: the queue without the reports about the reader's own messages, newest first, ties broken by
-- id. A name is '' when there is none: a deleted account, an unknown author, a DM, a deleted channel or
-- community. group_id is an MLS group's, whose target is the channel, or a readable channel's own.
SELECT r.id, r.reporter, r.group_id, r.seq, r.revealed_envelope, r.verification_result, r.status, r.created,
       CAST(COALESCE(NULLIF(ru.display, ''), ru.username, '') AS TEXT) AS reporter_name,
       CAST(COALESCE(NULLIF(au.display, ''), au.username, '') AS TEXT) AS author_name,
       CAST(COALESCE(c.id, ''::bytea) AS BYTEA) AS channel,
       CAST(CASE WHEN cm.id IS NULL THEN '' ELSE c.name END AS TEXT) AS channel_name,
       CAST(COALESCE(cm.name, '') AS TEXT) AS community_name
  FROM reports r
  LEFT JOIN users ru ON ru.id = r.reporter AND ru.deleted_at IS NULL
  LEFT JOIN users au ON au.id = r.author_user AND au.deleted_at IS NULL
  LEFT JOIN mls_groups g ON g.group_id = r.group_id
  LEFT JOIN channels c ON c.id = COALESCE(g.target_id, r.group_id)
  LEFT JOIN communities cm ON cm.id = c.community_id AND cm.deleted_at IS NULL AND c.deleted_at IS NULL
 WHERE (r.author_user IS NULL OR r.author_user <> sqlc.arg(reader))
   AND (r.created < sqlc.arg(before_created) OR (r.created = sqlc.arg(before_created) AND r.id < sqlc.arg(before_id)))
 ORDER BY r.created DESC, r.id DESC LIMIT sqlc.arg(max_rows)::bigint;

-- name: UpdateReportStatus :execrows
-- Moves a report the reader is shown from the status seen, and none that has another by now. closing is the time of a closing status and NULL
-- for the open one: the first closing keeps its time, and opening clears it.
UPDATE reports SET status = sqlc.arg(status),
                   closed_at = CASE WHEN CAST(sqlc.narg(closing) AS BIGINT) IS NULL THEN NULL
                                    ELSE COALESCE(closed_at, CAST(sqlc.narg(closing) AS BIGINT)) END
 WHERE id = sqlc.arg(id) AND status = sqlc.arg(seen) AND (author_user IS NULL OR author_user <> sqlc.arg(reader));

-- name: ListReportsClosedBefore :many
-- The sweep's next reports: at most max_rows of those closed at or before the given time, the oldest closing first,
-- with whom each is about. It reads outside a transaction; DeleteReportClosedBefore asks the time again.
SELECT id, author_user FROM reports WHERE closed_at <= sqlc.arg(closed_at) ORDER BY closed_at LIMIT sqlc.arg(max_rows)::bigint;

-- name: DeleteReportClosedBefore :execrows
-- One report of the sweep, envelope and key included, if it is still closed at or before the given time: one that was
-- opened again meanwhile stays.
DELETE FROM reports WHERE id = sqlc.arg(id) AND closed_at <= sqlc.arg(closed_at);

-- name: EmptyReportNotes :exec
-- The notes about a deleted report go with it: free text about a private message. Who, when and what stay.
UPDATE audit_log SET detail = ''
 WHERE target = sqlc.arg(target) AND action IN ('report.reopen', 'report.resolve', 'report.dismiss');

-- name: InsertAudit :exec
INSERT INTO audit_log (actor, action, target, detail, at, about_user) VALUES ($1, $2, $3, $4, $5, $6);

-- name: ClearAuditAbout :exec
-- A deleted account has nobody left to withhold a row from.
UPDATE audit_log SET about_user = NULL WHERE about_user = sqlc.arg(about_user);

-- name: ListAudit :many
-- The audit log without the rows about the reader's own messages; the zero id reads all of it.
SELECT id, actor, action, target, detail, at FROM audit_log
 WHERE at >= sqlc.arg(at) AND (about_user IS NULL OR about_user <> sqlc.arg(reader))
 ORDER BY id DESC LIMIT sqlc.arg(max_rows)::bigint;
