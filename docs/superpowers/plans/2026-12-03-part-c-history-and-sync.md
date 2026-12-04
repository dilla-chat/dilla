# Part C: History for New Members and Devices, and Account Sync Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** These four features ship as four waves, and each wave is a release of its own:
- your personal settings follow you to every device;
- a new device restores your past from an encrypted archive;
- a newcomer to a channel receives its recent history, checked against the server's fingerprints and labelled
  "shared by <name>".
The server never reads content, and nobody can forge another person's words.

**Architecture:**
- **Keys.** Every desktop device keeps `K_backup` (the key derived from the recovery key) in its encrypted store.
  It is kept after signup or a recovery-key sign-in. A device that was enrolled before this ships asks for the
  recovery key once.
- **Account record and archive.**
  - Both are new backup kinds under `K_backup`, stored with compare-and-swap.
  - The record has one section each for settings, read markers, blocks and verifications.
  - The archive is made of chunks and one manifest.
  - Every section, chunk and manifest is signed by the writing device's own key (DSK). A reader checks that
    signature against the account's signed device list.
- **New-member history.**
  - When a person gains a channel, each of their devices that joins raises a history request on the server.
  - A device of a member who holds the new `share_history` permission claims the request. It builds a bundle from
    its local store, seals it in the attachment format and uploads it as a channel blob that expires.
  - It then sends a new history envelope (type 7, upload class 2) into the channel's MLS group.
  - The joiner checks every entry against the server's fingerprint row `(seq, epoch, uploader_device, C, T, recv_ts)`.
    These rows are now kept after the ciphertext expires. The joiner imports the entries with their provenance.
- **Wire.** Wave 4 moves the wire from 6 to 7. An alpha.12 or older core refuses a class-2 messages row as a shape
  error for the whole page.

**Tech Stack:**
- Go: dillad `internal/api`, `internal/ds` and `internal/store` (SQLite and Postgres, goose), plus `internal/gateway`
  and `internal/config`.
- Rust 2024: `dilla-core` (rusqlite, aes-gcm, ed25519-dalek), `dilla-client`, the GPUI desktop (`dilla-desktop`) and
  `dilla-bot-core`.
- The deterministic CBOR wire, and Markdown docs.

