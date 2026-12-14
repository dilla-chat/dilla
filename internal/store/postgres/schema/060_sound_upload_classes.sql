-- Wire 8's sound plays, stops and asset messages (docs/superpowers/specs/2026-12-13-server-assets-and-soundboard-design.md
-- § 5, protocol/02 § Upload class): an application message's upload class admits 3 (a sound play), 4 (a
-- sound stop) and 5 (an asset message), beside 0, 1, 2 and the legacy NULL. message_fingerprints is
-- unaffected: only text groups write fingerprints, and they never take a class above 2. Postgres swaps
-- the CHECK in place; the new one is validated by one scan, and no row is rewritten.
ALTER TABLE mls_app_messages DROP CONSTRAINT mls_app_messages_class_check;
ALTER TABLE mls_app_messages ADD CONSTRAINT mls_app_messages_class_check CHECK (class IS NULL OR class IN (0, 1, 2, 3, 4, 5));
