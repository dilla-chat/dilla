-- +goose Up
-- ==== Wire 10: upload class 6 (schema 064_call_state_class.sql) ====
-- Wire 10's call-state messages (share quality badge Task 1b, protocol/02 § Upload class): an
-- application message's upload class admits 6 (a call state, in a call group), beside 0 to 5 and
-- the legacy NULL. message_fingerprints is unaffected: only text groups write fingerprints. Postgres
-- swaps the CHECK in place, as 00067 did.
ALTER TABLE mls_app_messages DROP CONSTRAINT mls_app_messages_class_check;
ALTER TABLE mls_app_messages ADD CONSTRAINT mls_app_messages_class_check CHECK (class IS NULL OR class IN (0, 1, 2, 3, 4, 5, 6));

-- +goose Down
-- ==== Wire 10: back to classes 0 to 5 ====
-- A 00070 binary knows no class above 5: the call states go first, then the old CHECK.
DELETE FROM mls_app_messages WHERE class = 6;
ALTER TABLE mls_app_messages DROP CONSTRAINT mls_app_messages_class_check;
ALTER TABLE mls_app_messages ADD CONSTRAINT mls_app_messages_class_check CHECK (class IS NULL OR class IN (0, 1, 2, 3, 4, 5));
