-- +goose NO TRANSACTION
-- +goose Up
-- ==== Wire 8: the assets group kind (schema 059_assets_group_kind.sql) ====
-- Nine tables reference mls_groups with ON DELETE CASCADE and the store runs with foreign_keys(ON), so
-- dropping mls_groups inside a transaction with the pragma on would delete their rows. The pragma is a
-- no-op inside a transaction, hence NO TRANSACTION: it is turned off first, on the write pool's one
-- connection, the rebuild runs in its own transaction, foreign_key_check must find nothing, and the
-- pragma comes back on after the COMMIT.
PRAGMA foreign_keys = OFF;
BEGIN;
-- Wire 8's assets group (docs/superpowers/specs/2026-12-13-server-assets-and-soundboard-design.md § 1):
-- mls_groups.kind admits 4, a community's one assets group. SQLite cannot alter a CHECK, so the table is
-- rebuilt by SQLite's twelve-step procedure (https://www.sqlite.org/lang_altertable.html#otheralter): every
-- column in its order, the rows copied, the old table dropped, the new one renamed, the index recreated.
CREATE TABLE mls_groups_next (
  group_id               BLOB    NOT NULL CHECK (length(group_id) = 16) PRIMARY KEY,
  -- Deviation B11: interfaces §4.3 names this column `binding_json TEXT NOT NULL`, but
  -- `dilla_binding` is not JSON. `core/dilla-core/src/mls/binding.rs:70-82` encodes a
  -- deterministic-CBOR 8-element array and `public_group_state` hands it over as a `bstr` wrapping
  -- that array (`core/dilla-core-wasi/src/exports.rs:249-263`, deviation A2-13). Raw CBOR is not
  -- valid UTF-8, so a STRICT TEXT column rejects it on SQLite and a Postgres TEXT column rejects
  -- it outright. The column keeps the bytes.
  binding                BLOB    NOT NULL,
  kind                   INTEGER NOT NULL CHECK (kind IN (0, 1, 2, 3, 4)),
  community_id           BLOB             CHECK (community_id IS NULL OR length(community_id) = 16),
  target_id              BLOB    NOT NULL CHECK (length(target_id) = 16),
  call_id                BLOB             CHECK (call_id IS NULL OR length(call_id) = 16),
  ciphersuite            INTEGER NOT NULL DEFAULT 1,
  epoch                  INTEGER NOT NULL DEFAULT 0,
  seq                    INTEGER NOT NULL DEFAULT 0,   -- high-water; next_seq = seq + 1
  group_info_blob        BLOB,
  tree_hash              BLOB,
  public_group_state     BLOB,
  external_sender_key_id BLOB    NOT NULL CHECK (length(external_sender_key_id) = 16),
  e2ee_version           INTEGER NOT NULL,
  media_version          INTEGER NOT NULL,
  policy_version         INTEGER NOT NULL,
  epoch_unknown          INTEGER NOT NULL DEFAULT 0 CHECK (epoch_unknown IN (0, 1)),
  heal_deadline          INTEGER,
  created                INTEGER NOT NULL,
  closed_at              INTEGER,
  -- Invariant 10's retention high-waters, one per stream of the group's one seq space: the
  -- highest seq of an application message (pruned_below) and of a handshake
  -- (handshakes_pruned_through) that any retention trigger has deleted, raised by the store in
  -- the same transaction as the DELETE. 0 means nothing of that stream was ever deleted. A
  -- catch-up from `from` has lost something exactly when `from` is at or below the mark, which
  -- makes E_PRUNED exact rather than a guess from the group's age (deviation B20).
  --
  -- They are columns and not recomputations because nothing can read a deleted row's seq back
  -- later: `MinCursor` is an aggregate over cursor rows that move, and the oldest surviving row of
  -- a stream says nothing about seqs below it, which may never have belonged to that stream.
  pruned_below              INTEGER NOT NULL DEFAULT 0,
  handshakes_pruned_through INTEGER NOT NULL DEFAULT 0
) STRICT;
INSERT INTO mls_groups_next (group_id, binding, kind, community_id, target_id, call_id, ciphersuite, epoch, seq, group_info_blob, tree_hash,
       public_group_state, external_sender_key_id, e2ee_version, media_version, policy_version, epoch_unknown,
       heal_deadline, created, closed_at, pruned_below, handshakes_pruned_through)
SELECT group_id, binding, kind, community_id, target_id, call_id, ciphersuite, epoch, seq, group_info_blob, tree_hash,
       public_group_state, external_sender_key_id, e2ee_version, media_version, policy_version, epoch_unknown,
       heal_deadline, created, closed_at, pruned_below, handshakes_pruned_through
  FROM mls_groups;