**Spec:** `docs/superpowers/specs/2026-12-02-history-and-account-sync-design.md` (approved by Jonas on 2026-12-02,
with security decisions 8–11 and the controller's calls). It is binding.

## Global Constraints

### Waves, branches and releases

| Wave | Branch | Release | What a person gets |
|---|---|---|---|
| 1 (**the first PR**) | `feat/part-c-1-prereqs` | `v0.1.0-gpui10` / desktop `0.2.0-alpha.10` | nothing visible. Devices keep `K_backup`, the server stores backup kinds 2–7, and fingerprints outlive the ciphertext. |
| 2 | `feat/part-c-2-sync` | `gpui11` / `alpha.11` | settings, read markers, blocks and verifications follow you |
| 3 | `feat/part-c-3-archive` | `gpui12` / `alpha.12` | a new device restores your history |
| 4 | `feat/part-c-4-history` | `gpui13` / `alpha.13` (wire 7) | newcomers see a channel's history |

- One PR per wave, against `main`. A wave starts only after the previous wave is merged and released and Homelab has
  been told to upgrade CT 144.
- Each wave's last task is the controller's: docs, release notes, whole-branch review, `ci:local`, push.

### Models (Jonas 2026-10-14; spec "opus builds and opus reviews every task")

- Every task that touches E2EE, keys, the protocol, authz or the server is **built and reviewed by opus**.
- Desktop UI tasks are built and reviewed by **sonnet**. Strings tasks are built by **haiku** and reviewed by sonnet.
- Docs are written by **haiku**, and an **opus** whole-branch review closes each wave.

### Security and privacy

- **Never log** E2EE content, envelopes, bodies, names, keys (`K_backup`, `k_f`, DSK, bundle keys), recovery keys,
  setting values, block-list entries or read positions.
- Server logs carry ids, counts and outcome codes only.
- **Fail closed** wherever something does not check out. The cases:
  - a signature, a device-list check or a floor;
  - a fingerprint;
  - a size cap;
  - the claimant's identity;
  - an opt-in.
  In each case the item is refused and nothing is shown. It is never imported or shown partly.
- Secrets live in `Zeroizing` and never derive `Debug`. A hand-written `Debug` names only fields (as
  `IdentityRecord`'s does).
- **Forward secrecy:** epoch secrets are never exported, and no MLS state is archived or bundled.

### Tests

- **Flakes are bugs.** No sleeps, no raised timeouts and no retries in tests. Wait on events, or drive the clock and
  the debounce timers through the existing `clock`/test seams.
- **Every task has a test that fails without its change.** Run it and see it fail before implementing.
- Real-server Rust tests need the batch-4 setup, once per session, from the repo root:
  ```sh
  cargo build -p dilla-core-wasi --target wasm32-wasip1 --release --locked
  go build -o target/dilla-testhost ./cmd/dilla-testhost
  go build -tags dilla_testhost -o target/dillabot ./cmd/dillabot
  cargo build -p dilla-bot-core --release --locked
  export DILLA_TESTHOST="$PWD/target/dilla-testhost" DILLA_CORE_WASI="$PWD/target/wasm32-wasip1/release/dilla_core_wasi.wasm"
  ```
  Rebuild the test host after any server task lands.
- Store tests run on both engines: Postgres when `DILLA_TEST_PG` is set, as CI does.

### Build environment and formatting

- `CARGO_TARGET_DIR=$PWD/target CC=clang CXX=clang++ CARGO_BUILD_JOBS=4`.
- One cargo command at a time. After each build or test run, delete `target/debug/incremental`. Never `cargo clean`.
- Format only your own files: `rustfmt --edition 2024 <files>` and `gofmt -w <files>`.
- Plain, separate git commands, because the worktree guard refuses chained ones.
- `git commit -s` with the session's trailers. Commit style is `area: sentence`. No push before the wave's last task.
- `npm run ci:local -- --changed` is green before each push.

### Store schemas

- **Server:** one goose migration per wave that needs one, per dialect, each with an up and a down:
  - `00060_history_prereqs.sql` (wave 1);
  - `00061_archive_quota.sql` (wave 3, only if T14 needs a column);
  - `00062_history_requests.sql` (wave 4).
- Each server migration has a schema file `053_…`/`054_…`/`055_…` per dialect, a migration test, and entries in
  `internal/store/schema_test.go`, `dump.go` and `contract_test.go`, as batch 4's T4 did.
- **Core:** additive only. The core stays at app schema 13, so a rollback one release still opens the store. New
  tables and columns are created in `migrate_conn` (`core/dilla-core/src/client/schema.rs:586`), each with a one-time
  seed under an `app_meta` key, following the precedent of `seed_thread_read`.

### Strings

- Every new visible string goes through `clients/desktop/dilla-desktop/src/strings.rs`.
- Each wave's strings task adds every key the wave lists, in one commit. A builder who needs a key the list lacks stops
  and reports it.
- Sentence case and curly apostrophes.

### Compatibility rulings

- **`GET /v1/backups` keeps its shape.** It lists kinds 0 and 1 only, because alpha.9's `account/backups.rs` decodes it
  strictly. Kinds 2 and up are listed by the new `GET /v1/backups/index`.
- **`K_backup` is not added to `IdentityRecord`.** A 14-element record would be "malformed" to an older client, which
  would then lose the account. It goes in its own `app_meta` key, `k_backup`, which an older client ignores.
- **Wire 7 (wave 4):** an alpha.12 core refuses class 2 in a messages row (`core/dilla-core/src/client/wire.rs:490`).
  A refused row breaks the whole page, so the group stops syncing.
  - Wave 4 therefore advertises `[7]`. Wire-6 sessions get `E_UPGRADE_REQUIRED`, and the desktop shows "Update dilla to
    continue", as 07 § Negotiation already does.
  - The managed Bot ships in the same release and offers 7.
  - Migration 00062 admits wire 7 for sessions. Its down maps 7 to 6.
- **Gateway ops:** 13 `account_changed` and 22 `history_wanted` are new. Alpha clients accept an unknown op with any
  payload (`gateway/frames.rs:328`).
- **`share_history` is bit 26.**
  - Older desktops mask it out (`features/roles.rs:298`).
  - An older admin client that saves a role drops the bit. The release notes say so.
  - `permbits.All` becomes `1<<27 - 1`.

---

## Review Focus

1. **History reaches a device that should not get it.** None of these may receive a bundle:
   - a device of the joiner that is not in the joiner's signed device list;
   - a joiner in a pending or changed-key trust state;
   - a joiner without `read_history`;
   - a managed Bot;
   - in a DM, a member while any current member has not opted in, or after a member withdrew.
   Tests:
   - T25 `a_device_missing_from_the_signed_list_gets_nothing`;
   - T25 `a_changed_key_joiner_gets_nothing`;
   - T25 `a_withdrawn_opt_in_stops_an_unsent_share`;
   - T20 `TestABotJoinRaisesNoRequest`;
   - T20 `TestAJoinerWithoutReadHistoryRaisesNoRequest`.
2. **A forged, re-attributed or re-dated shared message gets in.** Each of these entries is dropped:
   - an entry whose `C` differs from the fingerprint row;
   - an entry whose sender device, epoch or `recv_ts` differs from the row;
   - an envelope naming another device or request;
   - an envelope sent by anyone but the server-assigned claimant.
   Tests:
   - T24 `an_altered_body_is_dropped`;
   - T24 `a_reattributed_entry_is_dropped`;
   - T24 `a_redated_entry_is_dropped`;
   - T26 `an_envelope_from_a_non_claimant_is_ignored`.
3. **A rollback or a removed device rewrites your synced state.** All of these are refused:
   - an older copy of a section (version or clock below the floor);
   - a section or manifest signed by a revoked device;
   - a "verified" for a key other than the one pinned now;
   - a "verified" written after the key changed.
   A key change un-verifies everywhere. Tests:
   - T5 `an_older_section_is_refused_by_the_floor`;
   - T5 `a_revoked_writer_is_refused`;
   - T6 `verified_never_crosses_a_key_change`;
   - T12 `a_manifest_by_a_revoked_device_is_refused`.
4. **History envelopes and gaps disturb the people already there.** On an existing member's device, a type-7 or
   type-8 envelope:
   - never shows;
   - never counts unread or mentions;
   - never notifies;
   - never reaches search.
   A shared or restored row never upgrades a live row's trust: live wins, then archive, then shared. Tests:
   - T22 `a_history_envelope_is_invisible_to_old_members`;
   - T24 `a_live_row_beats_a_shared_copy_of_the_same_seq`;
   - T13 `restoring_never_upgrades_shared_to_live`.
5. **Sync reveals activity timing, or loses a concurrent change.**
   - Uploads happen only on the fixed tick, padded to a size bucket.
   - Two devices that write at once both keep their changes after the 409, merge and retry.
   Tests:
   - T7 `uploads_happen_only_on_the_tick_and_are_bucketed`;
   - T7 `two_devices_writing_at_once_both_keep_their_change`.

---

# Wave 1: Prerequisites (the first PR)

| Task | Builder | Review | Runs beside |
|---|---|---|---|
| T1 Server: backup kinds 2–7, compare-and-swap, index route, op 13 | opus | opus | T3 |
| T2 Server: fingerprint rows kept past the ciphertext | opus | opus | after T1 (shared migration) |
| T3 Core: `K_backup` kept on desktop devices | opus | opus | T1 |
| T4 Docs, notes, review, ci:local, push | controller | opus review | — |

### Task 1: Server: backup kinds 2–7 with compare-and-swap, the index route, and op 13

**Files:**
- Create:
  - `internal/store/{sqlite,postgres}/migrations/00060_history_prereqs.sql` (this task writes the backups part; T2
    appends its own);
  - `internal/store/{sqlite,postgres}/schema/053_history_prereqs.sql`;
  - `internal/store/history_prereqs_migration_test.go`.
- Modify:
  - `internal/api/backups.go`:
    - `backupPath` 38-51;
    - `backupObject` 53-76;
    - `PutBackup`;
    - `GetBackup`;
    - `ListBackups`, which is unchanged in output;
    - `DeleteBackup`.
  - `internal/store/store.go` (the backups methods);
  - `internal/store/rows.go` (`BackupRow` gains `Version uint64`);
  - `internal/store/sqlite/repo.go` and `internal/store/postgres/repo.go`;
  - `internal/gateway/frame.go` (`OpAccountChanged Op = 13`);
  - `internal/gateway/gateway.go:1042` (its name);
  - `internal/dillad/routes.go`;
  - `protocol/09-http-api.md` § Backups;
  - `protocol/06-backup-archive.md` § Header ("At the instance");
  - `protocol/02-delivery-service.md` § Control (op 13).
- Test: `internal/api/backups_test.go`, `internal/store/backups_test.go`.

**Interfaces:**
- Kinds:
  - `0` root;
  - `1` state;
  - `2` archive chunk (device-scoped, `chunk_seq` > 0);
  - `3` archive manifest;
  - `4` settings section;
  - `5` read-marker section;
  - `6` blocks section;
  - `7` verifications section.
  Kinds 3–7 are user-scoped, with the all-zero device and `chunk_seq` 0.
- Body caps per kind:
  - 2: 4 MiB + 1 KiB;
  - 3: 1 MiB + 64;
  - 4–7: 256 KiB + 64 each.
  The object shape is unchanged: `[1, nonce(12), ciphertext ≥ 16]`.
- **Compare-and-swap for kinds 3–7:**
  - A `PUT` needs `If-Match: "<version>"`, or `If-None-Match: *` for the first write.
  - A missing header is `428 E_INVALID_REQUEST`.
  - A mismatch is `409 E_BACKUP_CONFLICT` with the detail `[current_version(uint)]`. This is a new code in
    `internal/server` and in `02` § Errors.
  - On success: `201|200 [blob_id, size, version]`, where `version` is the stored version plus 1.
  - The replaced bytes are deleted at once, under the same rules as kind 1. The `LockUserForDeviceRegistration`
    serialisation now applies to kinds 1–7.
- **Kind 2:** insert-only per `(user, session device, chunk_seq)`. The same bytes again are `200`, and different bytes
  are `409 E_INVALID_REQUEST`. `GET /v1/backups/2/{chunk_seq}?device=<32 hex>` reads any device of the same user.
- `GET /v1/backups/{kind}/{chunk_seq}`:
  - kinds 0–1: `[object, created]`, unchanged;
  - kinds 2–7: `[object, created, version]`.
- `GET /v1/backups/index` (socket, E or P) answers `[[kind, device_id(bstr16), chunk_seq, size, created, version]]` for
  kinds 2–7, ordered by kind, then device, then seq.
- `DELETE /v1/backups/2/{chunk_seq}?device=` (E, same user) answers `204` and frees the bytes as a replacement does.
  Any other kind stays `501`.
- Metering:
  - Kinds 4–7 spend `StateMeter` (per device, 64 MiB a day).
  - Kinds 2–3 spend the user's `UploadMeter`, as the root does.
  - Every kind counts toward `blobs.quota_bytes_per_user`.
  - A replacement is quota-checked on its delta, as kind 1 is.
- After a committed `PUT` of kinds 3–7, op 13 `account_changed [kind(uint), version(uint)]` goes to the user's other
  connected devices. It is not replayed, and never sent to the writing device.
- Migration 00060, backups part:
  - SQLite rebuilds `backups` (`008_blobs.sql:52`) with `kind CHECK (kind BETWEEN 0 AND 7)`, the device rule
    `CHECK (kind = 2 OR device_id = zero)`, and `version INTEGER NOT NULL DEFAULT 0`.
  - Postgres alters the constraint and adds the column.
  - The down deletes the rows of kinds 3–7, marks their blobs unreferenced and restores the old table.

- [ ] **Step 1: Write the failing tests:**
  - `TestBackupKindsTwoToSevenAreServed`: every kind round-trips. `GET` of kinds 4–7 answers three elements. An
    unknown kind 8 is `404`.
  - `TestASectionWriteNeedsAPrecondition`: no header gives `428`; `If-None-Match: *` on an existing row gives `409`
    with `[1]`.
  - `TestTwoDevicesRacingOneSectionOneWins`: two `PUT`s with `If-Match: "1"`; exactly one `200` with version 2 and one
    `409 [2]`; one object is left on disk.
  - `TestAChunkIsInsertOnlyPerDevice`.
  - `TestTheLegacyListStillListsOnlyRootAndState`: with kinds 2–7 stored, `GET /v1/backups` gives two rows of four
    elements.
  - `TestTheIndexListsArchiveAndSections`.
  - `TestASectionWriteNudgesOnlyTheOtherDevices` (op 13, gateway fake).
  - `TestDeletingAnotherUsersChunkIsNotFound`.
  - Migration test: up then down then up, on both engines; the down leaves kinds 0–2 untouched.
- [ ] **Step 2: Run them and see them fail:**
  - `go test ./internal/api -run 'TestBackup|TestASection|TestTwoDevices|TestAChunk|TestTheLegacy|TestTheIndex|TestDeleting' -count=1`;
  - `go test ./internal/store -run 'Backup|HistoryPrereqs' -count=1`.
- [ ] **Step 3: Implement.** Update `09` § Backups: the kind table, the caps, compare-and-swap, the index route,
  `DELETE` for chunks, and `E_BACKUP_CONFLICT`. Update `06` "At the instance" and the op-13 row in `02`.
- [ ] **Step 4: Run and see them pass,** plus `go test ./internal/api ./internal/store ./internal/gateway -count=1`
  and the same with `DILLA_TEST_PG` set.
- [ ] **Step 5: Commit:** `backups: kinds 2 to 7 with compare-and-swap, the index route and an account-changed nudge`.

### Task 2: Server: fingerprint rows kept past the ciphertext

**Files:**
- Modify:
  - `00060_history_prereqs.sql` and `053_history_prereqs.sql` (append; both dialects);
  - `internal/store/sqlite/queries/messages.sql` and its Postgres twin, then regenerate with `sqlc generate`;
  - `internal/store/store.go` `Messages`;
  - both `repo.go` files;
  - `internal/ds/message.go` `Upload`, in the same transaction as `PutAppMessage`;
  - `DeleteChannel` (`internal/store/sqlite/repo.go:2887`) and `DeleteChannelsOfCommunity` (:2901), plus their
    Postgres twins: each deletes the channel's fingerprints in its own statement set;
  - `protocol/02-delivery-service.md` § Retention and invariant 10.
- Test: `internal/store/fingerprints_test.go`, `internal/ds/retention_test.go` (add a case), and the api channel-delete
  test.

**Interfaces:**
- Table `message_fingerprints`:
  - columns: `group_id`, `seq`, `channel_id`, `epoch`, `uploader_device`, `commitment_c (32)`, `franking_tag (32)`,
    `recv_ts`, `franking_key_id`;
  - `PRIMARY KEY (group_id, seq)`;
  - `channel_id REFERENCES channels(id) ON DELETE CASCADE`;
  - an index on `(channel_id, recv_ts)`.
  - Only uploads whose group has a channel (text groups of channels, DMs and group DMs) write a row.
- `PutFingerprint(ctx, FingerprintRow) error`.
- `ListFingerprints(ctx, groupID id.ID, fromSeq uint64, since int64, limit int32) ([]FingerprintRow, error)`, used by
  T21.
- `DeleteChannelFingerprints(ctx, channelID id.ID) error`.
- `PruneAppMessages` and `TombstoneAppMessage` never touch the table (the controller's call: a delete keeps the row).
  The row goes only with its channel: the hard cascade, or the explicit delete in the transaction that soft-deletes
  a channel or deletes a community.
- The migration backfills the table from `mls_app_messages` rows that have a `commitment_c`, joining `mls_groups` for
  the channel. The down drops the table.

- [ ] **Step 1: Write the failing tests:**
  - `TestAFingerprintOutlivesItsCiphertext`: upload, then advance the clock 31 days, then `Sweep`. `GetAppMessage` is
    `ErrNotFound`, while `ListFingerprints` still answers the row with exactly the uploaded six values.
  - `TestADeleteKeepsTheFingerprint`.
  - `TestDeletingTheChannelDropsItsFingerprints`.
  - `TestTheMigrationBackfillsFingerprints`.
- [ ] **Step 2: Run them and see them fail:** `go test ./internal/store ./internal/ds -run 'Fingerprint' -count=1`.
- [ ] **Step 3: Implement.** `02` § Retention gains a sentence: about 100 bytes a message, no content, kept until the
  channel is removed.
- [ ] **Step 4: Run and see them pass,** plus `go test ./internal/ds ./internal/store ./internal/api -count=1` (also
  with `DILLA_TEST_PG`).
- [ ] **Step 5: Commit:** `ds: keep each message's fingerprint row until its channel is removed`.

### Task 3: Core: `K_backup` kept on desktop devices

**Files:**
- Modify:
  - `core/dilla-core/src/client/identity.rs`:
    - `signup_complete` 834;
    - `enrol_complete` 1275;
    - `device_list_revoke` 1376;
    - a new `impl ClientCore` block for the functions below.
  - `core/dilla-core/src/client/schema.rs` (`pub(super) const K_BACKUP: &str = "k_backup"`);
  - `protocol/03-identity.md` § Custody by tier (306-319) and § Recovery;
  - `protocol/06-backup-archive.md` § Header (the state object's writers).
- Test: `core/dilla-core/tests/client_identity.rs`.

**Interfaces:**
- `pub fn k_backup_held(&self) -> Result<bool, ClientError>`.
- `pub fn k_backup_enable(&mut self, recovery_key: &str, state_sealed: &[u8]) -> Result<(), ClientError>`:
  - It normalises and derives the key, then opens `state_sealed` (the instance's kind-1 object) under `AAD_STATE`.
  - A key that does not open it is `E_RECOVERY_KEY`, and nothing is stored.
  - The state object's device list must name this device as unrevoked, else `E_CORE_STATE`.
- `pub(crate) fn k_backup(&self) -> Result<Zeroizing<[u8; 32]>, ClientError>`: `E_CORE_STATE` "sync is off" when it is
  not held. Used by waves 2–3.
- `signup_complete` copies the pending record's `k_backup` into `app_meta k_backup` before it deletes the record.
- `enrol_complete` and `device_list_revoke` store `recovered.k_backup` when it is not already held.
- `SSK_priv` is still zeroised everywhere (decision 10).
- The custody table is corrected to match the code. The desktop enrols browser-tier credentials (`identity.rs:689,
  786`), so the rows are:
  - `SSK_priv`: no device keeps it;
  - `K_backup`: kept by every device after its own signup, a recovery-key sign-in, or a one-time recovery-key entry
    that turns on sync.
  - A sentence notes that the desktop app's devices hold browser-tier credentials, and that "native" in `06` means a
    device that keeps `K_backup`.

- [ ] **Step 1: Write the failing tests:**
  - `signup_keeps_k_backup_and_never_ssk`:
    - after `signup_complete`, `k_backup_held()` is true;
    - `app_meta` has no `ssk_priv` bytes;
    - `k_backup()` equals `k_backup(&rk)`.
  - `recovery_sign_in_keeps_k_backup`.
  - `an_enrolled_device_turns_sync_on_with_the_key_once`: `k_backup_held()` is false, then `k_backup_enable(rk,
    state)` makes it true.
  - `a_wrong_key_turns_nothing_on`: `E_RECOVERY_KEY`, and it stays false.
  - `a_state_object_that_lists_this_device_as_revoked_is_refused`.
  - `k_backup_never_reaches_debug_or_errors`: format every error and `Debug` along the way and assert that the key's
    hex is absent.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-core --all-features --test client_identity --locked`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus `--test client_migrate` and `cargo test -p dilla-core --all-features
  --lib --locked`.
- [ ] **Step 5: Commit:** `core: desktop devices keep the backup key from signup or a recovery-key sign-in`.

### Task 4: Wave 1 docs, notes, review, ci:local and push (controller)

- [ ] **Step 1 (haiku):** add a row to `protocol/07-versioning.md`'s change table for each of T1–T3: e2ee 1, media 1,
  wire 6, no version bump.
- [ ] **Step 2 (haiku):** write `docs/deploy/releases/v0.1.0-gpui10.md` in gpui9's shape. Its **Before you upgrade**:
  - migration 00060, with the SQLite `backups` rebuild and the fingerprint backfill (time it on a copy of a large
    store and give the number);
  - the new routes;
  - op 13;
  - "no visible change".
  Run `npm run check:release-notes`.
- [ ] **Step 3: Whole-branch review** (opus) against this wave and the spec, then one fix wave.
- [ ] **Step 4:** run `npm run ci:local -- --changed`, then push and open the PR.
- [ ] **Needs Jonas:** none. This wave has no visible change.

---

# Wave 2: Account record sync

| Task | Builder | Review | Runs beside |
|---|---|---|---|
| T5 Core: signed sections, clock and floor | opus | opus | T9 |
| T6 Core: section merges | opus | opus | — |
| T7 Client: the sync engine | opus | opus | T9 |
| T8 Client: applying settings, the turn-on flow | opus | opus | T10 |
| T9 Strings for the wave | haiku | sonnet | T5 |
| T10 Desktop: the Sync section and the one-time prompt | sonnet | sonnet | T8 |
| T11 Docs, notes, review, ci:local, push | controller | opus review | — |

### Task 5: Core: signed account sections, the hybrid clock and the floor

**Files:**
- Create: `core/dilla-core/src/client/account_record.rs`, `core/dilla-core/tests/client_account_record.rs`.
- Modify:
  - `core/dilla-core/src/client/mod.rs` (`mod account_record;`);
  - `schema.rs` (`ACCOUNT_RECORD_SCHEMA`, run in `migrate_conn`);
  - `protocol/06-backup-archive.md` (a new § Account record).

**Interfaces:**
- Section numbers are the backup kinds: `SETTINGS = 4`, `READ = 5`, `BLOCKS = 6`, `VERIFIED = 7`.
- Plaintext:
  ```
  [v=1, kind(uint), version(uint), writer_device(bstr16), hlc_wall_ms(uint), hlc_counter(uint), body(bstr), pad(bstr), sig(bstr64)]
  sig = Ed25519(DSK, "dilla account v1" || CBOR([v, kind, version, writer_device, hlc_wall_ms, hlc_counter, body]))
  stored = [1, nonce, AES-256-GCM(K_backup, nonce, plaintext, aad = "dilla account v1" || kind(1 byte))]
  ```
  `pad` zero-fills the plaintext to the smallest bucket of 4, 16, 64 or 256 KiB. A body that does not fit in 256 KiB is
  `E_CORE_INPUT`.
- `pub fn account_section_seal(&mut self, kind: u8, version: u64, body: &[u8], now_ms: u64) -> Result<Vec<u8>,
  ClientError>`: ticks the clock, signs with this device's DSK, and returns the stored object.
- `pub fn account_section_open(&mut self, kind: u8, stored: &[u8], served_version: u64) -> Result<Option<Vec<u8>>,
  ClientError>` returns the body. It refuses with `E_CORE_INPUT`, and moves nothing, when:
  - the AEAD fails;
  - the kind differs;
  - the inner version is not equal to `served_version`;
  - the signature fails;
  - `writer_device` is not listed and unrevoked in the newest own device list this device accepted
    (`own_device_list`).
  It answers `None` when `(version, wall, counter)` is at or below this kind's floor. On success it raises the floor
  and merges the clock.
- Tables: `app_sync_floor(kind PK, version, hlc_wall_ms, hlc_counter)` and `app_sync_clock(k PK = 'hlc', wall_ms,
  counter)`.

- [ ] **Step 1: Write the failing tests:**
  - `a_section_round_trips_and_pads_to_a_bucket`: a 10-byte body gives a plaintext of exactly 4096 bytes, and a 5000-byte
    body exactly 16 384.
  - `an_older_section_is_refused_by_the_floor` (Review Focus 3): open v3, then v2 gives `None`, and the floor stays 3.
  - `a_revoked_writer_is_refused` (Review Focus 3): seal on device B, revoke B in A's accepted list, then A opens it:
    `E_CORE_INPUT`.
  - `a_served_version_that_disagrees_is_refused`.
  - `a_section_sealed_for_another_kind_is_refused` (AAD).
  - `the_clock_never_goes_backwards`: wall time going backwards still raises the counter.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-core --all-features --test client_account_record
  --locked`.
- [ ] **Step 3: Implement.** Write `06` § Account record: the format, buckets, signing, the floor, and the revoked
  writer.
- [ ] **Step 4: Run and see them pass,** plus `--lib` and `--test client_migrate`.
- [ ] **Step 5: Commit:** `core: signed, padded account-record sections with a rollback floor`.

### Task 6: Core: section merges

**Files:**
- Modify:
  - `account_record.rs`;
  - `core/dilla-core/src/client/messages.rs` (`mark_read` 641, `set_read_marker` 658, `mark_thread_read` 721,
    `block_user` 794, `unblock_user` 813: each records its change);
  - `core/dilla-core/src/client/trust.rs` (`trust_verify` 2346 and the changed-key path record their change);
  - `settings.rs`;
  - `protocol/06-backup-archive.md` § Account record (merge rules).
- Test: `core/dilla-core/tests/client_account_record.rs`.

**Interfaces:**
- Table `app_sync_keys(kind, key BLOB, hlc_wall_ms, hlc_counter, value BLOB NULL, PRIMARY KEY(kind, key))`. A NULL
  value is a tombstone.
- `pub fn account_section_body(&self, kind: u8) -> Result<Vec<u8>, ClientError>` builds a body from local state:
  - `READ`: `[[group_id, last_read_seq, last_read_at]…]` plus `[[group_id, root, last_read_seq, last_read_at]…]`.
  - `BLOCKS`: `[[user_id, wall, counter, since|null]…]`.
  - `SETTINGS`: `[[key tstr, wall, counter, value tstr|null]…]`.
  - `VERIFIED`: `[[user_id, umk_pub, verified 0|1, wall, counter]…]`.
- `pub fn account_section_merge(&mut self, kind: u8, body: &[u8]) -> Result<Vec<u8>, ClientError>` returns the
  `SETTINGS` keys whose value changed, as `[[key, value|null]]`, so the client can apply them to prefs. Rules:
  - `READ`: per group or thread, the higher `last_read_seq` wins. A marker never moves back through sync, and
    `set_read_marker`'s backwards move stays local.
  - `BLOCKS`, `SETTINGS`: last writer wins per key by `(wall, counter, writer_device)`.
  - `VERIFIED` (decision 9, safe direction only):
    - A remote `verified = 0` for the pinned `umk_pub` always applies when it is newer.
    - A remote `verified = 1` applies only if all of these hold: its `umk_pub` equals the local pin's; the pin has no
      `changed_umk`; and it is newer than the local entry.
    - A local key change (`changed_umk` set) writes `verified = 0` with a fresh clock, and so un-verifies everywhere.
- `pub fn sync_setting_record(&mut self, key: &str, value: Option<&str>, now_ms: u64) -> Result<(), ClientError>`: the
  client calls it for every synced pref it changes. Only keys of `SYNCED_SETTINGS` are accepted (`E_CORE_INPUT`
  otherwise):
  ```rust
  pub const SYNCED_SETTINGS: &[&str] = &["density", "reduceMotion", "notify.default", "notify.sounds",
      "keys.mute", "keys.deafen", "voice.pttChord"];
  pub const SYNCED_SETTING_PREFIXES: &[&str] = &["notify.mute.channel.", "notify.mute.community."];
  ```
  Per-device keys (`voice.*` other than `pttChord`, `layout.*`, `keys.global*`, `notify.desktop`, `drafts.*`) are
  never accepted. `keys.*` sync, mute/deafen/PTT chords included (Jonas decision 1).
- `pub fn account_section_dirty(&self) -> Result<Vec<u8>, ClientError>`: the kinds changed since their last upload.
- `pub fn account_section_uploaded(&mut self, kind: u8, version: u64) -> Result<(), ClientError>`.

- [ ] **Step 1: Write the failing tests:**
  - `read_markers_merge_to_the_maximum`.
  - `an_unblock_on_one_device_beats_an_older_block`.
  - `settings_merge_by_the_newest_writer`.
  - `verified_never_crosses_a_key_change` (Review Focus 3): A has pinned K2 (changed from K1). B's section says
    `verified=1` for K1, newer. A stays unverified, and A's next body carries `verified=0` for K2.
  - `a_newer_unverify_wins`.
  - `per_device_settings_are_refused`: `voice.input` and `layout.sidebarWidth` give `E_CORE_INPUT`.
  - `blocking_marks_the_blocks_section_dirty`.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-core --all-features --test client_account_record
  --locked`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus `--test client_unread`, `--test client_trust` and `--lib`.
- [ ] **Step 5: Commit:** `core: merge synced read markers, blocks, settings and verifications`.

### Task 7: Client: the sync engine

**Files:**
- Create:
  - `clients/desktop/dilla-client/src/account/sync.rs`;
  - `clients/desktop/dilla-client/tests/account_sync.rs` (real server).
- Modify:
  - `account/mod.rs` (start the engine after `ready_pass` when `k_backup_held`);
  - `account/backups.rs` (`BackupPort` gains `get_versioned` and `put_cas`);
  - `http/routes.rs` (the T1 routes);
  - `gateway/frames.rs` (op 13 decode, `at_least(2)`).

**Interfaces:**
- Consumes: T1's routes and op 13, and T5/T6's `account_section_*`.
- `pub struct SyncEngine`. It drives two things:
  - **Fetch:** on ready and on op 13, it reads `GET /v1/backups/index`, then fetches each kind whose version is newer
    than the floor, opens it, merges it, and hands the changed settings to T8.
  - **Upload:** on a fixed tick. `pub const SYNC_TICK: Duration = Duration::from_secs(60)`, aligned to the session
    start. Only on a tick, for each dirty kind: seal with `version = served + 1`, then `put_cas`. On `409 [v]`:
    fetch v, merge, reseal, retry; at most 3 rounds per tick, and the rest waits for the next tick.
- Sync status for the UI: `pub enum SyncStatus { Off, Idle { last: SystemTime }, Syncing, Failed(String) }` on
  `state::account` (new), exposed as `Client::sync_status()`.

- [ ] **Step 1: Write the failing tests:**
  - `uploads_happen_only_on_the_tick_and_are_bucketed` (Review Focus 5, fake port and test clock): ten `mark_read`s
    within one tick give one `PUT`, and none before the tick. Every body length is a bucket size.
  - `two_devices_writing_at_once_both_keep_their_change` (Review Focus 5, real server): A blocks X and B mutes channel
    C in the same tick. Both end with X blocked and C muted.
  - `a_second_device_sees_a_read_marker_after_the_nudge` (real server): A reads; after A's tick, B's unread for that
    channel is 0. Wait on B's state event, not on time.
  - `a_device_without_the_key_never_syncs`.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-client --test account_sync --locked`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus `cargo test -p dilla-client --lib --locked` and `--test backups`.
- [ ] **Step 5: Commit:** `client: sync the account record on a fixed tick with compare-and-swap`.

### Task 8: Client: applying synced settings, and turning sync on

**Files:**
- Create: `clients/desktop/dilla-client/src/features/sync.rs`.
- Modify:
  - `features/notify.rs` and `features/voice_prefs/values.rs` (setters call `sync_setting_record`);
  - `features/profile/mod.rs:290-317` (density and motion);
  - `features/blocks.rs:112` (the state refreshes after a merge);
  - `state/unread.rs` (refresh after a READ merge);
  - `features/trust.rs`.
- Test: `clients/desktop/dilla-client/tests/account_sync.rs`, plus unit tests in `features/sync.rs`.

**Interfaces:**
- `impl Client { pub fn sync(&self) -> Sync }`. `Sync` has:
  - `fn status(&self) -> SyncStatus`;
  - `fn turn_on(&self, typed_key: &str) -> oneshot::Receiver<Result<(), SyncError>>`: fetches kind 1, then calls
    `k_backup_enable`, then starts the engine. The key is held only in `Zeroizing`, and errors carry codes, never the
    key.
  - `fn sync_now(&self)`: forces the next tick.
- `pub enum SyncError { WrongKey, KeyLength, Network, Core(String) }`.
- Applying a merged setting writes the same pref key through the same setter path, without recording it again (no
  echo).

- [ ] **Step 1: Write the failing tests:**
  - `a_synced_mute_mutes_the_channel_here`.
  - `applying_a_synced_setting_does_not_record_it_again`.
  - `turning_sync_on_with_a_wrong_key_says_so_and_stays_off`.
  - `turning_sync_on_pulls_the_record_at_once`.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-client --test account_sync --locked` and `--lib
  features::sync`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus `--test notify`, `--test unread` and `--test user_settings`.
- [ ] **Step 5: Commit:** `client: apply synced settings and turn sync on with the recovery key`.

### Task 9: Strings for wave 2

**Files:** `clients/desktop/dilla-desktop/src/strings.rs` only.

- [ ] **Step 1:** add these keys, sorted:
  - `sync.section` "Sync";
  - `sync.intro` "Your settings, read positions, blocks and verifications follow you to your other devices. They’re
    encrypted with your recovery key; the server can’t read them.";
  - `sync.off` "Sync is off on this device.";
  - `sync.turnOn` "Turn on sync";
  - `sync.keyPrompt` "Enter your recovery key once to turn on sync on this device.";
  - `sync.on` "Synced {when}";
  - `sync.syncing` "Syncing…";
  - `sync.failed` "Sync didn’t finish. It’ll try again.";
  - `sync.now` "Sync now";
  - `sync.banner` "Turn on sync to keep your settings the same on every device.";
  - `sync.bannerDismiss` "Not now";
  - `sync.perDevice` "Audio devices, window layout and system-wide shortcuts stay on this device.".
  Run `cargo test -p dilla-desktop --lib strings --locked`.
- [ ] **Step 2: Commit:** `desktop: strings for sync`.

### Task 10: Desktop: the Sync section and the one-time prompt

**Files:**
- Create: `clients/desktop/dilla-desktop/src/screens/user_settings/sync.rs`.
- Modify:
  - `user_settings/section.rs` (a `UserSection::Sync` after Devices);
  - `user_settings/mod.rs`;
  - `user_settings/devices.rs:160` (lift the recovery-key dialog into a shared `recovery_key_dialog` for reuse);
  - `screens/shell.rs` (the dismissible banner, shown once per device while sync is off: prefs key
    `sync.bannerDismissed`, per device);
  - `screens/search/settings_index.rs`.
- Test: unit tests in `sync.rs`; `clients/desktop/dilla-desktop/tests/user_settings.rs` (golden
  `user-settings/sync-off`, `user-settings/sync-on`).

- [ ] **Step 1: Write the failing tests:**
  - `the_section_offers_turn_on_while_off`.
  - `a_wrong_key_shows_the_reason_in_the_dialog`.
  - `the_banner_shows_once_and_stays_dismissed`.
  - Automation: the two new goldens.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-desktop --lib screens::user_settings --locked`.
- [ ] **Step 3: Implement** in the house style (Settings rows, keyboard-first, focus order). Bless only the new goldens.
- [ ] **Step 4: Run and see them pass,** plus `cargo test -p dilla-desktop --features automation --test user_settings
  --locked`.
- [ ] **Step 5: Commit:** `desktop: a Sync section, and a one-time prompt to turn sync on`.

### Task 11: Wave 2 docs, notes, review, ci:local and push (controller)

- [ ] **Step 1 (haiku), protocol:**
  - `08-threat-model.md`: a revoked device that kept `K_backup` can still read the record (decision 4's known gap);
    rollback is refused by the floor; writes from removed devices are refused.
  - `07` row (no version bump).
- [ ] **Step 2 (haiku), user docs:**
  - `docs/user/getting-started.md`: a "Sync" section covering what syncs, what stays per device, turning it on with the
    recovery key, and that the server can’t read it;
  - `README.md` "what works";
  - the screenshot manifest gains `user-settings/sync-on`.
  - Then `npm run docs:shots:desktop`, `npm run check:docs`, `npm run check:docs-shots` and `npm run
    check:private-refs`.
- [ ] **Step 3:** write `docs/deploy/releases/v0.1.0-gpui11.md`. Its **Before you upgrade**: no migration; devices
  enrolled before gpui10 ask for the recovery key once.
- [ ] **Step 4: Whole-branch review** (opus) with Review Focus 3 and 5, then one fix wave. Run `ci:local`, then push.
- [ ] **Needs Jonas:**
  1. On two devices, mute a channel and block someone on one of them. Within about a minute the other device shows the
     same.
  2. On an older device, the prompt appears once. Turn sync on with the key.
  3. Change your audio input. It stays on that device.

---

# Wave 3: Archive and new-device restore

| Task | Builder | Review | Runs beside |
|---|---|---|---|
| T12 Core: signed chunks and manifest, the archive cursor | opus | opus | T14 |
| T13 Core: restore import with provenance | opus | opus | T16 |
| T14 Server: archive quota and chunk housekeeping | opus | opus | T12 |
| T15 Client: archive writer and restore driver | opus | opus | T17 |
| T16 Strings for the wave | haiku | sonnet | T13 |
| T17 Desktop: restore progress and archive gaps | sonnet | sonnet | T15 |
| T18 Docs, notes, review, ci:local, push | controller | opus review | — |

### Task 12: Core: signed archive chunks and manifest, and the archive cursor

**Files:**
- Create: `core/dilla-core/src/client/archive.rs`, `core/dilla-core/tests/client_archive.rs`.
- Modify:
  - `client/mod.rs`;
  - `schema.rs`: `app_messages` gains `provenance INTEGER NOT NULL DEFAULT 0` (0 live, 1 archive, 2 shared),
    `shared_by BLOB` and `archived INTEGER NOT NULL DEFAULT 0`, plus a partial index `WHERE archived = 0 AND status = 0
    AND envelope IS NOT NULL`. The index is additive, seeded once under `archive_v1`.
  - `protocol/06-backup-archive.md` § Archive (rewritten to version 2).

**Interfaces:**
- Chunk, version 2. A chunk is signed by its writer's DSK, not the SSK (decision 10):
  ```
  entry = [group_id, channel_id, epoch, seq, sender_user, sender_device, recv_ts, envelope(bstr), provenance(uint), shared_by(bstr16|null)]
  plaintext = [v=2, device_id, chunk_seq, entries, sig(bstr64)]
  sig = Ed25519(DSK, "dilla archive v2" || CBOR([v, device_id, chunk_seq, entries]))
  stored = [1, nonce, AES-256-GCM(K_backup, nonce, plaintext, aad = "dilla archive v2" || device_id || chunk_seq(8))]
  ```
  The stored shape stays `[1, nonce, ct]`, so T1's server check holds. At most 4 MiB of plaintext.
- Manifest, version 2:
  ```
  plaintext = [v=2, user_id, version, chunks[[device_id, chunk_seq, blob_id]…], writer_device, sig(bstr64)]
  sig = Ed25519(DSK of writer, "dilla manifest v2" || CBOR([v, user_id, version, chunks, writer_device]))
  ```
  It is sealed under `K_backup` with aad `"dilla manifest v2"`. Its version equals the server's compare-and-swap
  version.
- A manifest is accepted only when all of these hold:
  - it opens and verifies;
  - `writer_device` is unrevoked in the newest own device list this device accepted;
  - its version is above this device's floor (`app_sync_floor` kind 3).
- A writer appends only its own chunks and keeps everyone else's entries.
- A device revoking another (`device_list_revoke`, which already holds `K_backup`) rewrites the manifest in the same
  pass. The revoked device's chunks up to then stay vouched for by a current device.
- Functions:
  - `pub fn archive_chunk_build(&mut self, max_plain: usize) -> Result<Option<Vec<u8>>, ClientError>` returns
    `[chunk_seq, stored]`. It takes un-archived rows with provenance 0 or 2. Archive rows (provenance 1) are never
    re-archived. The plaintext is padded to the 64 KiB, 256 KiB, 1 MiB or 4 MiB bucket.
  - `pub fn archive_chunk_uploaded(&mut self, chunk_seq: u64) -> Result<(), ClientError>` marks the rows.
  - `pub fn archive_manifest_open(&mut self, stored: &[u8], served_version: u64) -> Result<Option<Vec<u8>>,
    ClientError>`.
  - `pub fn archive_manifest_seal(&mut self, chunks: &[u8], version: u64) -> Result<Vec<u8>, ClientError>`.

- [ ] **Step 1: Write the failing tests:**
  - `a_chunk_round_trips_and_carries_provenance`.
  - `a_manifest_by_a_revoked_device_is_refused` (Review Focus 3).
  - `an_older_manifest_is_refused_by_the_floor`.
  - `archived_rows_are_not_archived_again`.
  - `restored_rows_are_never_re_archived`.
  - `a_chunk_is_padded_to_its_bucket`.
  - `revoking_a_device_rewrites_the_manifest_keeping_its_chunks`.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-core --all-features --test client_archive --locked`.
- [ ] **Step 3: Implement.** Rewrite `06` § Archive: v2 chunks and manifest, signing, the vouching rule, buckets and
  provenance. The v1 `sig_ssk` text goes, because no v1 archive was ever served.
- [ ] **Step 4: Run and see them pass,** plus `--lib` and `--test client_migrate`.
- [ ] **Step 5: Commit:** `core: device-signed archive chunks and manifest, with provenance`.

### Task 13: Core: restore import with provenance

**Files:**
- Modify:
  - `archive.rs`;
  - `messages.rs` (`insert_message` and `refold_insert` honour a provenance rank);
  - `trust.rs` (`revalidate_pending` 332 covers restored rows);
  - `protocol/06` § Restore.
- Test: `core/dilla-core/tests/client_archive.rs`.

**Interfaces:**
- `pub fn archive_import(&mut self, stored_chunk: &[u8], expected_blob_id: &[u8; 32]) -> Result<Vec<u8>, ClientError>`
  returns `[imported, skipped]`. It:
  - checks `SHA-256(stored) = blob_id`;
  - opens the chunk and checks its signature against the writer's key in the signed device-list history (any listed
    version);
  - decodes each envelope with the strict decoder, recomputes `C` from `k_f`, and drops entries that disagree;
  - inserts each row with `provenance = 1`, keeping an entry's own provenance when it is 2 (shared), with
    `archived = 1`, then refolds.
- **Rank:** live (0) beats archive (1), which beats shared (2), for the same `(group_id, seq)`. An equal or lower rank
  never replaces a row.
- Imported rows go through the existing sender revalidation (`06` § Restore's last paragraph), and are retracted when
  the sender's leaf fails it.
- A chunk that fails a check becomes a reported gap `[device_id, chunk_seq]`, and the import goes on with the rest.

- [ ] **Step 1: Write the failing tests:**
  - `restoring_fills_an_empty_store`.
  - `restoring_never_upgrades_shared_to_live` (Review Focus 4).
  - `a_live_row_is_never_replaced_by_its_archive_copy`.
  - `a_tampered_chunk_is_a_gap_and_the_rest_imports`.
  - `an_edit_and_a_delete_in_the_archive_fold`.
  - `a_restored_message_from_a_revoked_leaf_is_retracted`.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-core --all-features --test client_archive --locked`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus `--test client_fold`, `--test client_trust`, `--test client_search` and
  `--lib`.
- [ ] **Step 5: Commit:** `core: restore the archive into the store, never above a row's trust`.

### Task 14: Server: archive quota and chunk housekeeping

**Files:**
- Modify:
  - `internal/config/config.go`, `defaults.go` and `validate.go`: `backups.archive_quota_bytes_per_user`, default
    2 GiB, with 0 meaning off; validated at most `blobs.store_max_bytes` when that is set;
  - `internal/api/backups.go`: kinds 2 and 3 count against this quota and not against `blobs.quota_bytes_per_user`;
    over it is `507 E_STORAGE_FULL` with detail `[used, quota]`;
  - `00061_archive_quota.sql` only if the per-user sum needs a column (the builder decides from the query plan);
  - `docs/deploy` config reference;
  - `protocol/09` § Backups.
- Test: `internal/api/backups_test.go`, `internal/config/validate_test.go`.

- [ ] **Step 1: Write the failing tests:**
  - `TestArchiveBytesCountAgainstTheArchiveQuota`.
  - `TestAnArchiveOverQuotaIsRefusedAndNamesTheUsage`.
  - `TestDeletingAChunkFreesItsQuota`.
  - `TestArchiveQuotaValidates`.
- [ ] **Step 2: Run them and see them fail:** `go test ./internal/api ./internal/config -run 'Archive' -count=1`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus the full `./internal/api ./internal/store ./internal/config` (also on
  `DILLA_TEST_PG`).
- [ ] **Step 5: Commit:** `backups: an archive quota of its own, and freeing chunks`.

### Task 15: Client: archive writer and restore driver

**Files:**
- Create:
  - `clients/desktop/dilla-client/src/account/archive.rs`;
  - `clients/desktop/dilla-client/tests/archive.rs` (real server).
- Modify:
  - `account/mod.rs`;
  - `signin.rs` (after `add_device` succeeds, the restore starts);
  - `state/` (a new `restore` state: `pub enum RestoreState { Idle, Running { done: u32, total: u32 }, Done { gaps:
    Vec<(DeviceId, u64)> } }`).

**Interfaces:**
- **Writer:** on the T7 tick, at most one chunk per tick:
  - build a chunk, `PUT` it as kind 2;
  - `put_cas` the manifest with the chunk added (409: fetch, merge the chunk lists, reseal, retry);
  - then call `archive_chunk_uploaded`.
  - On `507`, delete this device's oldest chunks, drop them from the manifest, and retry once on the next tick.
- **Restore:** after a recovery-key sign-in:
  - read the manifest, open it;
  - download each chunk newest first, `archive_import`;
  - publish `RestoreState`.
  Live sync runs beside it.

- [ ] **Step 1: Write the failing tests:**
  - `a_new_device_restores_history_while_the_old_one_is_off` (real server, the spec's goal): A posts and reads in two
    channels, and A's tick uploads. A stops. B signs in with the recovery key, and B's timeline holds A's messages as
    archive rows. Wait on `RestoreState::Done`.
  - `two_devices_appending_chunks_at_once_both_land_in_the_manifest`.
  - `an_over_quota_archive_drops_this_devices_oldest_chunk`.
  - `a_missing_chunk_is_reported_as_a_gap`.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-client --test archive --locked`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus `--test onboarding`, `--test account_sync` and `--lib`.
- [ ] **Step 5: Commit:** `client: back up history to the archive and restore it on a new device`.

### Task 16: Strings for wave 3

- [ ] **Step 1:** add these keys:
  - `restore.title` "Restoring your history";
  - `restore.progress` "{done} of {total}";
  - `restore.done` "Your history is restored.";
  - `restore.gaps` "Some of your history couldn’t be restored.";
  - `restore.gapRow` "Part of your history from another device couldn’t be read.";
  - `archive.label` "From your archive";
  - `sync.archive` "History backup";
  - `sync.archiveIntro` "Your messages are backed up, encrypted, so a new device can restore them.";
  - `sync.archiveUsage` "{used} of {quota} used".
  Then the strings test.
- [ ] **Step 2: Commit:** `desktop: strings for the archive`.

### Task 17: Desktop: restore progress and archive gaps

**Files:**
- Modify:
  - `screens/onboarding/done.rs` (progress after sign-in; not blocking);
  - `screens/user_settings/sync.rs` (a History backup row with usage);
  - `screens/messages/ui.rs` (message details say `archive.label` for provenance 1; no label in the log row itself,
    which is the builder's styling call per the spec);
  - `screens/shell.rs` (a toast for `restore.gaps`).
- Test: unit tests; `tests/onboarding.rs` (golden `onboarding/restoring`), `tests/user_settings.rs`.

- [ ] **Step 1: Write the failing tests:**
  - `the_restore_progress_counts_chunks`.
  - `gaps_raise_one_toast`.
  - `an_archive_row_says_so_in_its_details`.
  - The new golden.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-desktop --lib --locked screens::`.
- [ ] **Step 3: Implement.** Bless only the new goldens.
- [ ] **Step 4: Run and see them pass,** plus the automation tests `--test onboarding`, `--test messages` and `--test
  user_settings`.
- [ ] **Step 5: Commit:** `desktop: show the restore's progress, and archive gaps`.

### Task 18: Wave 3 docs, notes, review, ci:local and push (controller)

- [ ] **Step 1 (haiku):**
  - `08`: the archive's threats (a revoked device keeps reading, and can make the manifest unreadable until the next
    write by a current device);
  - `07` row;
  - `docs/user/getting-started.md` "History backup and a new device";
  - `README.md`;
  - the shots `onboarding/restoring` and `user-settings/sync-on`.
- [ ] **Step 2:** write `docs/deploy/releases/v0.1.0-gpui12.md`. Its **Before you upgrade**: the archive quota key,
  storage growth per user, and migration 00061 if T14 added it.
- [ ] **Step 3: Whole-branch review** (opus) with Review Focus 3 and 4. Run `ci:local`, then push.
- [ ] **Needs Jonas:**
  1. Sign in on a fresh machine with your recovery key while your laptop is off. Your history appears.
  2. Remove an old device. Your history still restores on a new one.

---

# Wave 4: New-member history (wire 7)

| Task | Builder | Review | Runs beside |
|---|---|---|---|
| T19 Server: `share_history`, channel history policy, migration, wire 7 | opus | opus | T22 |
| T20 Server: history requests, trigger, op 22, claim | opus | opus | T23 |
| T21 Server: fingerprint route, class 2, history blobs | opus | opus | T24 |
| T22 Core: envelope types 7 and 8, vectors, invisible to members | opus | opus | T19 |
| T23 Core: building a bundle | opus | opus | T20 |
| T24 Core: verifying and importing a bundle | opus | opus | T21 |
| T25 Client: the sharer | opus | opus | T27 |
| T26 Client: the joiner | opus | opus | T28 |
| T27 Strings for the wave | haiku | sonnet | T25 |
| T28 Desktop: channel setting, permission row, DM opt-in | sonnet | sonnet | T26 |
| T29 Desktop: "shared by" label and gap marker | sonnet | sonnet | — |
| T30 Docs, notes, review, ci:local, push | controller | opus review | — |

### Task 19: Server: `share_history`, the channel history policy, migration 00062, wire 7

**Files:**
- Create:
  - `internal/store/{sqlite,postgres}/migrations/00062_history_requests.sql` (this task writes the policy, class and
    wire parts; T20 appends the requests table);
  - the `055_history_requests.sql` schema files;
  - `internal/api/history_policy.go` and `history_policy_test.go`.
- Modify:
  - `internal/permbits/permbits.go` (`ShareHistory uint64 = 1 << 26`; `All = 1<<27 - 1`);
  - `internal/api/perm.go` (`PermShareHistory`, `PermAll`);
  - `protocol/vectors/permissions.json`;
  - `internal/auth/session.go:1007` and `internal/bot/client/models.go:7` (`WireVersion = 7`);
  - `clients/desktop/dilla-client/src/gateway/mod.rs:54` (`WIRE_PREFERENCE = &[7]`);
  - `clients/desktop/dilla-client/src/features/roles.rs:52-55` and `features/server_admin.rs:85` (`SHARE_HISTORY`,
    `PERM_ALL = 0x7ff_ffff`);
  - `protocol/09` § Permissions and § Channels;
  - `protocol/07` (wire 7).
- Test: `internal/api/history_policy_test.go`, `internal/permbits/permbits_test.go`, `internal/api` negotiation tests.

**Interfaces:**
- Table `channel_history_policy(channel_id PK → channels ON DELETE CASCADE, depth_days INTEGER NOT NULL CHECK
  (depth_days IN (-1, 0, 7, 30)), dm_optins_required INTEGER NOT NULL DEFAULT 1, updated, by_user)`:
  - `0` is off and `-1` is all.
  - A text channel with no row reads 30 (decision 1). A DM or group DM with no row reads 30 too, and is shared only
    with every opt-in (T25).
  - Default for existing channels: 30 days, like new ones (Jonas 2026-12-03, decision 3 below); no row is written at upgrade, so "no row reads 30" applies, and the release notes say so.
- Routes, socket, E:
  - `GET /v1/channels/{id}/history-policy` answers `[depth_days(int)]`. It needs `view_channel`, as the channel
    routes do.
  - `PUT /v1/channels/{id}/history-policy` takes `[depth_days]` and answers `204`. It needs `manage_channels` in that
    channel. A DM gives `403`. A change sends op 54 `community_changed`.
- Migration 00062, this part:
  - `mls_app_messages.class` admits 2 and `message_fingerprints` is unaffected. SQLite rebuilds `mls_app_messages`;
    time it on a large copy for the notes. The down deletes class-2 rows first.
  - Sessions admit wire 7, and the down maps 7 to 6 (as 00056 did).
- A wire-6 `identify` or negotiate gives `E_UPGRADE_REQUIRED` (4006/426).

- [ ] **Step 1: Write the failing tests:**
  - `TestShareHistoryIsBit26AndInAll`.
  - `TestTheHistoryPolicyDefaultsToThirtyDays`.
  - `TestOnlyManageChannelsSetsThePolicy`.
  - `TestAPolicyOfFiveDaysIsRefused`.
  - `TestAWireSixClientIsAskedToUpgrade`.
  - The migration test: up, down, up; the down drops class-2 rows.
- [ ] **Step 2: Run them and see them fail:** `go test ./internal/api ./internal/permbits ./internal/store -run
  'ShareHistory|HistoryPolicy|WireSix|HistoryRequests' -count=1`.
- [ ] **Step 3: Implement.** `07` gets its wire-7 paragraph and row, naming what refuses class 2 in an alpha.12 core.
- [ ] **Step 4: Run and see them pass,** plus `go test ./... -count=1` and `cargo test -p dilla-client --lib
  --locked`.
- [ ] **Step 5: Commit:** `api: a share-history permission, a history setting per channel, and wire 7`.

### Task 20: Server: history requests, the trigger, op 22, and the claim

**Files:**
- Create: `internal/api/history_requests.go` and its test, `internal/store/history_requests_test.go`.
- Modify:
  - `00062`/`055` (append);
  - `internal/ds/ds.go` (an `Options.Joins JoinObserver` seam);
  - `internal/ds/commit.go:410` (after `replaceMembersTx`, in the transaction, the newly added devices go to
    `Joins.JoinedTx`), so both an external commit and a commit carrying the instance's Add count;
  - `internal/gateway/frame.go` (`OpHistoryWanted Op = 22`);
  - `internal/dillad/core.go` (wire the observer);
  - `internal/config` (`history.claim_seconds` 600, `history.max_claims_per_channel` 2, `history.shares_per_day` 20,
    `history.share_bytes_per_day` 256 MiB);
  - `protocol/02` (op 22, the seam's rule);
  - `protocol/09` (a new § History).

**Interfaces:**
- `type JoinObserver interface { JoinedTx(ctx context.Context, tx store.Repository, g store.GroupRow, epoch uint64,
  devices []store.MemberRow) error }`.
- Table `history_requests`:
  - columns: `request_id PK`, `channel_id → channels CASCADE`, `group_id`, `joiner_user`, `joiner_device`,
    `join_epoch`, `membership_added`, `created`, `state` (0 open, 1 claimed, 2 done, 3 expired), `claimant_user`,
    `claimant_device`, `claim_expires`, `parts_bytes`;
  - `UNIQUE(channel_id, joiner_device, membership_added)`.
  The unique key is what makes resync, heal and re-join raise nothing, and batches bulk grants to one request per
  device and channel.
- **Raised** in `JoinedTx` for a device D of user U joining channel C's text group, only when all of these hold:
  - U is not a Bot account;
  - U holds `read_history` in C;
  - D's `devices.created` is before `channel_members.added` for (C, U), so D is not a new device of an existing member;
  - the policy depth is not 0.
- Op 22 `history_wanted [request_id, channel_id, joiner_user, joiner_device, join_epoch]` is sent after commit to the
  online devices of members who hold `share_history` in C, excluding U. It is not replayed.
- Routes, socket, E:
  - `GET /v1/history/requests` lists the open requests in channels where the caller holds `share_history`, as
    `[[request_id, channel_id, joiner_user, joiner_device, join_epoch, depth_days]]`.
  - `POST /v1/history/requests/{id}/claim` answers `200 [claim_expires]`. It answers:
    - `409 E_CONFLICT` when the request is claimed or done;
    - `403` without `share_history`;
    - `429 E_RATE_LIMITED` past `max_claims_per_channel` open claims, or past the sharer's daily shares or bytes in
      this channel, with `retry_after_ms`.
    A claim whose time has passed is re-claimable, and the request returns to open.
  - `POST /v1/history/requests/{id}/done` takes `[parts_bytes]` and needs the claimant; the request becomes done.
  - `GET /v1/history/requests/{id}` (the joiner device only) answers `[state, claimant_user|null,
    claimant_device|null, depth_days]`.
- The `Sweep` expires requests older than 30 days, and the requests of a joiner who lost C.

- [ ] **Step 1: Write the failing tests:**
  - `TestGainingAChannelRaisesARequestPerDevice`.
  - `TestANewDeviceOfAMemberRaisesNoRequest`.
  - `TestResyncAndRejoinRaiseNoSecondRequest`.
  - `TestABotJoinRaisesNoRequest` (Review Focus 1).
  - `TestAJoinerWithoutReadHistoryRaisesNoRequest` (Review Focus 1).
  - `TestOnlyShareHistoryHoldersAreSignalled`.
  - `TestOneClaimantPerRequest`.
  - `TestAQuietClaimantLosesItsClaim` (test clock).
  - `TestClaimsPastTheChannelLimitWait`.
  - `TestTheDailyVolumeLimitHolds`.
  - `TestABulkRoleGrantRaisesOneRequestPerDeviceAndChannel`.
- [ ] **Step 2: Run them and see them fail:** `go test ./internal/api ./internal/ds ./internal/store -run 'Request|Claim|Signalled|BulkRole' -count=1`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus `go test ./... -count=1` (also on `DILLA_TEST_PG`).
- [ ] **Step 5: Commit:** `api: history requests raised on joining, signalled to sharers, claimed by one`.

### Task 21: Server: the fingerprint route, upload class 2, and history blobs

**Files:**
- Modify:
  - `internal/ds/message.go:40` (class 2);
  - `internal/api` PostPolicy (`CheckTx`): class 2 needs `share_history` in the channel and an unexpired claim by
    this device in this group; it is never slowed; it spends the claim's daily volume;
  - the routes for `POST /v1/groups/{id}/message` and its decode;
  - `internal/api/blobs.go` (the history-blob `PUT`);
  - `internal/api/history_requests.go` (fingerprints);
  - `protocol/02` § Upload class;
  - `protocol/09` § History and § Blobs.
- Test: `internal/api/history_requests_test.go`, `internal/ds/message_test.go`, `internal/api/blobs_test.go`.

**Interfaces:**
- **Class 2** (a history envelope):
  - From a device without a live claim in the group: `403 E_FORBIDDEN`.
  - Relayed as class 2 in `message.ct` and in rows. `PutFingerprint` records it like any other upload.
- `GET /v1/history/requests/{id}/fingerprints?group=<hex>&from=<seq>&limit=<n≤1000>` (the joiner device of a claimed
  or done request only; `404` otherwise):
  - answers `[[seq, epoch, uploader_device, C, T, recv_ts]]` for `group` (a group of the request's channel);
  - only rows with `recv_ts ≥ join time − depth` (all for −1);
  - never rows after the request's `join_epoch` commit.
- `PUT /v1/channels/{id}/history-blobs/{blob_id}` (the claimant of an open claim in that channel, `?request=<hex>`):
  - stores a confirmed reference that expires after 30 days;
  - it is not counted against `blobs.quota_bytes_per_user` but against the claim's volume;
  - each part is at most `blobs.max_blob_bytes`.
  The joiner reads it through the normal `GET …/blobs/{blob_id}` (`read_history`).

- [ ] **Step 1: Write the failing tests:**
  - `TestClassTwoNeedsALiveClaim`.
  - `TestClassTwoIsRelayedAsTwo`.
  - `TestOnlyTheJoinerReadsFingerprints`.
  - `TestFingerprintsStopAtTheDepth`.
  - `TestFingerprintsOutliveTheCiphertext`.
  - `TestAHistoryBlobExpiresAfterThirtyDays`.
  - `TestAHistoryBlobNeedsTheClaim`.
- [ ] **Step 2: Run them and see them fail:** `go test ./internal/api ./internal/ds -run 'ClassTwo|Fingerprints|HistoryBlob' -count=1`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus `go test ./... -count=1`.
- [ ] **Step 5: Commit:** `api: serve fingerprints to the joiner, accept history envelopes from the claimant`.

### Task 22: Core: envelope types 7 and 8, vectors, and invisible to members

**Files:**
- Modify:
  - `core/dilla-core/src/envelope/mod.rs` (`EnvelopeType` 48-81, the limits, decode 265, validate 413);
  - `core/dilla-core/src/client/sync.rs:31` (`class_lies`: class 2 iff type 7; type 8 is class 1);
  - `core/dilla-core/src/client/wire.rs:490` (class 2 accepted);
  - `messages.rs` (`timeline`, `activity`, `mentions` and search exclude types 7 and 8; no notification);
  - `fold.rs` (types 7 and 8 never fold);
  - `clients/desktop/dilla-client/src/gateway/frames.rs:423` (class 2);
  - `core/dilla-bot-core`: the Bot ignores both types;
  - `protocol/04` (§ Envelope types and limits, § Vectors);
  - `protocol/vectors/envelope.json` (via `npm run vectors`).
- Test: the `envelope/mod.rs` unit tests, `core/dilla-core/tests/client_history.rs` (new), `tests/vectors_native.rs`.

**Interfaces:**
- `History = 7`:
  - `reply_to` and `thread_id` are null and previews are empty;
  - `attachments` holds 1–10 parts, each with `mime = "application/vnd.dilla.history"` and `name = ""`;
  - the body is ASCII, at most 160 bytes: `"v1 <request_id hex32> <joiner_device hex32> <group_id hex32> <lo_seq>
    <hi_seq> <entries>"`.
- `HistoryOptIn = 8`: `reply_to` and `thread_id` are null; no attachments or previews; the body is `"on"` or `"off"`.
- A body of the wrong form is `E_ENVELOPE_SHAPE`.
- `pub fn history_opt_ins(&self, group_id: &[u8; 16]) -> Result<Vec<u8>, ClientError>` answers `[[user_id, on(bool),
  seq]]`: the latest type 8 per sender user, by `seq`.

- [ ] **Step 1: Write the failing tests:**
  - Envelope units: a type-7 and a type-8 round trip; a type 7 with `reply_to` set, with 11 parts, or with a malformed
    body is refused.
  - `a_history_envelope_is_invisible_to_old_members` (Review Focus 4): a member receives a type 7. Then `timeline`,
    `activity` (unread 0, mentions 0), `mentions` and search do not show it.
  - `a_class_two_row_that_is_not_type_seven_is_dropped`.
  - `the_latest_opt_in_per_member_wins`.
  - The vectors gain two cases and two rejects.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-core --all-features --test client_history --locked`
  and `--lib envelope`.
- [ ] **Step 3: Implement.** Regenerate the vectors and explain every diff in the commit body.
- [ ] **Step 4: Run and see them pass,** plus `--test vectors_native`, `--test client_unread`, `--test client_search`
  and `cargo test -p dilla-bot-core --locked`.
- [ ] **Step 5: Commit:** `core: history and history opt-in envelopes, which members never see`.

### Task 23: Core: building a bundle (the sharer)

**Files:**
- Create: `core/dilla-core/src/client/history.rs`.
- Modify: `client/mod.rs`; `protocol/01` (§ Joining: history after the join); `protocol/06` (the bundle format, beside
  the archive's).
- Test: `core/dilla-core/tests/client_history.rs`.

**Interfaces:**
- Bundle plaintext: `[v=1, request_id, channel_id, entries]`, where each entry is T12's entry layout.
- Sealed with `crate::attachment::seal_blob` under a fresh key and nonce. The plaintext is split into parts of at most
  `max_part` bytes, each part sealed with its own key and nonce. Parts are carried as the type-7 attachments.
- `pub fn history_bundle_build(&mut self, request_id: &[u8; 16], channel_groups: &[u8], depth_days: i64, now: u64,
  max_part: u64) -> Result<Vec<u8>, ClientError>` answers `[[part_stored, blob_id, key, nonce, size]…], lo, hi,
  entries]`. It:
  - takes rows of the channel's groups with `recv_ts ≥ now − depth`, newest first;
  - stops at **10 000 entries or 64 MiB** of plaintext;
  - leaves out purged rows (`app_purges`), deleted rows, types 7 and 8, and rows not `STATUS_OK`;
  - keeps edits, deletes, reactions and pins as their own entries;
  - keeps a shared row's original provenance and `shared_by` (re-sharing keeps the original provenance).
- `pub fn history_envelope(&mut self, group_id: &[u8; 16], request_id: &[u8; 16], joiner_device: &[u8; 16], built:
  &[u8]) -> Result<Vec<u8>, ClientError>` queues the type 7 in the outbox. `send_encrypt` and `send_confirm` handle
  it, and the client uploads it as class 2.

- [ ] **Step 1: Write the failing tests:**
  - `a_bundle_stops_at_ten_thousand_entries`.
  - `a_bundle_stops_at_sixty_four_mebibytes`.
  - `a_bundle_keeps_only_the_depth`.
  - `purged_and_deleted_messages_are_left_out`.
  - `edits_and_deletes_travel_as_their_own_entries`.
  - `a_reshared_row_keeps_its_original_sharer`.
  - `parts_never_exceed_the_blob_limit`.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-core --all-features --test client_history --locked`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus `--lib`.
- [ ] **Step 5: Commit:** `core: build a capped, depth-bounded history bundle from the local store`.

### Task 24: Core: verifying and importing a bundle (the joiner)

**Files:**
- Modify: `history.rs`, `messages.rs` (the T13 rank, provenance 2), `trust.rs`, `protocol/04` § Franking (the joiner's
  check), and `protocol/08` (decision 8's residual: a dishonest server can admit a real person who should not have
  access).
- Test: `core/dilla-core/tests/client_history.rs`.

**Interfaces:**
- `pub fn history_offer(&self, group_id: &[u8; 16], seq: u64) -> Result<Vec<u8>, ClientError>` decodes a held type 7
  and answers `[request_id, joiner_device, lo, hi, total_size, parts…, sender_user, sender_device]`. The client uses it
  to decide before downloading.
- `pub fn history_import(&mut self, request_id: &[u8; 16], sharer_user: &[u8; 16], parts: &[u8], fingerprints: &[u8])
  -> Result<Vec<u8>, ClientError>` answers `[imported, dropped, gaps[[group_id, lo, hi]…]]`. For each entry:
  - the strict envelope decode;
  - recompute `C`: it must equal the row's `C`;
  - `sender_device`, `epoch` and `recv_ts` must equal the row's (decision 11);
  - `sender_device` must be in `sender_user`'s signed device-list history;
  - insert with `provenance = 2` and `shared_by = sharer_user` (or the entry's own provenance when it is already 2),
    using the T13 rank;
  - refold.
  A fingerprint row with no matching entry, inside `[lo, hi]`, becomes a gap. A gap is stored as `app_history_gaps(group_id, lo, hi)`
  and answered by `timeline` as a gap row.

- [ ] **Step 1: Write the failing tests:**
  - `an_altered_body_is_dropped` (Review Focus 2).
  - `a_reattributed_entry_is_dropped` (Review Focus 2).
  - `a_redated_entry_is_dropped` (Review Focus 2).
  - `a_sender_device_outside_the_list_history_is_dropped`.
  - `a_live_row_beats_a_shared_copy_of_the_same_seq` (Review Focus 4).
  - `withheld_messages_become_a_gap`.
  - `two_partial_imports_merge_by_seq`.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-core --all-features --test client_history --locked`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus `--test client_fold`, `--test client_trust` and `--lib`.
- [ ] **Step 5: Commit:** `core: import shared history only where every fingerprint matches`.

### Task 25: Client: the sharer

**Files:**
- Create:
  - `clients/desktop/dilla-client/src/features/history/{mod,share}.rs`;
  - `clients/desktop/dilla-client/tests/history.rs` (real server).
- Modify: `gateway/frames.rs` (op 22), `http/routes.rs` (the T19–T21 routes), and `client.rs` (start on ready).

**Interfaces:**
- On op 22, and on ready via `GET /v1/history/requests`, check eligibility in this order. Any "no" drops the request
  silently, with an outcome code in diagnostics only:
  1. this device's user holds `share_history` in the channel (the role view);
  2. the joiner device is listed and unrevoked in the joiner's signed device list (`trusted_device_list`);
  3. the joiner's trust state is neither pending nor changed-key (Jonas decision 2);
  4. the policy depth is not 0;
  5. in a DM or group DM, `history_opt_ins` shows `on` for every current member's user, and in a 1:1 DM either
     member may share;
  6. this device holds rows inside the depth.
- Then:
  - claim;
  - build;
  - `PUT` each part as a history blob;
  - re-check 5 (a withdrawal stops a share not yet sent);
  - send the type 7 after the joiner's join epoch;
  - `POST …/done`.
- On `429`, wait for the next signal or the ready pass. There is no sleep loop.

- [ ] **Step 1: Write the failing tests** (real server):
  - `a_moderator_shares_thirty_days_with_a_newcomer`.
  - `a_device_missing_from_the_signed_list_gets_nothing` (Review Focus 1).
  - `a_changed_key_joiner_gets_nothing` (Review Focus 1).
  - `a_withdrawn_opt_in_stops_an_unsent_share` (Review Focus 1).
  - `a_member_without_share_history_never_claims`.
  - `a_policy_of_off_shares_nothing`.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-client --test history --locked`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus `--lib` and `--test messages`.
- [ ] **Step 5: Commit:** `client: answer a newcomer's history request when every check passes`.

### Task 26: Client: the joiner

**Files:**
- Create: `features/history/receive.rs`.
- Modify: the `sync` apply path (a held type 7 naming this device triggers the joiner), and `state/messages.rs`
  (shared rows, gap rows).
- Test: `clients/desktop/dilla-client/tests/history.rs`.

**Interfaces:**
- On a type 7 whose body names this device, run these steps in order:
  1. `GET …/requests/{id}`. The envelope's MLS sender must be the claimant device, else it is ignored.
  2. `history_offer`. A `total_size` over 64 MiB plus the per-part overhead is refused before any download.
  3. Download the parts and fetch the fingerprints page by page.
  4. `history_import`.
- A newer claimant's envelope supersedes an unfinished one, and the imports merge by seq.
- Requests are queued one at a time per device.

- [ ] **Step 1: Write the failing tests:**
  - `an_envelope_from_a_non_claimant_is_ignored` (Review Focus 2).
  - `an_oversized_offer_is_refused_before_download`.
  - `a_replacement_claimants_bundle_completes_the_import`.
  - `a_newcomer_sees_history_labelled_with_its_sharer` (end to end, with T25).
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-client --test history --locked`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus `--lib`.
- [ ] **Step 5: Commit:** `client: receive, verify and import shared history`.

### Task 27: Strings for wave 4

- [ ] **Step 1:** add these keys:
  - `history.sharedBy` "Shared by {name}";
  - `history.gap` "Some earlier messages weren’t shared";
  - `history.loading` "Getting earlier messages…";
  - `history.setting` "History for new members";
  - `history.setting.off` "Off";
  - `history.setting.7` "Last 7 days";
  - `history.setting.30` "Last 30 days";
  - `history.setting.all` "All";
  - `history.setting.hint` "New members see this much history, checked against the server’s fingerprints.";
  - `perm.shareHistory` "Share history";
  - `perm.shareHistory.hint` "Their devices can send a channel’s history to new members.";
  - `history.dmOptIn` "Share this conversation’s history with people added later";
  - `history.dmOptIn.hint` "History is shared only if everyone here turns this on.";
  - `history.optInOn` "{name} turned on sharing history";
  - `history.optInOff` "{name} turned off sharing history".
  Then the strings test.
- [ ] **Step 2: Commit:** `desktop: strings for shared history`.

### Task 28: Desktop: the channel setting, the permission row and the DM opt-in

**Files:**
- Modify:
  - `screens/server_settings/model.rs` and its channel body (the history setting);
  - the role editor's permission list via `features/server_admin.rs:580` (a `history` group with `share_history`);
  - `screens/dms/home.rs` (the opt-in switch in a DM's details; it sends a type 8);
  - `dilla-client` `features/dms.rs` (`set_history_opt_in(on)`).
- Test: unit tests; `tests/server_settings.rs` (golden `server-settings/channel-history`), `tests/dms.rs`.

- [ ] **Step 1: Write the failing tests:**
  - `the_channel_setting_offers_four_depths`.
  - `the_role_editor_lists_share_history`.
  - `turning_the_dm_opt_in_on_sends_one_envelope`.
  - The golden.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-desktop --lib --locked screens::`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus the automation tests `--test server_settings` and `--test dms`.
- [ ] **Step 5: Commit:** `desktop: set a channel’s history, grant share history, opt a DM in`.

### Task 29: Desktop: the "shared by" label and the gap marker

**Files:** `screens/messages/ui.rs` and `body.rs` (a subtle `history.sharedBy` caption in the muted token under the
author line; lower-trust styling for shared rows), `screens/timeline.rs` (the gap row), `read_aloud.rs` (the screen
reader announces "Shared by").
- Test: unit tests; `tests/messages.rs` (golden `messages/shared-history`).

- [ ] **Step 1: Write the failing tests:**
  - `a_shared_row_names_its_sharer`.
  - `a_live_row_has_no_label`.
  - `a_gap_row_sits_between_the_ranges`.
  - `the_label_is_read_aloud`.
  - `an_attachment_past_its_retention_shows_unavailable` (attachments are referenced, not copied).
  - The golden.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-desktop --lib --locked screens::messages`.
- [ ] **Step 3: Implement.** Bless only the new golden.
- [ ] **Step 4: Run and see them pass,** plus the automation test `--test messages`.
- [ ] **Step 5: Commit:** `desktop: label shared history and mark what wasn’t shared`.

### Task 30: Wave 4 docs, notes, review, ci:local and push (controller)

- [ ] **Step 1 (haiku), protocol:** check that 01, 02, 04, 06, 08 and 09 carry their task changes. `07` carries the
  wire-7 row and the compatibility paragraph. Run `npm run vectors` clean.
- [ ] **Step 2 (haiku), user docs:**
  - `docs/user/getting-started.md`: history for new members (the setting, the label, gaps, who shares), the DM
    opt-in;
  - the permissions list gains Share history;
  - `README.md`;
  - the shots `messages/shared-history` and `server-settings/channel-history`.
- [ ] **Step 3:** write `docs/deploy/releases/v0.1.0-gpui13.md`. Its **Before you upgrade**:
  - **wire 7: every desktop and the Bot must update;**
  - migration 00062, with the `mls_app_messages` rebuild time;
  - the new config keys;
  - an older admin client drops `share_history` when it saves a role.
- [ ] **Step 4: Whole-branch review** (opus) with every Review Focus line, then one fix wave. Run `ci:local`, then
  push.
- [ ] **Needs Jonas:**
  1. Give a second account a role that opens a channel while a moderator's app is open. Within a minute it sees the
     last 30 days, labelled "Shared by …".
  2. Do it again with every moderator offline. The newcomer sees "Getting earlier messages…", and history arrives
     when a moderator opens the app.
  3. Set the channel to Off and repeat. Nothing is shared.
  4. Confirm the label and gap styling (a design call).

---

## Jonas's decisions on this plan (2026-12-03)

1. **Keybindings:** "Sync them". `keys.mute`, `keys.deafen` and `voice.pttChord` sync with the other keybindings; the
   last device to change them wins everywhere (this supersedes the 2026-11-30 per-device ruling for these three).
2. **Joiner trust (decision 8):** "Refuse pending/changed keys only". A sharer refuses a joiner whose identity is
   pending or has changed; a never-compared joiner still receives history.
3. **Existing channels' depth:** "30 days like new ones". Channels that exist at upgrade start at 30 days. The release
   notes and the admin docs say so plainly.
4. **`share_history` default:** "Owners/admins only". New communities do not grant it to `@everyone`.
5. **Wire 7:** "Yes, forced update at wave 4". Wave 4 ships as wire 7 and older apps are told to update; waves 1–3 stay
   compatible.

## Spec gaps found (resolved in the plan, for the controller to confirm)

- **There is no wire minor.** Wave 4 bumps `wire_version` from 6 to 7, which forces every desktop and the Bot to update
  (07 § Negotiation's current policy). An alpha core refuses a class-2 row as a shape error for the whole page, so a
  softer rollout would freeze groups.
- **The trigger.** Decision text names the external join only. A device offline at the grant enters by the instance's
  Add and a Welcome, so T20 hooks every commit that adds a leaf.
- **Fingerprint retention.** Decision 6 says "until the message is deleted". The controller's call keeps the row on
  delete, and the plan follows the call.
- **`06`'s manifest is SSK-signed.** Decision 10 forbids keeping `SSK_priv`, so the archive moves to device-signed v2.
  T12 adds a vouching rule, so that a revoked device's earlier chunks survive and its later ones do not.
- **"Native devices."** The desktop enrols browser-tier credentials, so the custody fix (T3) is phrased by what a
  device keeps, not by tier.
- **`read_history`.** The spec does not mention the joiner's `read_history`. The anti-goal ("history reaching anyone
  the access rules don't admit") requires it, so T20 and T25 check it.
- **Bots.** The spec is silent on the managed Bot: it is never a joiner, and never a sharer.
- **The kind-1 state object already carries pins.** The verifications section (kind 7) is the sync path, and kind 1
  is left as the restore-time seed.
- **`GET /v1/backups` must keep its two-kind shape** for alpha clients, hence the new index route.
- **Group DM membership is fixed in the desktop UI** (batch 4). The server allows adding people, so wave 4's DM opt-in
  works at the API level. Adding people from the UI stays follow-up 5.
- **The history-blob quota.** The spec does not say whose quota a bundle uses. The plan counts it against the
  per-sharer, per-channel daily volume and not the sharer's personal quota.