DROP TABLE mls_groups;
ALTER TABLE mls_groups_next RENAME TO mls_groups;
CREATE INDEX mls_groups_by_target ON mls_groups(target_id, kind);
PRAGMA foreign_key_check;
COMMIT;
PRAGMA foreign_keys = ON;

-- +goose Down
-- ==== Wire 8: back to kinds 0 to 3 ====
-- The assets groups go first, with their rows (the cascade runs while the pragma is still on); then the
-- same rebuild restores the old CHECK.
DELETE FROM mls_groups WHERE kind = 4;
PRAGMA foreign_keys = OFF;
BEGIN;
CREATE TABLE mls_groups_next (
  group_id               BLOB    NOT NULL CHECK (length(group_id) = 16) PRIMARY KEY,
  -- Deviation B11: interfaces §4.3 names this column `binding_json TEXT NOT NULL`, but
  -- `dilla_binding` is not JSON. `core/dilla-core/src/mls/binding.rs:70-82` encodes a
  -- deterministic-CBOR 8-element array and `public_group_state` hands it over as a `bstr` wrapping
  -- that array (`core/dilla-core-wasi/src/exports.rs:249-263`, deviation A2-13). Raw CBOR is not
  -- valid UTF-8, so a STRICT TEXT column rejects it on SQLite and a Postgres TEXT column rejects
  -- it outright. The column keeps the bytes.
  binding                BLOB    NOT NULL,
  kind                   INTEGER NOT NULL CHECK (kind IN (0, 1, 2, 3)),
  community_id           BLOB             CHECK (community_id IS NULL OR length(community_id) = 16),
  target_id              BLOB    NOT NULL CHECK (length(target_id) = 16),
  call_id                BLOB             CHECK (call_id IS NULL OR length(call_id) = 16),
  ciphersuite            INTEGER NOT NULL DEFAULT 1,
  epoch                  INTEGER NOT NULL DEFAULT 0,
  seq                    INTEGER NOT NULL DEFAULT 0,   -- high-water; next_seq = seq + 1
  group_info_blob        BLOB,
  tree_hash              BLOB,
  public_group_state     BLOB,
  external_sender_key_id BLOB    NOT NULL CHECK (length(external_sender_key_id) = 16),
  e2ee_version           INTEGER NOT NULL,
  media_version          INTEGER NOT NULL,
  policy_version         INTEGER NOT NULL,
  epoch_unknown          INTEGER NOT NULL DEFAULT 0 CHECK (epoch_unknown IN (0, 1)),
  heal_deadline          INTEGER,
  created                INTEGER NOT NULL,
  closed_at              INTEGER,
  -- Invariant 10's retention high-waters, one per stream of the group's one seq space: the
  -- highest seq of an application message (pruned_below) and of a handshake
  -- (handshakes_pruned_through) that any retention trigger has deleted, raised by the store in
  -- the same transaction as the DELETE. 0 means nothing of that stream was ever deleted. A
  -- catch-up from `from` has lost something exactly when `from` is at or below the mark, which
  -- makes E_PRUNED exact rather than a guess from the group's age (deviation B20).
  --
  -- They are columns and not recomputations because nothing can read a deleted row's seq back
  -- later: `MinCursor` is an aggregate over cursor rows that move, and the oldest surviving row of
  -- a stream says nothing about seqs below it, which may never have belonged to that stream.
  pruned_below              INTEGER NOT NULL DEFAULT 0,
  handshakes_pruned_through INTEGER NOT NULL DEFAULT 0
) STRICT;
INSERT INTO mls_groups_next (group_id, binding, kind, community_id, target_id, call_id, ciphersuite, epoch, seq, group_info_blob, tree_hash,
       public_group_state, external_sender_key_id, e2ee_version, media_version, policy_version, epoch_unknown,
       heal_deadline, created, closed_at, pruned_below, handshakes_pruned_through)
SELECT group_id, binding, kind, community_id, target_id, call_id, ciphersuite, epoch, seq, group_info_blob, tree_hash,
       public_group_state, external_sender_key_id, e2ee_version, media_version, policy_version, epoch_unknown,
       heal_deadline, created, closed_at, pruned_below, handshakes_pruned_through
  FROM mls_groups;
DROP TABLE mls_groups;
ALTER TABLE mls_groups_next RENAME TO mls_groups;
CREATE INDEX mls_groups_by_target ON mls_groups(target_id, kind);
PRAGMA foreign_key_check;
COMMIT;
PRAGMA foreign_keys = ON;
