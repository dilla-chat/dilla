# Server assets and the soundboard (wire 8, server v0.3.0, desktop alpha.37) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Anyone in a call of a server can press a short end-to-end encrypted sound that everyone in the call hears,
played by each client from its own cached copy. The sounds live in a new general server-assets store: a
server-wide MLS group of kind 4 that carries the keys, and community blob references that hold the ciphertext.

**Architecture:**
- **dillad** gets the assets group (kind 4) with instance-driven membership, community blob references with
  per-kind caps, two permission bits, and three upload classes. It enforces permission, mute, deafen, timeout, the
  cooldown and the caps without reading content.
- **The core** (`dilla-core`, which does no I/O) gets the asset envelope and play payload codecs, the per-community
  catalog with the receiver rules, snapshot bookkeeping, and play decryption in call groups. It decides; the caller
  carries the bytes.
- **dilla-client** wires it all: routes, engine hooks, timers, the add flow, the play gate, and the clip store in
  its encrypted store.
- **The desktop** writes the canonical clip, mixes plays into the call's `PlayoutSink`, and draws the button, the
  picker and the add dialog that the interface spec decides.

**Tech Stack:** Go (dillad, sqlc, Postgres and SQLite), Rust (`dilla-core`, `dilla-client`, `dilla-media`,
`dilla-desktop-ui`, `dilla-desktop` on GPUI), OpenMLS, TypeScript (`packages/protocol-vectors`, design and strings
sources with their Node generators).

**Spec:** `docs/superpowers/specs/2026-12-13-server-assets-and-soundboard-design.md` (binding, approved by Jonas
2026-12-13). The UI is decided by `docs/superpowers/specs/2026-12-12-soundboard-design.md`, with drawings
`docs/design/signal/voice-panel/soundboard.html` and `add-sound.html`. Where the interface spec says 5 s, the new
spec's 10 s wins. The evidence is in `.superpowers/sdd/soundboard-recon.md` and `soundboard-builder-check.md`.

Abbreviations:
- `C/` = `core/dilla-core/src/`
- `D/` = `clients/desktop/`
- `dc` = `D/dilla-client/src`
- `dd` = `D/dilla-desktop/src/screens`
- `ui` = `D/dilla-desktop-ui/src`
- `dm` = `D/dilla-media/src`

## Findings that shaped the plan

- **The core does no I/O** (`C/client/mod.rs:1`). Every HTTP call is in `dc`. So the receiver rules that need
  outside facts get them as inputs:
  - the reference list: `dc` fetches it and calls `asset_refs_ingest`;
  - the device-list history: `dc` fetches it and calls `asset_history_ingest`;
  - whether a row was live: `dc/sync/mod.rs` `Source::Frame` vs `CatchUp` (:3003);
  - the moderation list and the clock: `dc` state.
  - Play rules 1 to 4 run in `dc` (`soundboard::gate`). The core decrypts, checks the class and sender, and
    returns candidates.
- **Group kinds** have three Go copies (`internal/api/dschannels.go:25-34`, `internal/ds/ds.go:494-498`,
  `internal/api/bot_feed.go:924`) and one Rust enum (`C/mls/binding.rs:18`, `from_u64` :29 accepts 0 to 2).
  Kind is hard-coded in:
  - `row_kind` (`C/client/groups.rs:179`), `matches_row` (`C/client/mod.rs:363-376`), and the Welcome check
    (`groups.rs:890`);
  - `past_epoch_policy` (`C/mls/policy.rs:25`) and the testkit parser (`testkit/src/scenario/parse.rs:453`).
- **The unique index** `app_groups_by_target (target_id, kind)` (`C/client/schema.rs:899`) already gives one live
  kind-4 group per community, with `target_id` set to the community id.
- **Application messages** are hard-decoded as `Envelope` in `DillaGroup::process_message` (`C/mls/group.rs:700-718`),
  with aad set to the envelope commitment (`create_message` :641). Kind 4 and plays need a raw path.
- **Upload classes:**
  - `decodeUpload` refuses `c > 2` (`internal/api/messages.go:152`), and so does `ds.Upload` (`internal/ds/message.go:41`).
  - **Only class 2 is tied to text groups today.** `PostPolicy.check` returns early for every non-text group
    (`internal/api/postpolicy.go:96`).
  - Pairing groups (kind 2) may carry application messages.
  - Nothing advertises upload classes today: no `upload_classes` in `internal/api/instance.go` or
    `internal/gateway/codec.go`.
- **No batch Add exists on community join.** `materialiseJoiner` (`internal/api/private.go:282`) writes rows; human
  devices join channel groups by external commit. Adds happen only after a group's registration
  (`SyncRegisteredGroup` `private.go:146`, which returns early unless the kind is text or call, :151) and on role
  change.
- **Removes** run through `RemoveUserFromCommunityGroups` (`internal/api/membership.go:127`) on kick, leave and ban,
  through `RemoveRevokedDevices` (`internal/api/devicelists.go:64`) on revoke, and through the sweep
  `reconcileLeaves` (`internal/ds/reconcile.go:39`).
- **Archival retention** is the per-message `expires`, which nothing fills yet (`internal/ds/message.go:175-177`). So
  the kind-4 exemption is a guard and a test, not a behaviour change.
- **Heal close:** `closeUnhealedGroups` (`internal/ds/heal.go:994`).
- **`E_GROUP_EXISTS`** exists. `checkNoLiveGroup` (`internal/ds/registry.go:614-634`) finds the live group per
  (target, kind) under `lockTarget` (:644). So the community's assets group needs **no new column**: it is the live
  group with target = community id and kind 4.
- **Migrations** end at `00062_releases.sql` in both stores. The sqlc schema series ends at `055_releases.sql`.
  `internal/store/migration_sequence_test.go` (`TestMigrationsAreNumberedWithoutGaps`,
  `TestSchemaFilesAreNumberedWithoutGaps`) refuses any gap, so each migration takes the next number in the task
  order (pre-flight F1):
  - 00063 `wire8` (schema 056), Task 1;
  - 00064 `soundboard_bits` (schema 057) and 00065 `community_blob_refs` (schema 058), Task 5;
  - 00066 `assets_group_kind` (schema 059), Task 6;
  - 00067 `sound_upload_classes` (schema 060), Task 7.
- **Three database `CHECK`s refuse wire 8's values** (pre-flight F1, F4, F5):
  - `sessions.wire_version IN (0, 2, 3, 4, 5, 6, 7)` (`00061_history_requests.sql:6`, both stores);
  - `mls_groups.kind IN (0, 1, 2, 3)` (`00002_mls.sql`, both stores);
  - `mls_app_messages.class IN (0, 1, 2)` (`00061`, both stores).
  - `message_fingerprints.class` needs no change: only a text group (kind 0) writes a fingerprint
    (`internal/ds/message.go:190`), and classes 3 to 5 never go into one.
  - SQLite runs with `foreign_keys(ON)` (`internal/store/sqlite/open.go:53`), and nine tables reference
    `mls_groups`. Rebuilding `mls_groups` inside goose's transaction would cascade-delete their rows (Task 6).
- **Wire constants:**
  - Go: `internal/auth/session.go:1009`; the Bot's own `internal/bot/client/models.go:7`.
  - Rust: `C/lib.rs:36`, pinned by `core/dilla-core/tests/workspace_policy.rs:36`.
  - The client and the testkit (pre-flight F2): `dc/gateway/mod.rs:54` `WIRE_PREFERENCE` and its unit assert at
    :1184; `dc/http/routes.rs:406` `NEGOTIATE_OFFER`; `D/dilla-client/tests/gateway.rs:383,1148` and
    `tests/diagnostics.rs:36`; `D/dilla-desktop/src/fixture/diagnostics.rs:19` `WIRE`; `testkit/src/ds/remote.rs:34`.
  - About 40 Go test sites hard-code 7 (`RecordCapabilities(…, 7, 1, 1)`, `WireVersion: 7`); the list is in
    `.superpowers/sdd/2026-12-13-soundboard/preflight.md` § C.2.
  - The Bot's known codes are listed at `internal/bot/client/client.go:543`.
- **The WASI core:** the DS runs the core as `internal/mlswasi/testdata/dilla_core_wasi.wasm` (git-ignored), which Go
  tests read (`internal/ds/harness_test.go:784`, `internal/api/helpers_test.go:54`). The Go vector runner pins the
  suite list in `internal/mlswasi/vectors_test.go` and `testdata/vectors_suites.golden`.
- **`ApplyResult::decode`** (`dc/sync/timeline.rs:162`) requires exactly 6 elements (`arr(&v, 6)`), so a longer
  `group_apply` result breaks dilla-client (pre-flight F21).
- **Permissions:**
  - `perm.go:23-75,314`, `permbits.go`, and `bot/intake/authz.go:26-28`, which is stale at bits 0 to 25.
  - `everyoneRoleAllow` is at `communities.go:217`.
  - Desktop: `dc/features/roles.rs:24-57,71-241` and `server_admin.rs:60-93,539-596`; strings in `D/strings/perm.ts`.
  - The flow-09 count asserts are at `D/strings/strings.flow09.test.ts:18,43`.
  - `protocol/vectors/permissions.json` is hand-frozen from Go (vectors README :17).
- **Vectors:**
  - Generated by `packages/protocol-vectors` (`npm run vectors`).
  - Rust embeds them in `C/vectors/mod.rs` (:35, :89-93). `tests/vectors_native.rs` asserts 7 suites.
- **Synced settings:**
  - Today only `notify.*` prefixes (`C/client/account_record.rs:879`).
  - `setting_tier` (:1327) puts a key in tier 1 only through `known_mute` (:1291).
- **The playout sink:**
  - `PlayoutSink::push` caps a source's queue at 200 ms (`dm/playout.rs:44`), so a clip must be fed in real time,
    not pushed whole.
  - It has 16 slots (:46).
  - `Call` has no public sink accessor (`dm/room.rs:1054-1794`).
  - `dilla-media` has no `[features]` section and no recording test hook.
  - The desktop reaches the call through `MediaSession` commands (`dd/voice/session.rs:439`, `perform` :2197).
- **Decoding:**
  - `open_audio` (`dd/attachments/media.rs:123`) decodes MP3, OGG (Vorbis, Opus), WAV and FLAC to interleaved f32.
  - No resampler crate exists; `dm/devices.rs:1014` has a private linear one.
  - `ffmpeg` is installed with `libmp3lame`, `libvorbis`, `libopus` and `flac`; `sox` is not.
- **The speaking ring** comes from `speaking_set` (`dd/voice/session.rs:144`), passed to `Voice::set_speaking` at
  :1598, :1640 and :1651.
- **The action row** is in `dd/voice/panel.rs:602-628`. `action()` (:969) is hard-wired to `toggle_share`.
  `layout-grid` is already vendored (`D/design/icons.ts:510`).
- **Missing icons** of the 24: `upload`, `drum`, `zap`, `flame`, `star`, `heart`, `frown`, `trophy`, `thumbs-up`,
  `thumbs-down`, `clock`, `gift`, `bug`, `wind`, `disc`. The rest are vendored.
- **The clip store:** `dc/store.rs` is SQLite3 Multiple Ciphers keyed from the OS keychain. Decoded clips go there:
  the "encrypted at rest as the core's store is" of spec § 6, with no new cryptography.
- **Versions:**
  - Server tags end at `server-v0.2.2`, so this is **server-v0.3.0** (wire bump, new feature).
  - The desktop is `0.2.0-alpha.36` (`D/dilla-desktop/Cargo.toml:3`), so this is **0.2.0-alpha.37**.
  - Check both again in Task 12; take the next free ones if another release landed meanwhile.

## Global Constraints

- **Privacy and logging:**
  - Never log E2EE content, keys, ids, device names, paths or URLs.
  - dillad logs no name, icon, `asset_id`, `blob_id`, `play_id` or ciphertext, at any level. Errors name the route
    and the code only.
  - The desktop logs none of them either. Its log may name the community, as today.
  - No metric label or audit row carries an id. The audit row `sound.delete` names the actor and the uploader only.
- **Wire 8, one bump:**
  - `wire_version` goes 7 → 8 in Task 1, in one commit, consistently:
    - `internal/auth/session.go` `WireVersion`;
    - `internal/bot/client/models.go` `WireVersion`, made `= auth.WireVersion` if the import is allowed, else pinned
      equal by a test;
    - `C/lib.rs` `WIRE_VERSION` and `tests/workspace_policy.rs`;
    - the client's `WIRE_PREFERENCE` and `NEGOTIATE_OFFER`, the desktop fixture's `WIRE`, the testkit's
      `WIRE_VERSION`, and their tests;
    - every Go test that hard-codes 7, which uses `auth.WireVersion` instead;
    - migration 00063, so that sessions may record wire 8;
    - the protocol documents and one `07` row.
  - After Task 1, dillad and the client speak wire 8 to each other.
  - `e2ee_version` stays 1 and `media_version` stays 1.
  - Both release notes end with the line `Wire: 8`.
- **Ship together:** server and desktop ship in one release, as `docs/releases/server/0.3.0.md` and
  `docs/releases/desktop/0.2.0-alpha.37.md`. Check `git tag -l 'server-v*'` and `D/dilla-desktop/Cargo.toml` first.
- **Docs:** the user docs (`docs/user/`) and the README "What works today" are updated in Task 12.
- **Fixtures:** every seeded test fixture must be reachable from the shipping client. Reviews start from an empty
  instance.
- **Removal and the tile menu (Jonas, 2026-12-13).**
  - Removal is built end to end: the protocol, the client API (Task 8), and Jonas's tile menu and confirm dialog
    (Task 10, with its exact copy).
  - Renaming a sound and changing its icon are not built at all. Both are follow-ups for Jonas (end of plan).
- **Limits** (spec § Limits), copied exactly:

  | limit | value |
  |---|---|
  | clip length | at most 10 s (10 000 ms, 480 000 samples at 48 kHz) |
  | stored ciphertext | at most 2 097 152 bytes |
  | picked file | at most 50 MB and 10 minutes decoded |
  | sounds per server | 48 live references |
  | name | 1 to 24 Unicode scalar values after NFC and trimming, at most 96 bytes, no control characters, unique after NFC, trim and case folding |
  | icon | at most 32 bytes |
  | input formats | MP3, OGG (Vorbis or Opus), WAV, FLAC |

- **Numbers that are frozen:**
  - group kind `assets` = 4;
  - asset kind 0 = sound;
  - upload classes 3 (play), 4 (stop) and 5 (asset message);
  - bits 27 `manage_sounds` and 28 `use_soundboard`, giving `PermAll = 1<<29 - 1` = 536870911;
  - the migration ORs in `402653184`;
  - `aad = "dilla sound v1"` (the sound blob's AES-GCM);
  - the signature context `"dilla asset v1"`;
  - the MLS `authenticated_data` of a kind-4 application message, `"dilla asset v1"`, and of a play or stop,
    `"dilla play v1"`;
  - migrations 00063 (wire 8), 00064 (bits), 00065 (references), 00066 (group kind 4) and 00067 (classes 3 to 5);
  - envelope `v` = 1 and play `v` = 1;
  - a snapshot part holds at most 48 records, and `parts` is at most 64.
- **Timings:**
  - DS cooldown 3 s;
  - receiver cooldown 2.5 s;
  - play freshness 5 s;
  - joiner request 30 s;
  - answer backoff 0 to 5 s;
  - repeat request at most once a minute;
  - re-announce wait 0 to 10 s;
  - unsent-add deadline 24 h;
  - a reference missing its entry for 60 s triggers a request;
  - stops: 10 per 10 s per user;
  - class 5: 60 a minute per user;
  - prefetch at most 4 at a time.
- **Tests:**
  - **Go:** `GOTMPDIR=/var/tmp/dci-1000 go test ./internal/...`, narrowed per task.
  - **Rust:** `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo …`, one cargo command at a time, with `--locked`.
  - **Tests backed by dillad:** run with `--ignored` and `DILLA_E2E_HOST_DATA_ROOT=/var/tmp/dci-1000/dw`.
  - **After any Go change, before them:** `go build -tags dilla_testhost -o target/dilla-testhost ./cmd/dilla-testhost`.
  - **After any core change, before Go tests or dillad-backed tests (the WASI rebuild):**
    1. `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo build -p dilla-core-wasi --target wasm32-wasip1 --release --locked`;
    2. `cp target/wasm32-wasip1/release/dilla_core_wasi.wasm internal/mlswasi/testdata/dilla_core_wasi.wasm`, where
       the Go tests read it;
    3. then the test host build above.

    Dillad-backed tests also get `DILLA_TESTHOST=$PWD/target/dilla-testhost` and
    `DILLA_CORE_WASI=$PWD/target/wasm32-wasip1/release/dilla_core_wasi.wasm`, as `ci:local` sets them.
  - **Red until Task 12:** `npm run check:release-notes`, and so `npm run ci:local`, fail from Task 1 until Task 12
    writes the `Wire: 8` notes. No task before 12 pushes, and no task gate before 12 runs either; each gate runs its
    own narrower commands.
  - **GPUI click tests on animated elements:** set reduced motion (`cx.set_reduce_motion(true)`), because the test
    executor clock never advances.
- **Cargo and disk:**
  - never `cargo clean`;
  - `npm run target:cap` after each task;
  - `df -h /home` before `npm run ci:local`.
- **Generated files:**
  - Edit `D/design/icons.ts`, `D/design/tokens.ts` and `D/strings/*.ts`, then run `node scripts/gen-gpui-tokens.mjs`
    and `node scripts/gen-gpui-strings.mjs`.
  - Never hand-edit `ui/tokens.rs`, `ui/icon_names.rs`, `ui/assets/icons/*.svg`, `D/dilla-desktop/src/strings.rs`,
    sqlc output (`pgdb/`, `sqlitedb/`) or `protocol/vectors/*.json` except `permissions.json`.
  - Every generator's `--check` passes.
- **Socket routes:** the asset routes and the assets-group route stay on HTTP like the channel blob routes (Task 1
  fix round 1 ruling): each goes in `HTTP_ONLY_ROUTES` in `protocol/socket-routes.ts` beside the channel blob routes
  when its handler is registered, and `scripts/check-socket-routes.mjs` passes.
- **Layout:**
  - No `px(<digit>)` in `D/dilla-desktop/src/screens/`. The guard is `no_window_coordinates_in_screens`
    (`D/parity/tests/screen.rs:792`). Never raise `screens-px-baseline.txt`.
  - New metrics are named constants.
- **Strings:** the spec's copy, exactly. New keys go in a new `D/strings/soundboard.ts`, spread into `en.ts`.
- **Scope:** never touch anything outside `~/Repositories/dilla`.
- **Git:**
  - stage with `git add <paths>`, then `git commit -s --only <paths> -F <msgfile>`;
  - never `git add -A`, never stash, no `&&` or `;` chains;
  - plain user-facing subjects, in the style of `git log`;
  - every message ends with:
    `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`
    `Claude-Session: https://claude.ai/code/session_012Nny5K2B969mk49QX3XSXG`
- **Before the push:** `npm run ci:local` is green (it can be from Task 12 on; see Tests). Do not commit this plan's
  execution notes into the spec.
- **Order:** the tasks run one after another in this worktree: the protocol (1), then the core (2 to 4), then the
  server's enforcement (5 to 7), then the client and the UI (8 to 11), then the release (12).
- **Tiers:**
  - **opus** implementer and opus review: tasks touching E2EE, authz or protocol (1 to 8 and 11), and the UI
    layout (10);
  - **sonnet** implementer with an **opus** review: Task 9 (the feeder lifecycle and the public `dilla-media`
    changes);
  - **sonnet:** the code half of 12;
  - **haiku:** the docs half of 12.

## Rulings (where the spec meets the code)

- **R1: Who decides what.** The core decides everything that needs only group state:
  - decoding;
  - the signature check, against device-list history it is handed;
  - binding to the reference list it is handed;
  - one entry per `blob_id`;
  - completeness;
  - which snapshot, request or re-announce is due;
  - a play's class, op and non-Bot sender.

  `dc` decides what needs facts the core never sees:
  - live vs backfill (play rule 1);
  - the clock offset (rule 2);
  - the moderation list (rule 3);
  - the per-sender receive cooldown (rule 4);
  - having a validated cached clip (rule 5).

  This is the spec's "core API the desktop calls", left to the builder.
- **R2: The class table covers kinds 0, 1 and 4.**
  - Pairing groups (kind 2) keep today's classes 0 to 2 unchecked, since the spec's table does not name them.
  - **This deviates on purpose from the spec's class table**, which reads "text only" for every group but call and
    assets groups. Device pairing sends application messages in kind-2 groups, and must not break (pre-flight F25,
    controller ruling). The spec gets a one-line erratum for Jonas.
  - Classes 0, 1 and 2 into a call group become `403 E_FORBIDDEN`. No client sends them today. Task 7 greps the Bot
    and the core to confirm it.
- **R3: Advertising classes.** The spec says "`GET /v1/instance` and `hello` advertise the new list" without a
  shape. Each gains one last element `upload_classes`: `[[group_kind(uint), [class(uint), …]], …]`, set to
  `[[0,[0,1,2]],[1,[3,4]],[2,[0,1,2]],[4,[5]]]`. It is documented in `02` and `09` in Task 1. A client reads it only
  as information.
- **R4: Joining follows today's channel pattern.**
  - The instance proposes Adds only after the assets group's registration (`SyncRegisteredGroup` gains kind 4) and
    never on a single join.
  - A member who joins the community, or a newly enrolled device, joins by external commit, like its channel groups.
  - Removes use the existing paths, extended to kind 4.
  - Spec § 1 allows both ("proposes an `Add` … or an online device joins by external commit").
- **R5: The role-snapshot check.** Spec § 1's "a client's role snapshot check for an external sender's `Add`" has
  nothing to change: the core does not check external Adds against roles today (`C/mls/policy.rs:94-97`). Task 2
  adds a test that an external Add into kind 4 is accepted on the credential, as for text groups.
- **R6: Go and the vectors.** The DS reads no asset content, so Go checks only the kind-4 binding vector (through
  `decodeBinding`). Rust checks every new vector. TypeScript generates them.
- **R7: Migrations.** One per piece, in the task that first needs it, numbered without gaps (see Findings):
  - 00063 `wire8` (Task 1): `sessions.wire_version` admits 8.
  - 00064 `soundboard_bits` (Task 5): the `@everyone` bits only. The spec calls this migration "00063"; it moves to
    00064 because Task 1 needs 00063 first and the gap test refuses a hole. The content is the spec's, unchanged.
  - 00065 `community_blob_refs` (Task 5).
  - 00066 `assets_group_kind` (Task 6): `mls_groups.kind` admits 4.
  - 00067 `sound_upload_classes` (Task 7): `mls_app_messages.class` admits 3, 4 and 5.
  - The assets group needs no column (see Findings).
- **R11: The name's byte limit** applies to the raw wire `tstr`, before NFC; the scalar limit applies after NFC and
  trimming. So a name of 24 scalars after NFC but 97 raw bytes (decomposed sequences) is refused (pre-flight F20).
- **R12: The play mark is undone if the upload fails.** `CheckPlay` reserves `lastPlay` under `soundMu`, so two
  devices cannot both pass; it returns an `undo` that the upload path calls when the upload's transaction does not
  commit. Only an accepted, stored class-3 upload keeps the mark (spec § 5; pre-flight F24).
- **R8: The clip store.**
  - Decrypted, validated clips are kept as PCM in a new table of `dc/store.rs`'s encrypted store, keyed by
    `asset_id`.
  - A decoded copy is held in memory only for the community of the live call.
  - Leaving a community deletes its catalog and clips (Review Focus 5).
- **R9: Preview needs a call.** The picker exists only in a call, so preview always has the call's sink, as source
  `sound:preview` in group `soundboard`. Preview is local: it sends no play. Task 9 produces it as
  `Player::preview` and `Player::stop_preview` (pre-flight F13).
- **R10: Feeding the sink.** A sound is fed to `PlayoutSink` in 10 ms frames by a feeder on the media session's
  loop, so that the 200 ms queue cap never truncates it. Replace calls `remove(source)`, then feeds the new clip.
  Stop calls `remove(source)`.

## Review Focus

1. **A picked file that is silent, or shorter than 10 ms, or clips at full scale.** Expected:
   - levelling never divides by zero or produces NaN;
   - a silent file stays silent and is still added;
   - a loud file is never louder than the target after levelling;
   - a selection under 10 ms is refused like an unreadable file.

   *(Task 9 `levelling_handles_silence_and_full_scale_and_tiny_selections`.)*
2. **Names that look equal and names at the byte limit.** Expected:
   - "Tada", "tada " and the composed and decomposed forms of "Ä" collide;
   - 24 four-byte emoji (96 bytes) are accepted;
   - a 25th scalar value, a 97th byte or a control character is refused, by the dialog and by receivers.

   *(Task 2 `sound_meta_limits_count_scalars_after_nfc`, Task 10 `the_name_check_folds_case_and_nfc`.)*
3. **Leaving the call, or moving to another server's call, while a sound plays or a press is in flight.** Expected:
   - the sound stops at once;
   - no feeder outlives its call;
   - a `200` that arrives after the leave starts nothing;
   - the next call does not hear the old sound.

   *(Task 9 `leaving_the_call_stops_every_sound_and_its_feeder`.)*
4. **"Use soundboard" denied, or a server mute arriving, while the picker is open.** Expected:
   - on the op 54 re-read the tiles turn disabled with "You can't play sounds in this channel.";
   - a press already sent shows its `403` line;
   - held-down Enter in the grid sends one play, not a burst.

   *(Task 10 `a_denied_overwrite_while_open_disables_the_tiles`, `a_held_enter_sends_one_play`.)*
5. **Leaving or being removed from a server.** Expected:
   - that server's catalog, cached clips and favourites keys are dropped from this device's store;
   - no playback is possible from them afterwards.

   *(Task 8 `leaving_a_community_drops_its_catalog_and_clips`.)*

---

### Task 1: The protocol, the vectors and wire 8 (opus · protocol)

**Files:**
- Protocol documents:
  - `protocol/01-groups.md`: § Group kinds, binding rule 1, past epoch, member proposals, and the kind-4 joining and
    leaving.
  - `protocol/02-delivery-service.md`: § Upload class table, invariant 4's kind-4 rule, § Retention (the kind-4
    exemption), § Errors (`E_ASSET_LIMIT` 409), hello `upload_classes` (R3), the testkit DSL (`kind=assets`).
  - `protocol/03-identity.md`: the asset-record exception to "a revoked device's messages are final" (spec § 3,
    "Add-time key validity").
  - `protocol/04-envelope-and-franking.md`: new § Asset envelope and § Play payload (spec § 3, § 5, verbatim CDDL).
    Both sections also state the MLS `authenticated_data`: `"dilla asset v1"` on every kind-4 application message
    and `"dilla play v1"` on every play and stop, and that the name's 96-byte limit applies to the raw `tstr` (R11)
    (pre-flight F19, F20).
  - `protocol/06-backup-archive.md`: § Section bodies gains the `soundboard.fav.` prefix, in the tier of keys naming a channel or community the device knows.
  - `protocol/07-versioning.md`: the wire-8 row (exact text below), the "currently 8" lines, and the frozen list,
    which names both aad strings.
  - `protocol/08-threat-model.md`: § Residual trust gains what the instance learns (spec § Constraints, Privacy) and
    the backdating trade-off (spec § 3).
  - `protocol/09-http-api.md`: the assets routes, the assets-group route, bits 27 and 28, `GET /v1/instance`
    `upload_classes`.
- Vectors:
  - `packages/protocol-vectors/src/assets.ts` (new), with `assets.test.ts`;
  - `packages/protocol-vectors/src/generate.ts`;
  - generated `protocol/vectors/assets.json`;
  - `protocol/vectors/README.md` (one row).
- Wire constants:
  - `internal/auth/session.go:1005-1009`, `internal/bot/client/models.go:7`;
  - `C/lib.rs:36`, `core/dilla-core/tests/workspace_policy.rs:36`;
  - the comments at `C/client/wire.rs:31,937`.
- The client, the desktop fixture and the testkit at 8 (pre-flight F2):
  - `dc/gateway/mod.rs:54` `WIRE_PREFERENCE = &[8]`, and its unit assert at :1184;
  - `dc/http/routes.rs:406` `NEGOTIATE_OFFER = (8, 1, 1)`;
  - `D/dilla-client/tests/gateway.rs:383,1148` and `D/dilla-client/tests/diagnostics.rs:36`;
  - `D/dilla-desktop/src/fixture/diagnostics.rs:19` `WIRE`;
  - `testkit/src/ds/remote.rs:34` `WIRE_VERSION`.
- Go tests that hard-code wire 7 (pre-flight F3; the full list is in `preflight.md` § C.2): each literal becomes
  `auth.WireVersion` (or `8` where the package cannot import `auth`). They are in `internal/api`, `internal/auth`,
  `internal/bot/{client,gatewayclient,service}`, `internal/ds`, `internal/gateway`, `internal/dillad` (with
  `dilladtest`) and `cmd/dillabot`. Find them all with
  `grep -rnE 'WireVersion: 7|, 7, 1, 1\)' --include='*_test.go' internal cmd` (quote the glob: the shell is zsh).
- Comments that still say wire 7: `internal/dillad/options.go:31`, `internal/api/compatibility.go:30`,
  `internal/gateway/session.go:578`, `internal/gateway/sockettest/sockettest.go:41`, `internal/server/errors.go:70`,
  and the help text at `cmd/dilla-testhost/main.go:110,131`. The reference copy
  `D/reference/web-client/client-core/http/negotiate-session.ts:12` is read by no test or script; refresh its
  comment only.
- Migration 00063 (pre-flight F1): `internal/store/{postgres,sqlite}/migrations/00063_wire8.sql` with schema
  `internal/store/{postgres,sqlite}/schema/056_wire8.sql`.
  - Up: `sessions.wire_version` admits 8, by the column swap of `00061_history_requests.sql:6-9` in both stores.
  - Down: `UPDATE sessions SET wire_version = 7 WHERE wire_version = 8`, then the swap back to `(0, 2, 3, 4, 5, 6, 7)`.
  - Test: `internal/store/wire8_migration_test.go` `TestWire8SessionMigration`, on both stores.
- Go: `internal/ds/state_test.go`, with a kind-4 binding vector decoded by `decodeBinding`.
- No Rust vector runner change: Task 2 embeds `assets.json` with its codec (pre-flight F7).

**Interfaces:**
- Produces:
  - `protocol/vectors/assets.json` with the suites `binding_kind4`, `records` (each with `community_id`, `dsk_seed`,
    `record_cbor`, `signing_bytes` and `sig`), `envelopes` (one per op 0 to 3, with `cbor` padded-free and `op`),
    `plays` (a play and a stop) and `sound_blob` (`clip`, `key`, `nonce`, `stored`, `blob_id`).
  - `rejects`, each with an `error` of:
    - `E_ASSET_STRUCTURE`: wrong `v`, unknown op, wrong lengths, extra elements, non-deterministic CBOR;
    - `E_ASSET_META`: name 0 or 25 scalars; a name of 24 scalars after NFC but 97 raw bytes (R11; for example
      8 decomposed Hangul syllables of 9 bytes, 3 four-byte emoji and 13 ASCII letters); a control character; icon
      33 bytes; `duration_ms` 0 or 10 001; `format` 1;
    - `E_ASSET_KIND`: record kind 1;
    - `E_ASSET_SNAPSHOT`: 49 records, `parts` 65, `part ≥ parts`;
    - `E_PLAY_STRUCTURE`: a play with a null `asset_id`, a stop with an `asset_id`, wrong `v`.
  - The wire constants all at 8, in the server, the core, the client, the desktop fixture and the testkit; dillad
    records wire-8 sessions (migration 00063).
- The `07` row, verbatim: "Wire 8: server assets group (kind 4), community asset references, call-group play
  messages (classes 3–5). Forced: old cores cannot join kind-4 groups." Under it, list what wire 8 adds and
  freezes (spec § 8), with both aad strings. Note migrations 00063 (wire 8 sessions), 00064 (bits), 00065
  (references), 00066 (group kind 4) and 00067 (classes 3 to 5).

- [ ] **Step 1: Write the failing TS tests** in `assets.test.ts`:
  - `a sound record signs the context, the community and the first nine elements`: the record's `sig` verifies under
    the seed's public key over `cbor(["dilla asset v1", community_id, r[0..9]])`;
  - `a snapshot of 48 records is one part under 16 KB`;
  - `the sound blob opens with aad "dilla sound v1" and blob_id is sha256(stored)`;
  - `every reject names its code`.
- [ ] **Step 2:** run `npm test --workspace packages/protocol-vectors -- assets` and see it fail.
- [ ] **Step 3: Implement the encoders in `assets.ts`** with the existing `cbor.ts`, `ed25519.ts` and `attachment.ts`
  helpers, wire them into `generate.ts`, then run `npm run vectors`.
- [ ] **Step 4: Write the protocol text.** The CDDL of spec § 3 and § 5 is copied verbatim into `04`, with the aad
  strings and R11. The routes table of spec § 2 goes into `09` with the bits table of § 7. Bump the wire constants,
  the doc lines that say 7, and the managed Bot's constant.
- [ ] **Step 5: Go test** `TestBindingKind4Vector`. `decodeBinding` of `binding_kind4` gives kind 4 with
  `TargetID == CommunityID` and `MediaVersion == 0`. `decodeBinding` (`internal/ds/state.go:483`) decodes any kind,
  so this test passes here (pre-flight F8, checked); the DS still refuses kind 4 at registration until Task 6.
- [ ] **Step 6: Wire 8 everywhere.**
  - Update `workspace_policy.rs` to `WIRE_VERSION == 8`.
  - Bump the client, fixture and testkit constants and their asserts.
  - Replace every Go test literal 7 with `auth.WireVersion`, and refresh the comments listed above.
  - Write migration 00063 and `TestWire8SessionMigration` (a wire-8 session inserts; the down turns it into 7; up,
    down, up passes on both stores).
- [ ] **Step 7:** run:
  - `npm run vectors`, which leaves no diff;
  - `npm run check:docs`;
  - `node --test scripts/check-protocol-docs.test.mjs`;
  - `GOTMPDIR=/var/tmp/dci-1000 go test ./internal/... ./cmd/...`;
  - `cargo test -p dilla-core --test workspace_policy --test vectors_native --locked` (still 7 suites);
  - `cargo test -p dilla-client --lib --locked`;
  - `cargo test -p dilla-testkit --locked`;
  - the WASI rebuild and the test host build (Global Tests), then, to prove dillad and the client meet at wire 8:
    `DILLA_E2E_HOST_DATA_ROOT=/var/tmp/dci-1000/dw cargo test -p dilla-client --test gateway --test diagnostics --locked -- --ignored`.

  All pass. `npm run check:release-notes` stays red until Task 12 (Global Tests).
- [ ] **Step 8:** commit `protocol: wire 8 — the server assets group, asset references and sound plays`.

### Task 2: The core's assets group, asset codec and catalog (opus · E2EE)

**Files:**
- `C/mls/binding.rs`: `GroupKind::Assets = 4`. `from_u64` accepts 4; `has_external_sender` is true for it;
  `media_version` is 0.
- The kind hard-codes listed in Findings:
  - `row_kind` maps Assets to 4;
  - `matches_row` and the Welcome check accept 4;
  - `past_epoch_policy` gives 300 s;
  - the heal snapshot and heal paths (`C/client/heal.rs:83,97`) accept kind 4, so a member device heals it
    through `POST /v1/groups/{id}/heal` like any group;
  - `validate_staged_commit` uses the text policy for 4;
  - the testkit parser accepts `kind=assets`.
- `C/mls/group.rs`:
  - `create_raw_message(provider, signer, plaintext: &[u8], aad: &[u8])`;
  - `process_raw_message(..) -> Raw { sender, plaintext, aad }` for kinds whose payload is not an `Envelope`;
  - the `Envelope` path is untouched for kind 0;
  - aad is `b"dilla asset v1"` for kind 4 and `b"dilla play v1"` for plays (Task 4).
- `C/assets/mod.rs` (new), `C/assets/record.rs`, `C/assets/meta.rs`: the codec and the signature.
- `C/client/assets.rs` (new): the catalog, the receiver rules, the API.
- `C/client/schema.rs`: additive tables, with no schema bump (pattern at :913-941):
  - `app_asset_refs(community_id, blob_id, kind, uploader_user, uploader_device, created_ts, size, confirmed, PRIMARY KEY(community_id, blob_id))`;
  - `app_asset_catalog(community_id, asset_id, blob_id UNIQUE per community, kind, key, nonce, size, meta_cbor, uploader_user, uploader_device, created_ms, created_ts, sig, accepted_seq, PRIMARY KEY(community_id, asset_id))`;
  - `app_asset_parked(community_id, record_cbor, uploader_user, received_at)`: records waiting for device-list
    history;
  - `app_asset_outbox(community_id, asset_id, record_cbor, created_at, sent)`.
- `C/client/sync.rs` `group_apply_scoped`: kind-4 rows go to `assets::apply_row`. The result gains an `assets`
  element (below), as its 7th element (index 6).
- `dc/sync/timeline.rs` `ApplyResult::decode` (:162): `arr(&v, 6)` becomes `at_least(&v, 6)`
  (`dc/sync/value.rs:41`), so that dilla-client still decodes the longer result; the new elements are read in
  Task 8. Add the unit test `apply_results_accept_trailing_elements` (pre-flight F21).
- `C/client/messages.rs` `send_prepare_with_id` (:1905): kind 4 is allowed only through `assets::send_*`, which run
  `trust::send_block` (`C/client/trust.rs:1083`) unchanged and upload class 5.
- The assets vector suite (pre-flight F7), all in this task:
  - `C/vectors/mod.rs`: embed `assets.json` as `ASSETS_JSON` with `vector_json!`, add `run_assets`, and call it from
    `run_all`, which now has 8 suites;
  - `core/dilla-core/tests/vectors_native.rs`: `every_suite_passes` (8 suites),
    `each_suite_reports_the_expected_number_of_cases` (the assets count, pinned exactly),
    `the_report_encodes_as_deterministic_cbor_and_decodes_back` and `to_text_names_every_suite`;
  - `core/dilla-core/tests/vectors_wasm.rs` if it pins the suite count;
  - the Go wazero runner: the per-suite count table of `TestSuiteCaseCountsMatchTheNativeAndNodeRuns` in
    `internal/mlswasi/vectors_test.go`, and
    `internal/mlswasi/testdata/vectors_suites.golden`, rewritten with `-update-golden` after the WASI rebuild and
    then read over.
- Tests: `core/dilla-core/tests/client_assets.rs`, and unit tests in `C/assets/`.

**Interfaces:**
- Consumes: Task 1's `protocol/vectors/assets.json`.
- Produces:
  - `run_assets` and the 8-suite vector report, in the core and in the Go wazero runner.
  - In `C/assets`:
    - `pub const AAD_SOUND: &[u8] = b"dilla sound v1"; pub const SIG_CONTEXT: &str = "dilla asset v1";`
    - `pub struct AssetRecord { pub asset_id: [u8;16], pub kind: u8, pub blob_id: [u8;32], pub key: [u8;32], pub nonce: [u8;12], pub size: u64, pub meta: AssetMeta, pub uploader_device: [u8;16], pub created_ms: u64, pub sig: [u8;64] }`
    - `pub enum AssetMeta { Sound(SoundMeta) }` and
      `pub struct SoundMeta { pub name: String, pub icon: String, pub duration_ms: u32, pub format: u8 }`
    - `pub enum AssetOp { Add(AssetRecord), Remove { asset_id: [u8;16], kind: u8 }, Snapshot { epoch: u64, part: u32, parts: u32, records: Vec<AssetRecord> }, Request { for_device: [u8;16] } }`
    - `pub fn encode_op(op: &AssetOp) -> Vec<u8>` and `pub fn decode_op(b: &[u8]) -> Result<AssetOp, AssetError>`
    - `pub fn signing_bytes(community: &[u8;16], r: &AssetRecord) -> Vec<u8>`
    - `pub fn seal_sound(key, nonce, clip) -> Vec<u8>` and `pub fn open_sound(key, nonce, blob_id, size, stored) -> Result<Vec<u8>, AssetError>`
    - `pub enum AssetError { Structure, Meta, Kind, Snapshot, Sig, Play }`, whose `code()` gives the `E_ASSET_*`
      and `E_PLAY_STRUCTURE` strings.
    - `pub fn normalise_name(s: &str) -> Option<String>` (the 96-byte limit on the raw string (R11), then NFC,
      trim and the scalar limit) and `pub fn name_key(s: &str) -> String` (NFC, trim, case fold), which Task 8
      re-exports and Task 10 uses for the dialog.
  - `ClientCore` methods, each returning a CBOR body as the core does today:
    - `group_create_assets(&mut self, id: &[u8;16], community: &[u8;16], external: &[u8;32]) -> Result<Vec<u8>, ClientError>`
    - `group_join_assets_external(&mut self, id, community, info_body, tree_body) -> Result<Vec<u8>, ClientError>`
    - `asset_refs_ingest(&mut self, community: &[u8;16], refs_body: &[u8], now_ms: u64) -> Result<Vec<u8>, ClientError>`:
      stores the list, drops entries with no live confirmed reference, re-checks parked records, and returns a
      report `[dropped_asset_ids, needs_history_users, complete(bool)]`.
    - `asset_history_ingest(&mut self, community, user: &[u8;16], history_body: &[u8]) -> Result<Vec<u8>, ClientError>`:
      validates the chain against the trusted SSK (the existing `check_chain`), verifies that user's parked records
      by add-time key validity, and returns the same report.
    - `asset_prepare_sound(&mut self, community, clip: &[u8], name: &str, icon: &str, duration_ms: u32, now_ms) -> Result<Vec<u8>, ClientError>`:
      random `key` and `nonce`; seals; derives `asset_id` = SHA-256("dilla asset id v1" || community_id ||
      blob_id)[0..16] (ruling T2-I2, never random); stores the unsent record in `app_asset_outbox`; returns
      `[asset_id, blob_id, stored]`. It refuses a name that `normalise_name` refuses, or one whose `name_key` is held
      (`E_ASSET_NAME_TAKEN`).
    - `asset_send_add(&mut self, asset_id) -> Result<Vec<u8>, ClientError>`: signs and returns `[group_id, upload_body]`
      with class 5, or a send-block code.
    - `asset_send_confirm(&mut self, asset_id, response) -> Result<(), ClientError>`: inserts the own record into the
      catalog and marks the outbox entry sent.
    - `asset_send_remove(&mut self, community, asset_id) -> Result<Vec<u8>, ClientError>`: drops the local entry and
      returns the upload.
    - `assets_catalog(&self, community) -> Result<Vec<u8>, ClientError>`: `[[asset_id, blob_id, key, nonce, size,
      name, icon, duration_ms, uploader_user, created_ts, suffix(uint)]]` in reference-list order. `suffix` is 2 for
      the later of two equal `name_key`s, else 0 (spec rule 5).
    - The `group_apply` result's new element `assets`:
      `[community_id, added: [asset_id], hint_remove: bool, requests: [for_device], snapshot_seen_epoch: uint|null, needs_history: [user_id]]`.
      A remove sets `hint_remove`: the caller re-reads the list (spec rule 3).
- **Receiver rules** live in `assets::accept_record`, all of spec § 3 rule 2:
  - a record failing any rule is dropped silently;
  - a debug counter `asset_dropped` is kept in `meta_put`, and nothing is logged with ids;
  - a record whose uploader's history is not held is parked, and its user is returned in `needs_history`;
  - a joiner that cannot get the history leaves it parked (fail closed).

- [ ] **Step 1: Write the failing tests.**
  - In `C/assets`:
    - `run_assets` passes every vector of `assets.json`.
    - `sound_meta_limits_count_scalars_after_nfc` (Review Focus 2):
      - 24 four-byte emoji pass at 96 bytes;
      - 25 scalars fail;
      - 24 scalars after NFC but 97 raw bytes fail (R11);
      - "A\u{30A}" normalises to "Å" and counts 1;
      - " tada " trims;
      - `\u{7}` fails.
    - `name_key_folds_case_and_nfc`: `name_key("Tada ") == name_key("tada")`, and the composed and decomposed "Ä"
      give the same key.
  - In `tests/client_assets.rs`:
    - `kind4_binding_accepted_by_welcome_and_external_join`, and `external_add_into_kind4_accepted_on_credential`
      (R5);
    - `bad_signature_dropped`, `no_reference_dropped`, `unconfirmed_reference_dropped`,
      `wrong_kind_reference_dropped`;
    - `add_from_non_uploader_device_dropped`;
    - `forged_remove_removes_nothing`: the hint leads to a re-read, and the entry stays while its reference lives;
    - `second_record_for_one_blob_refused`, `second_record_for_one_asset_id_refused`, `first_accepted_wins`;
    - `revoked_after_created_ts_still_verifies`, `revoked_before_created_ts_refused`,
      `unlisted_device_found_in_older_version_verifies`;
    - `missing_history_parks_then_accepts_on_ingest`, and `history_unavailable_stays_parked`;
    - `send_gate_blocks_on_failed_or_changed_leaf_not_on_pending`;
    - `bot_sender_dropped`;
    - `race_suffix_marks_the_later_reference`;
    - `prepare_refuses_taken_name`.
- [ ] **Step 2:** run `cargo test -p dilla-core --test client_assets --test vectors_native --locked` (then
  `cargo test -p dilla-core --lib assets --locked`) and see them fail.
- [ ] **Step 3:** implement as listed. Use:
  - `bot::command::sign_ed25519` and `verify_ed25519` (`C/bot/command.rs:392,403`);
  - `archive::signed_by_listed` (`C/client/archive.rs:254`) as the model for "listed at that time";
  - `attachment.rs`'s AES-GCM helpers with `AAD_SOUND`;
  - `account_kind::attested_kind` for the Bot rule.
- [ ] **Step 4:** run:
  - the Step 2 commands, then `cargo test -p dilla-core --locked`;
  - `cargo test -p dilla-client --lib --locked` (the longer `group_apply` result);
  - the WASI rebuild (Global Tests), then
    `GOTMPDIR=/var/tmp/dci-1000 go test ./internal/mlswasi/ -run TestVectorSuiteGolden -update-golden`, a read of the golden's
    diff (only `assets` lines are new), and `GOTMPDIR=/var/tmp/dci-1000 go test ./internal/mlswasi/...`.

  All pass.
- [ ] **Step 5:** commit `core: the server assets group, signed sound records and the sound catalog`.

### Task 3: Snapshots, joiners, restore and favourites in the core (opus · E2EE)

**Files:**
- `C/client/assets/snapshot.rs` (new; `assets.rs` becomes `assets/mod.rs` if it helps).
- `C/client/schema.rs`: `app_asset_state(community_id PK, joined_epoch, join_at_ms, complete, last_request_ms, answer_due_ms, answer_since_seq, reannounce_due_ms, carried BLOB)`.
- `C/client/sync.rs`: `commit_confirm` (:590) records the devices that the own commit added (`history::record_leaves`).
- `C/client/account_record.rs`:
  - `SYNCED_SETTING_PREFIXES` (:879) gains `"soundboard.fav."`;
  - `known_mute` and `setting_tier` (:1291, :1327) put `soundboard.fav.<community hex>.<asset hex>` in tier 1 when
    the community is known.
- Tests: `core/dilla-core/tests/client_assets_snapshot.rs`, and `client_account_record.rs` cases.

**Interfaces:**
- Consumes: Task 2's catalog, `asset_refs_ingest` and `group_apply` `assets` element.
- Produces:
  - `assets_after_commit(&mut self, group_id: &[u8;16]) -> Result<Vec<u8>, ClientError>`: for the committer of an Add
    commit, `[[group_id, upload_body], …]` holding one snapshot (all its parts). It is empty when the catalog is
    incomplete or empty, or the send is blocked.
  - `assets_due(&mut self, community: &[u8;16], now_ms: u64) -> Result<Vec<u8>, ClientError>`:
    `[[action, uploads: [[group_id, body]] | null, data]]`. The actions:
    - `0` request: after an external join while the list has a live sound; 30 s after joining with no snapshot for
      the join epoch or later; at most once a minute while incomplete; or a reference without an entry for 60 s.
    - `1` answer: a request seen, a random deadline of 0 to 5 s drawn when it was seen, and no snapshot seen since
      the request.
    - `2` re-announce: after joining a re-created group, a random 0 to 10 s; snapshots of the records the group has
      not carried yet.
    - `3` retry unsent add: an outbox entry not sent.
    - `4` delete reference: an outbox entry unsent after 24 h, with its `blob_id`.
  - `asset_mark_pruned(&mut self, community)`: called on `E_PRUNED` or a gap; marks the catalog incomplete.
  - `assets_complete(&self, community) -> bool`.
- **Completeness** (spec § 4): an accepted entry exists for every live confirmed reference. A joiner with an empty
  list is complete at once.

- [ ] **Step 1: Write the failing tests.**
  - `empty_list_joiner_is_complete_at_once`.
  - `committer_answers_add_with_one_snapshot`, and `committer_sends_nothing_when_incomplete_or_blocked`.
  - `creation_sends_no_snapshot`.
  - `snapshot_covers_every_device_of_the_commit`: two joiners added by one commit both become complete from one
    message.
  - `external_join_requests_at_once_when_list_has_sound`.
  - `joiner_requests_after_30s_without_snapshot`, `no_request_when_snapshot_arrived_for_join_epoch`.
  - `answer_waits_0_to_5s_and_is_cancelled_by_a_seen_snapshot`: the deadline is in [0, 5000] ms and has a seeded RNG.
  - `late_device_answers_unanswered_request_from_log`.
  - `repeat_request_at_most_once_a_minute`.
  - `pruned_marks_incomplete_and_requests`.
  - `duplicate_snapshots_merge_harmlessly`.
  - `snapshot_records_rechecked_against_list_read_after`.
  - `snapshot_parts_merge_without_reassembly`.
  - `recreated_group_reannounces_after_0_to_10s_with_original_signatures`, and
    `reannounced_record_without_live_reference_not_accepted`.
  - `recreator_not_complete_by_creating`.
  - `unsent_add_retried_then_reference_deleted_after_24h`.
  - In `client_account_record.rs`:
    - `favourite_key_is_synced_tier1_for_a_known_community`;
    - `favourite_key_fits_128`: `"soundboard.fav." + 32 hex + "." + 32 hex` is 80 bytes;
    - `favourite_tombstone_merges_lww`.
- [ ] **Step 2:** run `cargo test -p dilla-core --test client_assets_snapshot --test client_account_record --locked`
  and see them fail.
- [ ] **Step 3:** implement as listed. Times come in as `now_ms`; the RNG is the core's existing CSPRNG, seeded in
  tests through the existing test hook.
- [ ] **Step 4:** run the Step 2 command, then `cargo test -p dilla-core --locked`. All pass.
- [ ] **Step 5:** commit `core: sound catalogs reach new members and survive a restore; synced favourites`.

### Task 4: Sound plays in call groups (opus · E2EE)

**Files:**
- `C/assets/play.rs`:
  - `pub enum PlayOp { Play, Stop }`;
  - `pub struct PlayPayload { pub op: PlayOp, pub play_id: [u8;16], pub asset_id: Option<[u8;16]>, pub sent_ms: u64 }`;
  - `encode_play` and `decode_play`.
- `C/client/calls.rs`: `call_play_send(&mut self, group_id: &[u8;16], op: u8, play_id: &[u8;16], asset_id: Option<&[u8;16]>, now_ms: u64) -> Result<Vec<u8>, ClientError>`.
  It returns `[group_id, upload_body]`, with class 3 for a play and 4 for a stop. The send gate is the call's
  existing pause rule, not `send_block`.
- `C/client/sync.rs:849-963`: L-CORE-52 is lifted for plays only.
  - A call-group row of class 3 or 4 is decrypted through `process_raw_message`.
  - It is accepted only if it decodes as a `PlayPayload` whose op matches the class (3 ↔ play, 4 ↔ stop) and whose
    sender is attested not a Bot.
  - Every other row, including any other class, stays skipped and is never decrypted, as today.
  - Accepted plays go into the result's new element `plays` (the 8th, index 7, after Task 2's `assets`):
    `[[sender_user, sender_device, op, play_id, asset_id|null, recv_ts, community_id]]`.
  - A play whose `asset_id` is not in the community's catalog is still returned. `dc` rule 5 decides: an uncached
    sound is skipped, and nothing a play does starts, reorders or retries a fetch (only the prefetcher downloads).
- Update the L-CORE-52 comments at `sync.rs:849` and `messages.rs:1906` to say "except play payloads (wire 8)".

**Interfaces:**
- Consumes: Task 2's `process_raw_message`.
- Produces: `call_play_send`, and the `plays` element of the `group_apply` result.

- [ ] **Step 1: Write the failing tests** in `tests/client_calls_play.rs`:
  - `play_decrypted_in_call_group`;
  - `other_call_group_payloads_still_skipped`: a class-1 row in a call group is never decrypted, and `next_seq`
    moves past it;
  - `class_mismatch_dropped`: a play sent as class 4, and a stop as class 3;
  - `play_with_null_asset_dropped`;
  - `bot_play_dropped`;
  - `stop_names_play_id`.
- [ ] **Step 2:** run `cargo test -p dilla-core --test client_calls_play --locked` and see it fail.
- [ ] **Step 3:** implement as listed.
- [ ] **Step 4:** run the Step 2 command, then `cargo test -p dilla-core --locked`, then
  `cargo test -p dilla-client --lib --locked` (pre-flight F21). All pass.
- [ ] **Step 5:** commit `core: sound plays travel encrypted in the call's own group`.

### Task 5: Permission bits and community asset references (opus · authz)

**Files:**
- Permissions:
  - `internal/api/perm.go`: `PermManageSounds = 1 << 27` and `PermUseSoundboard = 1 << 28`, both in `PermAll`;
    `PermManageSounds` in `communityBits`; both in `botNeverBits`.
  - `internal/permbits/permbits.go`: `All = 1<<29 - 1`.
  - `internal/bot/intake/authz.go:26-28`: `PermAll = 1<<29 - 1`.
  - `internal/api/communities.go:217`: both bits in `everyoneRoleAllow`.
- Migration 00064 (the spec's "00063"; R7), at `internal/store/{postgres,sqlite}/migrations/00064_soundboard_bits.sql`
  with schema `057_soundboard_bits.sql`:
  `UPDATE roles SET allow = allow | 402653184 WHERE position = 0`. It is idempotent; the down is a no-op comment.
- Migration 00065, at `…/00065_community_blob_refs.sql` with schema `058_community_blob_refs.sql`:
  - the table `community_blob_refs(blob_id, community_id, kind, uploader_user, uploader_device, size, created_at,
    confirmed_at)`, with primary key `(community_id, blob_id)` and indexes on `(community_id, kind, created_at,
    blob_id)` and `(confirmed_at) WHERE confirmed_at IS NULL`;
  - a foreign key to `communities` with `ON DELETE CASCADE`.
- Store:
  - `internal/store/{postgres,sqlite}/queries/assets.sql`, then run `sqlc generate`;
  - `internal/store/store.go`, both `repo.go`s.
- Routes:
  - `internal/api/assets.go` (new) and `internal/api/assets_test.go`;
  - registered in `internal/dillad/server.go` beside `Blobs`, as HTTP routes;
  - `protocol/socket-routes.ts` `HTTP_ONLY_ROUTES`;
  - `internal/dillad/factor_owed_test.go`: delete the six asset entries of `notServedYet`.
- Errors: `internal/server/errors.go` gains `CodeAssetLimit = "E_ASSET_LIMIT"` → 409. Add it to the Bot's known
  codes too (`internal/bot/client/client.go:543`).
- GC: `internal/blob/gc.go`. Pending community references expire after `pendingTTL`. A blob with no channel and no
  community reference is unreferenced, then unlinked after `gc_grace`.
- Vectors: `protocol/vectors/permissions.json`, with a case for each new bit and the all-bits value `536870911`.
- Desktop permissions:
  - `dc/features/roles.rs`: `perm::MANAGE_SOUNDS`, `perm::USE_SOUNDBOARD`, `PERM_ALL = 0x1fff_ffff`, two `PermKey`s
    (`ALL: [PermKey; 29]`), and both in the voice group of `ROLE_PERM_GROUPS`; `COMMUNITY_BITS` (:60), the mirror of
    Go's `communityBits`, gains `MANAGE_SOUNDS`, with a vector case (pre-flight F22);
  - `dc/features/server_admin.rs`: its copy, `ALL = 0x1fff_ffff`, and the voice overwrite group gains
    `use_soundboard`; `overwrite_valid` allows bit 28 and refuses 27, and its comment drops "26-bit";
  - `D/strings/perm.ts`: `perm.manageSounds` "Manage sounds", `perm.manageSounds.hint` "Add and remove this server's
    sounds.", `perm.useSoundboard` "Use soundboard", `perm.useSoundboard.hint` "Play sounds in this channel's
    calls.";
  - `D/strings/strings.flow09.test.ts` counts; then regenerate the strings.

**Interfaces:**
- Produces:
  - Go:
    - `api.PermManageSounds`, `api.PermUseSoundboard`, `permbits.ManageSounds`, `permbits.UseSoundboard`.
    - `store.CommunityBlobRef{BlobID [32]byte; CommunityID, UploaderUser, UploaderDevice id.ID; Kind uint8; Size int64; CreatedAt int64; ConfirmedAt *int64}`.
    - Repository methods: `PutCommunityBlobRef(ctx, ref) (created bool, err error)` (inside the caller's tx),
      `CountCommunityBlobRefs(ctx, community id.ID, kind uint8) (int, error)`,
      `GetCommunityBlobRef(ctx, community id.ID, blob [32]byte) (CommunityBlobRef, error)`,
      `ConfirmCommunityBlobRef(ctx, community, blob, now) error`, `DeleteCommunityBlobRef(ctx, community, blob) error`,
      `ListCommunityBlobRefs(ctx, community, kind) ([]CommunityBlobRef, error)` (sorted by `created_at`, then
      `blob_id`), `ListPendingCommunityBlobRefs(ctx, before int64)`.
  - `api.assetKinds` = `map[uint8]assetKind{0: {MaxBytes: 2_097_152, MaxCount: 48, Manage: PermManageSounds, Audit: "sound.delete"}}`.
    An unknown kind is `400 E_INVALID_REQUEST`.
  - The routes of spec § 2, exactly:
    - `PUT /v1/communities/{id}/assets/{blob_id}?kind=0`;
    - `POST /v1/communities/{id}/assets/{blob_id}/confirm`;
    - `GET` and `HEAD /v1/communities/{id}/assets/{blob_id}`;
    - `DELETE /v1/communities/{id}/assets/{blob_id}`;
    - `GET /v1/communities/{id}/assets?kind=0`, which answers
      `[[blob_id, uploader_user, uploader_device, created_ts, size, confirmed(0|1)]]`.
  - After an accepted `DELETE`, `StructureNotifier.Changed(ctx, community)` sends op 54. An accepted confirm sends op
    54 too, so others reconcile; spec § 3 reconciles on op 54.
  - Desktop: `perm::MANAGE_SOUNDS: u32 = 1 << 27` and `perm::USE_SOUNDBOARD: u32 = 1 << 28`.

- [ ] **Step 1: Write the failing Go tests.**
  - `internal/store/soundboard_bits_migration_test.go` `TestSoundboardBitsMigration`, on both stores: every
    position-0 role gains 402653184, other roles are unchanged, and a second run changes nothing.
  - `internal/api/soundboard_perm_test.go`:
    - `TestManageSoundsIsCommunityScoped`: an overwrite cannot grant or deny bit 27;
    - `TestUseSoundboardOverwrite`: deny in one voice channel, allow in another;
    - `TestNewCommunityEveryoneHasBothBits`;
    - `TestBotNeverHoldsSoundBits`.
  - `internal/api/assets_test.go`:
    - `TestAssetPutNeedsManageSounds` (403 without it);
    - `TestAssetPutRefusesUnknownKind` (`kind=1` gives 400);
    - `TestAssetPutCapOnContentLength`: a 2 097 153 `Content-Length` gives 413 before the body is read;
    - `TestAssetPutCapOnBytesRead`: a lying `Content-Length` gives 413;
    - `TestAssetPutHashMismatch` (422);
    - `TestAsset48CapUnderConcurrency`: 48 refs exist, then 8 goroutines `PUT` distinct blobs; exactly 0 succeed and
      all get `409 E_ASSET_LIMIT`. With 47 refs, exactly one of 8 succeeds.
    - `TestAssetPendingCountsTowardCap`;
    - `TestAssetConfirmOnlyUploader`;
    - `TestAssetDeleteByManageSoundsHolderOfOthersRef`: 204, an audit row `sound.delete` with no id in `Detail`, and
      op 54 sent;
    - `TestAssetDeleteAlreadyGone204`;
    - `TestAssetRoutesRefuseTimedOut`: `PUT`, confirm and `DELETE` give 403, while `GET` and list stay 200;
    - `TestAssetReadNonMember404LikeUnknownCommunity`;
    - `TestAssetReadBot403or404`: a Bot reads nothing; the answer is the non-member answer;
    - `TestAssetGetRange206`, `TestAssetHeadNoBody`, `TestAssetPurged410`;
    - `TestAssetListSorted`;
    - `TestAssetQuotaAndUploadMeterSpent`;
    - `TestLeaverReferencesStay`: kick, leave and ban leave the references alone;
    - `TestDeletedAccountRefsStayAndLeaveQuota`: a deleted account's references stay and stop counting against
      any quota.
  - `internal/blob/gc_test.go`:
    - `TestPendingCommunityRefExpires`;
    - `TestCommunityRefKeepsBlobAlive`;
    - `TestUnreferencedAfterLastCommunityRefGoesThenUnlinkedAfterGrace`;
    - `TestCommunityRefsOutsideChannelRetention`.
  - `TestAssetRoutesLogNoIds`: capture `slog` JSON as in `internal/api/callstart_log_test.go:18`; drive every route,
    successes and refusals; assert that no blob id hex, community id hex or user id hex appears.
- [ ] **Step 2:** run `GOTMPDIR=/var/tmp/dci-1000 go test ./internal/store/... ./internal/api/... ./internal/blob/... -run 'Soundboard|Asset|ManageSounds|UseSoundboard|CommunityRef|BotNever'`
  and see them fail.
- [ ] **Step 3: Implement the bits, the two migrations (00064 and 00065), the queries and the routes.**
  - The handler reuses the channel blob code paths (`internal/api/blobs.go` `put` :384, `get` :700, `confirm` :755,
    `delete` :801, quota :444-454, `UploadMeter`).
  - The 48-count check and the insert run in one transaction under the community lock.
  - Timeouts use `requireNotTimedOut` (`internal/api/readable.go:591`).
- [ ] **Step 4: Desktop bits.**
  - Add the failing Rust tests `perm_all_is_29_bits` and `overwrite_valid_allows_28_refuses_27`
    (`server_admin.rs`), and `community_bits_include_manage_sounds` (`roles.rs`), and make the existing vector loop
    pass against the new `permissions.json`.
  - Run `cargo test -p dilla-client --lib --locked -- roles server_admin`.
- [ ] **Step 5:** run:
  - the Go command of Step 2, then `GOTMPDIR=/var/tmp/dci-1000 go test ./internal/...`;
  - `node scripts/check-socket-routes.mjs`;
  - `node scripts/gen-gpui-strings.mjs --check`;
  - `node --test D/strings/*.test.ts`.

  All pass.
- [ ] **Step 6:** commit `server: Manage sounds and Use soundboard, and community asset references`.

### Task 6: The assets group on the instance (opus · E2EE, protocol)

**Files:**
- `internal/api/dschannels.go`: `GroupAssets uint8 = 4`. `MayRegister` accepts kind 4 from a non-Bot member device of
  the community while it has no live kind-4 group.
- `internal/ds/ds.go` (`groupKindAssets = 4`) and `internal/ds/registry.go`:
  - binding acceptance for kind 4, with `TargetID == CommunityID` and `MediaVersion == 0`;
  - `checkChannelMode` does not apply to kind 4, since readable communities get one too;
  - external sender required, as for text;
  - `checkNoLiveGroup` already gives `E_GROUP_EXISTS`.
- `internal/ds/policy` and the past-epoch code: 300 s for kind 4. Member proposals follow the text policy (own
  Remove only).
- `internal/api/dsacl.go` `Eligible`: kind 4 means a member of the community whose account is not a Bot, on an
  unrevoked device.
- `internal/api/private.go` `SyncRegisteredGroup` (:146-151) accepts kind 4, so the creator's registration is
  followed by batched Adds (`ProposeAddBatch`, 256 per commit) of every other eligible device.
- `internal/api/membership.go` `RemoveUserFromCommunityGroups` (:127) also removes the user's leaves from the
  community's kind-4 group. `internal/api/devicelists.go` `RemoveRevokedDevices` covers it through the leaf walk.
- `internal/ds/reconcile.go` `reconcileGroupLocked` covers kind 4 (rule: the community no longer admits the user).
- Community deletion closes its kind-4 group, wherever it closes channel groups.
- `internal/ds/retention.go`: kind 4 is skipped for archival expiry, with a guard comment citing spec § 1; delivery
  retention is unchanged.
- `internal/ds/heal.go` `closeUnhealedGroups` closes kind 4 like any group; the route then answers `null`.
- Migration 00066 (pre-flight F4), at `internal/store/{postgres,sqlite}/migrations/00066_assets_group_kind.sql`
  with schema `059_assets_group_kind.sql`: `mls_groups.kind` admits 4.
  - Postgres: drop and re-add the `CHECK` in place (read its real name from `00002_mls.sql` or `\d mls_groups`).
  - SQLite cannot alter a `CHECK`, so `mls_groups` is rebuilt. Nine tables reference it with `ON DELETE CASCADE`,
    and the store runs with `foreign_keys(ON)`, so a plain rebuild inside goose's transaction would delete their
    rows. Use SQLite's documented twelve-step rebuild:
    - `-- +goose NO TRANSACTION`, then `PRAGMA foreign_keys = OFF;` outside any transaction (the write pool is one
      connection, so the pragma holds for the migration);
    - `BEGIN;` create `mls_groups_next` with every column in order and the new `CHECK`, copy the rows, drop
      `mls_groups`, rename `mls_groups_next` to `mls_groups`, recreate `mls_groups_by_target` and any other index or
      trigger on it;
    - `PRAGMA foreign_key_check;` must return nothing; `COMMIT;` then `PRAGMA foreign_keys = ON;`.
  - Down: delete kind-4 groups (their rows cascade), then restore `(0, 1, 2, 3)` the same way.
  - Test: `internal/store/assets_group_kind_migration_test.go` `TestAssetsGroupKindMigration` on both stores: a
    kind-4 group inserts after the up; rows of an existing kind-0 group in `mls_app_messages`, `mls_handshakes`,
    `mls_members` and `pending_joins` survive the up unchanged; `PRAGMA foreign_keys` reads 1 after it; up, down, up passes.
- `internal/api/assetsgroup.go` (new): `GET /v1/communities/{id}/assets-group` answers `200 [group_id|null]`, to
  members only; non-members and Bots get 404. It is an HTTP route: add it to `HTTP_ONLY_ROUTES` in
  `protocol/socket-routes.ts`, and delete its `notServedYet` entry in `internal/dillad/factor_owed_test.go`.
- `internal/bot` registration guard: `RegisterWithBotReceipt` refuses kind 4 (`registry.go:89` pattern).
- Tests: `internal/ds/assets_group_test.go` and `internal/api/assetsgroup_test.go`. They run against the DS's WASI
  core, which must include Task 2's `GroupKind::Assets` (pre-flight F6).

**Interfaces:**
- Consumes: Task 5's community lock (the assets group itself needs no permission bit: it is open to every member),
  and Task 2's kind-4 core, through the rebuilt `internal/mlswasi/testdata/dilla_core_wasi.wasm`.
- Produces:
  - migration 00066;
  - `api.GroupAssets`, `ds.groupKindAssets`;
  - the route `GET /v1/communities/{id}/assets-group` with the CBOR answer `[bstr16 | null]`;
  - `api.assetsGroupOf(ctx, repo, community) (*id.ID, error)`.

- [ ] **Step 1: Write the failing tests.**
  - `TestAssetsGroupRouteNullThenGroup`: `null` before registration, the id after it.
  - `TestAssetsGroupCreateRace`: two member devices register kind-4 groups at once. One gets 201, the other `409
    E_GROUP_EXISTS`, and the route names the winner.
  - `TestAssetsGroupAddsEveryOtherEligibleDeviceIn256Batches`: 300 member devices, of which one is a Bot account.
    After registration, Adds are proposed in commits of at most 256 and no Bot device is among them.
  - `TestAssetsGroupBotExternalCommitRefused` and `TestAssetsGroupBotRegistrationRefused`.
  - `TestAssetsGroupRemovesOnLeaveKickBanRevoke`: each path proposes a Remove of the user's (or the device's) leaves.
  - `TestAssetsGroupSweepRemovesStaleLeaf`: a ban applied without the walk is caught by the reconcile sweep.
  - `TestAssetsGroupMemberMayRemoveOnlyOwnLeaf`: member Add, GCE, ReInit and PSK are refused.
  - `TestAssetsGroupExemptFromArchivalRetention`: rows with `expires` set in a kind-4 group survive `Sweep`, while
    delivery retention still prunes them past every cursor or 30 days.
  - `TestAssetsGroupClosedAfterHealDeadlineThenRecreated`: once closed, the route answers `null` and a new
    registration by any non-Bot member device is accepted.
  - `TestAssetsGroupReadableCommunity`: a community whose channels are all readable still accepts kind 4.
  - `TestChannelModeChangeLeavesAssetsGroup`: a `PATCH` that takes a channel out of E2EE closes its text group only.
  - `TestAssetsGroupClosedOnCommunityDelete`.
  - `TestAssetsGroupRouteLogsNoIds`.
  - `TestAssetsGroupKindMigration` (above).
- [ ] **Step 2:** first run the WASI rebuild (Global Tests), so that the DS's core knows kind 4 and a failure is the
  missing Go code, not a stale module. Then run
  `GOTMPDIR=/var/tmp/dci-1000 go test ./internal/store/... ./internal/ds/... ./internal/api/... -run 'AssetsGroup|ChannelModeChangeLeaves'`
  and see them fail.
- [ ] **Step 3:** implement as listed.
- [ ] **Step 4:** run the Step 2 command, then `GOTMPDIR=/var/tmp/dci-1000 go test ./internal/...` and
  `node scripts/check-socket-routes.mjs`. All pass.
- [ ] **Step 5:** commit `server: one end-to-end encrypted assets group per server`.

### Task 7: Upload classes 3, 4 and 5 (opus · authz)

**Files:**
- `internal/api/messages.go` (`decodeUpload` :146-153: `c > 5` is refused), and `internal/ds/message.go:41`.
- Migration 00067 (pre-flight F5), at `internal/store/{postgres,sqlite}/migrations/00067_sound_upload_classes.sql`
  with schema `060_sound_upload_classes.sql`: `mls_app_messages.class` admits 3, 4 and 5.
  - Postgres swaps the `CHECK` in place, and SQLite rebuilds `mls_app_messages`, both exactly as
    `00061_history_requests.sql` does (nothing references `mls_app_messages`, so the SQLite rebuild is safe in
    goose's transaction).
  - `message_fingerprints.class` is unchanged: only text groups write fingerprints (Findings).
  - Down: delete rows of class 3, 4 or 5, then restore `(0, 1, 2)`.
  - Test: `internal/store/sound_classes_migration_test.go` `TestSoundUploadClassesMigration` on both stores: rows of
    class 3 to 5 insert, class 6 is refused, up, down, up passes.
- `internal/ds/classes.go` (new):
  - `const UploadClassSoundPlay = 3, UploadClassSoundStop = 4, UploadClassAsset = 5`;
  - one table, `var uploadClasses = []KindClasses{{0, []uint8{0, 1, 2}}, {1, []uint8{3, 4}}, {2, []uint8{0, 1, 2}}, {4, []uint8{5}}}`
    (R2, R3);
  - `func ClassAllowed(kind uint8, class uint8) bool`, which reads that table;
  - `func UploadClasses() []KindClasses`, a copy of it for the advertisement, so the two never drift (pre-flight
    F23).
- `internal/api/postpolicy.go` `check` (:72). Before the early return at :96, it runs
  `if !ds.ClassAllowed(g.Kind, class) { return E_FORBIDDEN }`, then the per-class branches below.
- `internal/api/soundgate.go` (new) on `Calls` (`internal/api/calls.go:184`):
  - `type SoundGate interface { CheckPlay(ctx context.Context, g store.GroupRow, user id.ID) (undo func(), err error); CheckStop(ctx context.Context, user id.ID) error; CheckAsset(ctx context.Context, g store.GroupRow, user id.ID) error }`,
    implemented by `*Calls`;
  - **the clock is milliseconds** (pre-flight F9): the gate reads `nowMs := h.clk.Now().UnixMilli()` from
    `Calls.clk` (`internal/api/calls.go:189`), never the policy's `now`, which is unix seconds
    (`postpolicy.go:53`). Timeout checks that need seconds use `nowMs / 1000`. Tests drive the fake clock;
  - a new mutex `soundMu` guards `lastPlay map[[2]id.ID]int64` (unix ms, keyed by call id and user) and two token
    buckets: stops at 10 per 10 s, assets at 60 per minute;
  - `PostPolicy` gains the field `Sounds SoundGate`, wired in `internal/dillad/server.go`.
- `CheckPlay`, in order and reading no content:
  1. Bot → 403.
  2. Call group → `callIDOf` → `GetVoiceSession` → channel; a DM or group DM gives 403.
  3. `resolver.Resolve(ctx, userID, ch)` (`postpolicy.go:116`) has `PermUseSoundboard`, else 403.
  4. `voiceModerationIn` gives muted or deafened → 403; a read error fails closed (403).
  5. `requireNotTimedOut` → 403.
  6. `nowMs - lastPlay < 3000` → `429 E_RATE_LIMITED` with `retry_after_ms = 3000 - (nowMs - lastPlay)`.
  7. Accept: under `soundMu`, set `lastPlay = nowMs` and return an `undo` that restores the previous value (R12).
     The upload path calls `undo()` when the upload's transaction does not commit, so only a stored play keeps the
     mark (pre-flight F24).
- `CheckStop`: not a Bot; the stop bucket.
- `CheckAsset`: the group is kind 4; not a Bot; not timed out; the asset bucket.
- The current-leaf check stays where it is today, before PostPolicy.
- `lastPlay` entries for a call are dropped when the call ends (the existing end-of-call cleanup).
- Advertisement (R3): `internal/api/instance.go:82-96` and `internal/gateway/codec.go:22` `HelloPayload` gain
  `upload_classes` as the last element, built from `ds.UploadClasses()`.
- Tests: `internal/api/soundgate_test.go` and `internal/api/instance_test.go`. The kind-4 cases run against the
  WASI core rebuilt in Task 6 (rebuild it again if the core changed since).

**Interfaces:**
- Consumes: Task 5's `PermUseSoundboard` and Task 6's `GroupAssets` and migration 00066.
- Produces: migration 00067, `ds.UploadClassSoundPlay`, `ds.UploadClassSoundStop`, `ds.UploadClassAsset`,
  `ds.ClassAllowed`, `ds.UploadClasses`, and `upload_classes` in instance and hello.

- [ ] **Step 1: Write the failing tests.**
  - `TestClassTable`: each class 0 to 6 in each kind 0, 1, 2 and 4 gives the R2 answer; class 6 is 400 at decode.
  - `TestPlayNeedsUseSoundboardPerChannel`: an overwrite denies in channel A and allows in channel B, giving 403 in
    A's call and 200 in B's.
  - `TestPlayRefusedMuted`, `TestPlayRefusedDeafened`, `TestPlayRefusedTimedOut`.
  - `TestPlayModerationReadErrorFailsClosed`.
  - `TestPlayRefusedFromBot`, and `TestPlayRefusedInDMCall` and `TestPlayRefusedInGroupDMCall` (classes 3 and 4).
  - `TestPlayCooldown3s`: a play at t, then 429 at t+1000 with `retry_after_ms == 2000`, then 200 at t+3000. Another
    device of the same user at t+1000 is also 429. A refused play does not move the mark. The times are fake-clock
    milliseconds.
  - `TestPlayMarkUndoneWhenTheStoreFails`: a play whose upload transaction fails leaves the mark where it was, so
    the next play is not 429 (R12).
  - `TestAdvertisedClassesAreTheClassTable`: `upload_classes` equals `ds.UploadClasses()` and agrees with
    `ClassAllowed` for every kind and class.
  - `TestSoundUploadClassesMigration` (above).
  - `TestStopFreeOfCooldownAndModeration`: a stop right after a play is 200, even while muted or timed out; the 11th
    stop in 10 s is 429.
  - `TestAssetClassOnlyInAssetsGroup`, `TestAssetClassRefusedTimedOut`, `TestAssetClassLimit60PerMinute`.
  - `TestTextClassesRefusedInCallGroup`, `TestPairingClassesUnchanged`.
  - `TestRefusedUploadStoresNothing`.
  - `TestInstanceAndHelloAdvertiseUploadClasses`.
  - `TestSoundGateLogsNoIds`.
- [ ] **Step 2:** run `GOTMPDIR=/var/tmp/dci-1000 go test ./internal/store/... ./internal/api/... ./internal/ds/... ./internal/gateway/... -run 'Class|Play|Stop|Asset|Advertise|SoundGate'`
  and see them fail.
- [ ] **Step 3:** grep the Bot (`internal/bot/...`) and the core for any upload into a call group. Expect none; if
  one exists, stop and report it.
- [ ] **Step 4:** implement as listed.
- [ ] **Step 5:** run the Step 2 command, then `GOTMPDIR=/var/tmp/dci-1000 go test ./internal/...`, then rebuild the
  test host. All pass.
- [ ] **Step 6:** commit `server: sound plays, stops and asset messages as checked upload classes`.

### Task 8: The client's soundboard feature (opus · E2EE wiring)

**Files:**
- `dc/http/routes.rs`: `PutAsset`, `ConfirmAsset`, `GetAsset`, `DeleteAsset`, `ListAssets` and `GetAssetsGroup`, all
  HTTP routes (`Http`) as the channel blob routes are.
- `dc/sync/api.rs`: the matching `Api` methods.
- `dc/sync/mod.rs`:
  - **Start and on op 54:** for each community, read `GetAssetsGroup`; `null` → `group_create_assets` → `post_group`
    (`409 E_GROUP_EXISTS` → read again → external join); not a member → `group_join_assets_external`. Then
    `ListAssets` → `asset_refs_ingest`, and fetch the history for each `needs_history` user (`get_device_list_history`
    pages, `dc/sync/trust.rs:215-250` pattern) → `asset_history_ingest`.
  - **A new community** creates its assets group with its first channel groups, from the creator's device.
  - **`apply_hook`:** `ApplyResult` (`dc/sync/timeline.rs`) gains `assets` (index 6) and `plays` (index 7), both
    optional on decode. On the `assets` element, re-read the list on `hint_remove`; on the `plays` element, pass
    `(play, Source)` to `SyncHooks::sound_play`.
  - **`commit_now`:** after `commit_confirm` (:1559), upload what `assets_after_commit` returns.
  - **`E_PRUNED` on a kind-4 group** → `asset_mark_pruned`.
  - **A 1 s tick** runs `assets_due` for each community and acts on each action.
  - **Prefetch:** after added entries, at most 4 downloads at a time, with its own backoff; then `open_sound` →
    validate → `ClipStore::put`. The prefetcher is the only downloader: a play never starts, reorders or retries a
    fetch (`04` § Play payload rule 5).
- `dc/features/soundboard/mod.rs` (new), `gate.rs`, `clip.rs` and `clips.rs`. Register `Area::Soundboard`.
  `mod.rs` re-exports the core's `name_key` and `normalise_name` (pre-flight F28).
- `dc/state/mod.rs`: `AppState.soundboard: SoundboardState`.
- `dc/store.rs`: the table `sound_clips(community_id, asset_id PRIMARY KEY, pcm BLOB, bad INTEGER)`.
- `dc/client.rs`: `community_changed` (:402) also triggers the soundboard reconcile. A community left or removed
  drops its catalog, clips and favourites keys (Review Focus 5). Dropping any entry
  tombstones its `soundboard.fav.` key (spec § 6, Favourites).
- Tests: unit tests in `dc/features/soundboard/*.rs`, and `D/dilla-client/tests/soundboard.rs` (dillad-backed,
  `#[ignore = "needs dillad: …"]`).

**Interfaces:**
- Consumes: Tasks 2 to 7.
- Produces:
  - `pub struct AssetId(pub [u8; 16]); pub struct PlayId(pub [u8; 16]);` (`Copy`, `Eq`, `Ord`, `Hash`), in
    `dc/features/soundboard/mod.rs`.
  - `Client::soundboard(&self) -> Soundboard`, with:
    - `async fn add(&self, community: CommunityId, sound: NewSound) -> Result<AssetId, AddError>`, where
      `NewSound { clip: Vec<u8> /* canonical WAV */, name: String, icon: String, duration_ms: u32 }`. The four steps
      are prepare, `PUT`, confirm and `asset_send_add`; a failure after the `PUT` deletes an unconfirmed reference.
    - `async fn remove(&self, community: CommunityId, asset: AssetId) -> Result<(), RemoveError>`: `DELETE`, then op
      1, then local drop. Task 10's tile menu and confirm dialog call it (Global Constraints, Removal), and so does
      the e2e test.
    - `async fn play(&self, asset: AssetId) -> Result<PlayId, PlayRefused>` and `async fn stop(&self) -> Result<(), PlayRefused>`.
    - `fn set_favourite(&self, community: CommunityId, asset: AssetId, on: bool)`, through
      `features::sync::write_recorded` (`dc/features/sync.rs:560`) with `"1"` or a tombstone.
    - `fn set_volume(&self, percent: u8)`, a local pref `soundboard.volume` (default 100).
    - `fn clip(&self, asset: AssetId) -> Option<Arc<[i16]>>`.
  - The errors:
    - `pub enum AddError { Limit, TooLarge, Forbidden, NameTaken, Blocked(&'static str), Other }`, mapped from `409
      E_ASSET_LIMIT`, `413`, `403`, `E_ASSET_NAME_TAKEN` and the send-block codes;
    - `pub enum PlayRefused { Cooldown { retry_after_ms: u64 }, Forbidden, NotInCall }`.
  - `pub enum SoundEvent { Play { community: CommunityId, user: UserId, device: DeviceId, asset: AssetId, play_id: PlayId }, Stop { user: UserId, play_id: PlayId }, StopUser(UserId), Own { asset: AssetId, play_id: PlayId }, OwnStop }`,
    from `Client::sound_events() -> tokio::sync::broadcast::Receiver<SoundEvent>`.
  - `pub struct SoundboardState { pub catalogs: BTreeMap<CommunityId, Catalog>, pub playing: BTreeMap<UserId, Playing>, pub notice: Option<(PlayNotice, Instant)>, pub volume: u8 }`, with:
    - `Catalog { entries: Vec<SoundEntry>, complete: bool, live_refs: u32 }`;
    - `SoundEntry { asset: AssetId, name: String, icon: String, duration_ms: u32, uploader: UserId, suffix: u8, cached: bool, bad: bool, favourite: bool }`,
      where `uploader` comes from the `assets_catalog` row's `uploader_user`, for Task 10's "Remove sound" rule
      (pre-flight F11);
    - `Playing { play_id, asset, started: Instant, duration: Duration }`;
    - `enum PlayNotice { Cooldown, Forbidden }`.
  - In `gate.rs`: `pub struct PlayGate` with
    `fn admit(&mut self, c: &PlayCandidate, live: bool, now: Instant, instance_now_ms: u64, moderated: u8, clip_ready: bool) -> bool`,
    for spec § 6 rules 1 to 5. Rule 4 is 2.5 s per sender by local receive time.
  - In `gate.rs`: `pub struct ClockOffset` with `fn observe(&mut self, sent_local_ms: u64, recv_ts: u64)` and
    `fn instance_now_ms(&self, local_ms: u64) -> u64`. It is the median of the last 16 own-upload offsets.
  - In `clip.rs`: `pub fn validate_clip(bytes: &[u8]) -> Result<Arc<[i16]>, ClipError>`. It checks RIFF, a `fmt `
    PCM 1, 1 channel, 48 000 Hz and 16 bits, then at most 480 000 samples.
  - In `clip.rs`: `pub fn canonical_wav(samples: &[i16]) -> Vec<u8>`.
  - In `clips.rs`: `ClipStore::{put, get, delete, delete_community, mark_bad, is_bad}`.
  - `features::soundboard::{name_key, normalise_name}`, re-exported from the core for Task 10.
  - On op 54 bringing a new server mute or deafen for a user who is playing, emit `SoundEvent::StopUser`.

- [ ] **Step 1: Write the failing unit tests.**
  - `gate_drops_backfilled_plays`.
  - `gate_drops_plays_older_than_5s_by_instance_clock`.
  - `gate_drops_moderated_sender`.
  - `gate_receiver_cooldown_2_5s`.
  - `gate_skips_uncached_and_bad`.
  - `clock_offset_median_resists_one_outlier`.
  - `validate_clip_rejects_each_bad_shape`: stereo, 44.1 kHz, 8-bit, non-PCM, a truncated header, and 480 001
    samples.
  - `canonical_wav_round_trips_through_validate`.
  - `add_error_maps_each_code`.
  - `leaving_a_community_drops_its_catalog_and_clips` (Review Focus 5).
  - `new_mute_of_a_playing_user_emits_stop_user`.
  - `sound_entry_carries_its_uploader`.
  - `apply_result_reads_assets_and_plays` (in `dc/sync/timeline.rs`; a 6-element result still decodes).
- [ ] **Step 2: Write the failing dillad-backed tests** in `tests/soundboard.rs`:
  - `assets_group_created_lazily_and_race_joins_winner`;
  - `add_then_other_online_device_has_entry_and_clip`;
  - `joiner_gets_snapshot_from_committer`;
  - `cap_49th_add_is_limit_error`;
  - `remove_drops_entry_and_clip_on_both`;
  - `timed_out_member_cannot_add_or_play`;
  - `play_reaches_other_client_as_event_and_cooldown_429_maps`.
- [ ] **Step 3:** run `cargo test -p dilla-client --lib --locked -- soundboard apply_result` (then the ignored ones,
  below) and see them fail.
- [ ] **Step 4:** implement as listed.
- [ ] **Step 5:** run the WASI rebuild and the test host build (Global Tests), then:
  - `cargo test -p dilla-client --lib soundboard --locked`;
  - `DILLA_E2E_HOST_DATA_ROOT=/var/tmp/dci-1000/dw cargo test -p dilla-client --test soundboard --locked -- --ignored`;
  - `cargo test -p dilla-client --locked`.

  All pass.
- [ ] **Step 6:** commit `client: server sounds — adding, the catalog, plays and the clip store`.

### Task 9: The canonical clip and playback into the call (sonnet implementer · opus review)

**Files:**
- `dd/soundboard/clip.rs` (new). Its error type is `DecodeError`, so that it does not clash with `dc`'s `ClipError`
  (pre-flight F28):
  - `pub struct Selection { pub start_ms: u32, pub end_ms: u32 }`.
  - `pub struct Decoded { pub mono: Vec<f32> /* 48 kHz */, pub duration_ms: u32 }`.
  - `pub fn decode_file(bytes: Arc<Zeroizing<Vec<u8>>>, mime: &str) -> Result<Decoded, DecodeError>`:
    - through `open_audio` (`dd/attachments/media.rs:123`);
    - downmix by averaging the channels;
    - resample with `dilla_media::resample::Linear` (below);
    - refuse over 50 MB in or 10 minutes decoded.
  - `pub fn level(samples: &mut [f32])`: RMS levelling to −20 dBFS, peak-limited to −1 dBFS. Silence stays silent.
  - `pub fn canonical(decoded: &Decoded, sel: Selection) -> Result<(Vec<u8>, u32), DecodeError>`: trims to `sel` and
    refuses over 10 000 ms or under 10 ms; levels; quantises to i16; returns
    `dilla_client::…::canonical_wav(..)` and `duration_ms`.
  - `pub fn waveform(decoded: &Decoded, buckets: usize) -> Vec<f32>`: peak per bucket, for the dialog.
- `dm/resample.rs` (new): `dm/devices.rs`'s private `Linear` (:1014) moves here as `pub`, and `devices.rs` uses it
  from here. There is one copy, not two (pre-flight F16).
- `dm/room.rs`: `pub fn playout(&self) -> Option<PlayoutSink>` on `Call`.
- The recording sink (pre-flight F18), in `dm/playout.rs`, behind a new `testing` feature of `dilla-media`
  (`[features] testing = []`, compiled under `#[cfg(any(test, feature = "testing"))]`):
  - `pub enum SinkCall { Push { source: String, samples: usize }, Remove(String), Group { source: String, group: String }, Gain { group: String, gain: f32 } }`;
  - `PlayoutSink::recording() -> (PlayoutSink, Recorder)`: a working sink that also appends every `push`, `remove`,
    `group` and `set_gain` to the `Recorder`;
  - `Recorder::calls(&self) -> Vec<SinkCall>`, in order;
  - `dilla-desktop` gains a `testing` feature that enables `dilla-media/testing`, and `dd/voice/session.rs` accepts
    a sink override under it, so a test can hand the media session a recording sink. Task 9's unit tests use it in
    place of a hand-written fake, and Task 11 uses it end to end.
- `dd/voice/session.rs`:
  - `Command::Sound(SoundCommand)` with
    `pub enum SoundCommand { Play { source: String, samples: Arc<[i16]> }, Stop { source: String }, StopAll, Gain(f32) }`;
  - a feeder on the session loop (R10) pushes 10 ms frames per active source;
  - every source is grouped as `soundboard` with gain `volume / 100.0`;
  - with no free slot (`sink.sources() >= 16`), a play is skipped;
  - the call ending runs `StopAll` and drops the feeder (Review Focus 3);
  - its tests live in a `#[cfg(test)] mod soundboard_feed` inside `session.rs`, so that the `soundboard` test
    filter runs them (pre-flight F15).
- `dd/soundboard/player.rs` (new): subscribes to `sound_events` and drives `SoundCommand`s.
  - Sources are `sound:<user hex>` for plays and `sound:preview` for preview.
  - **Preview** (pre-flight F13; R9): `pub fn preview(&self, samples: Arc<[i16]>)` plays a clip on source
    `sound:preview`, in group `soundboard`, replacing any preview already playing; `pub fn stop_preview(&self)`
    removes it. Preview sends no play and needs no catalog entry, so the add dialog previews its selection with it
    too. It honours deafen and volume 0 like a play.
  - Nothing plays while deafened, at volume 0 (and nothing is decoded then), or when the sender is muted for me
    (volume 0 in `VoiceValues`).
  - A new play of the same user replaces; a stop with the current `play_id` clears; `StopUser` clears.
  - A sound playing when its entry is dropped plays out.
- `dd/voice/session.rs` `speaking_set` callers (:1598, :1640, :1651) merge the devices whose sound is playing, for the
  clip's length.
- Tests: units in `dd/soundboard/clip.rs` and `player.rs`. Fixtures (pre-flight F14):
  - `tone.wav` is **generated in the test**: 12 s, 44.1 kHz, stereo, 16-bit, written to a temp dir under
    `/home/thim/.cache/dg` (it would be about 2.1 MB, too large to commit).
  - The compressed ones are committed under `D/dilla-desktop/tests/fixtures/sounds/`: `tone.mp3`, `tone.ogg`
    (Vorbis), `tone.opus.ogg` and `tone.flac`, each 12 s, 44.1 kHz stereo, **at most 1 MB each**, generated once by
    a committed script `D/dilla-desktop/tests/fixtures/sounds/make.sh` with `ffmpeg` (installed with `libmp3lame`,
    `libvorbis`, `libopus` and `flac`; `sox` is not installed).

**Interfaces:**
- Consumes: Task 8's `canonical_wav`, `validate_clip`, `SoundEvent`, `Client::soundboard().clip()` and
  `SoundboardState.volume`.
- Produces:
  - `clip::{decode_file, canonical, waveform, level, Selection, Decoded, DecodeError}`;
  - `dilla_media::resample::Linear`, `Call::playout`, and `SoundCommand`;
  - `soundboard::player::Player::start(client, session)`, with `Player::preview(samples: Arc<[i16]>)` and
    `Player::stop_preview()`;
  - the `testing` features of `dilla-media` and `dilla-desktop`: `PlayoutSink::recording()`, `Recorder`, `SinkCall`,
    and the media session's sink override.

- [ ] **Step 1: Write the failing tests.**
  - `each_format_becomes_a_canonical_clip_within_10s_and_2mib`: for every fixture, a selection of 0 to 12 000 ms is
    refused, while 0 to 10 000 passes `validate_clip`, at 480 000 samples and under 2 097 152 bytes.
  - `levelling_handles_silence_and_full_scale_and_tiny_selections` (Review Focus 1).
  - `oversized_input_refused`: 50 MB + 1 byte.
  - `mix_uses_soundboard_gain_group`: the recording sink records `group(source, "soundboard")` and
    `set_gain("soundboard", 0.8)` at volume 80.
  - `preview_plays_on_the_preview_source_and_stop_preview_removes_it`.
  - In `dilla-media`: `recording_sink_logs_every_call_in_order`, and the existing `devices.rs` resampler tests pass
    against `resample::Linear`.
  - `same_user_play_replaces`, `stop_with_current_play_id_clears`, `stop_with_old_play_id_ignored`.
  - `volume_zero_does_not_decode`, `deafened_plays_nothing`, `muted_for_me_plays_nothing`.
  - `no_free_slot_skips`.
  - `leaving_the_call_stops_every_sound_and_its_feeder` (Review Focus 3).
  - `playing_sound_lights_the_senders_ring_for_its_length`.
- [ ] **Step 2:** run `cargo test -p dilla-desktop --lib --features testing --locked -- soundboard` and see them
  fail. The filter matches `dd/soundboard/*` and `voice::session::soundboard_feed`.
- [ ] **Step 3:** implement as listed.
- [ ] **Step 4:** run:
  - the Step 2 command;
  - `cargo test -p dilla-media --features testing --locked`;
  - `cargo test -p dilla-media --locked` (the default build has no recording sink);
  - `cargo test -p dilla-desktop --lib --locked` (the default build still compiles).

  All pass.
- [ ] **Step 5:** commit `desktop: sounds are levelled clips mixed into the call`.

### Task 10: The soundboard button, picker and add dialog (opus · layout; follows the interface spec exactly)

**Files:**
- `D/design/icons.ts`:
  - vendor `upload`, `drum`, `zap`, `flame`, `star`, `heart`, `frown`, `trophy`, `thumbs-up`, `thumbs-down`, `clock`,
    `gift`, `bug`, `wind` and `disc` from Lucide 1.57.0;
  - for each, a `sha256sum` line in the header table and a comment `// Soundboard (2026-12-13).`;
  - then run `node scripts/gen-gpui-tokens.mjs`.
- `D/strings/soundboard.ts` (new), spread into `en.ts`, then run `node scripts/gen-gpui-strings.mjs`. The keys and
  copy, exactly:
  - The picker:
    - `soundboard.name` "soundboard" (the button's and the dialog's accessible name);
    - `soundboard.search` "Search sounds";
    - `soundboard.favourites` "Favourites";
    - `soundboard.volume` "Soundboard volume";
    - `soundboard.add` "Add sound".
  - The empty state:
    - `soundboard.empty` "No sounds yet";
    - `soundboard.emptyBody` "Add a short clip and anyone in a call here can play it for the room.";
    - `soundboard.arriving` "Sounds are on their way. They arrive when another member is online.".
  - Tiles:
    - `soundboard.play` "play {name}";
    - `soundboard.stop` "stop {name}";
    - `soundboard.preview` "preview";
    - `soundboard.star` "favourite";
    - `soundboard.denied` "You can't play sounds in this channel.";
    - `soundboard.unavailable` "This sound can't be played.".
  - Press notices: `soundboard.cooldown` "Wait a moment before playing another sound." and `soundboard.forbidden`
    "You can't play sounds right now.".
  - The add dialog, first part:
    - `soundboard.add.title` "Add sound";
    - `soundboard.add.lead` "Everyone in {server} can play it in a call.";
    - `soundboard.add.drop` "Drop an audio file here";
    - `soundboard.add.choose` "Choose file";
    - `soundboard.add.formats` "MP3, OGG, WAV or FLAC. You trim it to 10 seconds or less in the next step.";
    - `soundboard.add.unreadable` "This file can't be read as audio.";
    - `soundboard.add.replace` "Replace".
  - The add dialog, trim and name:
    - `soundboard.add.range` "{start} – {end}";
    - `soundboard.add.length` "{length} s of 10 s";
    - `soundboard.add.start` "start";
    - `soundboard.add.end` "end";
    - `soundboard.add.playSelection` "Play the selection";
    - `soundboard.add.icon` "Choose an icon";
    - `soundboard.add.taken` "There is already a sound called {name}.";
    - `soundboard.add.levelled` "Levelled to voice loudness when added.";
    - `soundboard.add.tooLong` "Shorten the selection to 10 seconds or less.".
  - Adding:
    - `soundboard.add.adding` "Adding…";
    - `soundboard.add.added` "Added {name}";
    - `soundboard.add.limit` "This server already has 48 sounds.";
    - `soundboard.add.tooLarge` "This sound is too large to add.";
    - `soundboard.add.forbidden` "You can no longer add sounds here.";
    - `soundboard.add.cancel` "Cancel";
    - `soundboard.add.cap` "48 of 48 sounds. Remove one to add another.".
  - The tile menu (pre-flight F12; the copy is Jonas's, below):
    - `soundboard.menu.favourite` "Favourite";
    - `soundboard.menu.unfavourite` "Unfavourite";
    - `soundboard.menu.preview` "Preview";
    - `soundboard.menu.remove` "Remove sound".
  - The remove dialog:
    - `soundboard.remove.title` "Remove {name}?";
    - `soundboard.remove.body` "It is removed for everyone in {server}. This can't be undone.";
    - `soundboard.remove.cancel` "Cancel";
    - `soundboard.remove.confirm` "Remove sound";
    - `soundboard.remove.removed` "Removed {name}".
- `dd/voice/panel.rs`:
  - the action row (:602-628) gains a third `flex_1` button with id `voice-dock-soundboard` and `IconName::LayoutGrid`;
  - `action()` takes an `on_press` closure instead of the hard-wired `toggle_share`;
  - the button is pressed while the picker is open and disabled while deafened;
  - drawn only in community calls: no DM or group DM;
  - update the R1 doc comment (:567).
- `dd/soundboard/mod.rs`, `picker.rs`, `add.rs` and `waveform.rs` (new); metrics in a `m` module.
- `D/dilla-desktop/tests/soundboard.rs` (gpui tests).

**Interfaces:**
- Consumes: Task 8's `Soundboard` (with `remove`), `SoundboardState` (with `SoundEntry.uploader`) and
  `AddError`/`PlayRefused`; Task 9's `clip::*` and `Player::preview`/`Player::stop_preview`; Task 2's `name_key`,
  through Task 8's `features::soundboard::name_key` re-export.
- Produces the ids:
  - `voice-dock-soundboard`, `soundboard-picker`, `soundboard-search`, `soundboard-grid`, `soundboard-tile-<n>`,
    `soundboard-volume`, `soundboard-add`;
  - `add-sound-dialog`, `add-sound-drop`, `add-sound-choose`, `add-sound-wave`, `add-sound-start`, `add-sound-end`,
    `add-sound-play`, `add-sound-icon`, `add-sound-name`, `add-sound-submit`.
- Behaviour is the interface spec's, section by section:
  - the picker: 380px, anchored 8px from the sidebar's left edge and above the panel; 10px padding, 12px gaps;
    search, favourites, the server's sounds, footer;
  - the tile states table, three per row, 6px apart, 34px tall (two per row since Jonas, 2026-12-14);
  - the add dialog's two steps, the waveform, the icon popover (24 icons, eight a row, 30px cells);
  - "selection too long", adding, added (`sFlash`, toast);
  - the accessibility section.
- Sizes and colours are the spec's tokens. A file of 10 s or less starts fully selected; a longer one starts with its
  first 10 s.
- Disabled tiles carry `soundboard.denied` without `use_soundboard` in the call's channel. "Add sound" shows only
  with `manage_sounds`.
- The "arriving" line replaces "No sounds yet" while `live_refs > 0 && !complete`.
- Under the grid, the press notices show for 3 s.
- A name in the catalog with `suffix == 2` shows " (2)" after it.
- **The tile menu and removal (Jonas, 2026-12-13; use this exact copy).** There is no rename and no icon change;
  both come later.
  - **Opening:** right-click a tile, or press the menu key or Shift+F10 on the focused tile. Use the existing context
    menu component and style. Esc closes it, and focus returns to the tile. Ids: `soundboard-tile-menu`,
    `soundboard-menu-favourite`, `soundboard-menu-preview`, `soundboard-menu-remove`.
  - **Items, in order:**
    - "Favourite" or "Unfavourite";
    - "Preview" (only I hear it, through Task 9's `Player::preview`, not a play to the call);
    - a divider;
    - "Remove sound" in `color::DANGER`.
  - "Remove sound" shows only to the sound's uploader (`SoundEntry.uploader` is you) and to holders of
    `manage_sounds`. For everyone else, both the divider and the item are absent.
  - **Confirm dialog** (`soundboard-remove-dialog`), all copy from the `soundboard.remove.*` keys above:
    - title "Remove {name}?";
    - body "It is removed for everyone in {server}. This can't be undone.";
    - buttons "Cancel" and a danger "Remove sound" (`soundboard-remove-confirm`).
  - **On confirm:** call Task 8's `Soundboard::remove`. If the sound is playing locally, stop it at once. On success,
    show the toast "Removed {name}". On failure, keep the dialog open and show the error line under the body.
  - **At the cap** (48 live references): "Add sound" is disabled, with "48 of 48 sounds. Remove one to add another."
    next to it (id `soundboard-add-cap`, key `soundboard.add.cap`), in the muted text style.

- [ ] **Step 1: Write the failing gpui tests** (reduced motion on). They seed state through the test fixtures, and
  every fixture is one the shipping client can reach:
  - `the_button_is_third_and_opens_the_picker_with_search_focused`;
  - `the_button_is_disabled_while_deafened`, `no_button_in_a_dm_call`;
  - `typing_filters_both_sections`;
  - `favourites_hidden_when_none`, `f_toggles_favourite`;
  - `a_press_plays_and_a_second_press_stops`;
  - `the_grid_is_one_tab_stop_with_arrows`;
  - `cooldown_notice_shows_for_3s`;
  - `empty_state_with_and_without_add`, `arriving_line_while_incomplete`;
  - `a_denied_overwrite_while_open_disables_the_tiles` and `a_held_enter_sends_one_play` (Review Focus 4; a held
    key's `is_held` repeat is ignored);
  - `esc_closes_and_focus_returns_to_the_button`;
  - In the add dialog:
    - `add_dialog_unreadable_file_message`;
    - `a_long_file_starts_with_its_first_10s`;
    - `handles_move_0_1s_and_1s_with_shift`;
    - `too_long_turns_warn_and_disables_add`;
    - `the_name_check_folds_case_and_nfc` (Review Focus 2);
    - `limit_error_keeps_the_dialog_with_its_message`;
    - `added_closes_flashes_and_toasts`;
    - `icon_popover_arrows_enter_esc`.
  - For the tile menu and removal:
    - `the_tile_menu_opens_by_right_click_and_by_shift_f10_and_esc_returns_focus`;
    - `the_menu_items_are_favourite_preview_divider_remove_in_order`;
    - `remove_shows_only_for_the_uploader_and_manage_sounds`;
    - `preview_plays_locally_and_sends_no_play`;
    - `the_remove_dialog_has_the_exact_copy`;
    - `confirming_remove_stops_a_playing_sound_and_toasts`;
    - `a_failed_remove_keeps_the_dialog_with_its_error`;
    - `at_48_sounds_add_is_disabled_with_the_cap_line`.
- [ ] **Step 2:** run `cargo test -p dilla-desktop --test soundboard --features testing --locked` and see them fail.
- [ ] **Step 3:** vendor the icons, add the strings, and regenerate both.
- [ ] **Step 4:** implement the button, the picker and the dialog. Use:
  - the popover placement of `ui/popover.rs` with `deferred(anchored())`;
  - `Dialog::new(..).width(..).can_close(!adding)`;
  - `Slider` for the volume;
  - `cx.prompt_for_paths` and `.on_drop(ExternalPaths)` as `dd/attachments` does;
  - the `share_picker`/`reactions::grid` `grid_next` pattern with three columns.
- [ ] **Step 5:** run:
  - `cargo test -p dilla-desktop --test soundboard --features testing --locked`, then
    `cargo test -p dilla-desktop --test voice --locked`;
  - `cargo test -p dilla-parity --test screen no_window_coordinates_in_screens --locked`;
  - `node scripts/gen-gpui-tokens.mjs --check`;
  - `node scripts/gen-gpui-strings.mjs --check`;
  - `node --test D/strings/*.test.ts D/design/*.test.ts`.

  All pass.
- [ ] **Step 6:** commit `desktop: the soundboard — play, favourite and add server sounds in a call`.

### Task 11: Two clients end to end, chaos scenarios and log checks (opus · E2EE)

**Files:**
- `D/dilla-desktop/tests/soundboard_e2e.rs` (new), dillad-backed, `#[ignore = "needs dillad: …"]`, using
  `dilla_client::testing::host` (`start_host_with_sfu`, `sign_up`, `community`, `second_device`).
- `testkit/scenarios/assets-joiner-offline.scn`, `assets-remove-races-play.scn` and `assets-kick-during-call.scn`.
- `testkit/src/scenario/{parse,run}.rs`: the verbs `asset_add`, `asset_remove`, `play` and `expect_catalog`, plus
  `expect_played`/`expect_not_played`. Document them in `02` § Testkit scenario DSL.

**Interfaces:**
- Consumes everything above, in particular Task 9's recording sink and Task 1's wire-8 testkit
  (`testkit/src/ds/remote.rs`).

- [ ] **Step 1: Write the failing e2e tests:**
  - `a_adds_b_online_sees_it_and_hears_a_press`: assert on B's sink receiving `sound:<A hex>` frames, through Task
    9's `PlayoutSink::recording()` handed to B's media session (the `testing` feature);
  - `b_joins_later_and_gets_the_snapshot`;
  - `a_moderator_removes_it_and_both_caches_are_gone`;
  - `a_server_mute_mid_sound_stops_it_on_b`.
- [ ] **Step 2: Write the three scenarios:**
  - a joiner while every other device is offline; then one comes online and answers;
  - a remove racing a play;
  - a kick during a call with a play in flight.
- [ ] **Step 3:** run them and see them fail. Use `cargo run -p dilla-testkit -- testkit/scenarios/assets-*.scn`
  and the ignored test command below.
- [ ] **Step 4:** fix what they find. Each fix goes into the owning task's files, with a test there.
- [ ] **Step 5:** run the WASI rebuild and the test host build (Global Tests), then:
  - `DILLA_E2E_HOST_DATA_ROOT=/var/tmp/dci-1000/dw cargo test -p dilla-desktop --test soundboard_e2e --features testing --locked -- --ignored`;
  - the scenarios;
  - `grep -rn` over the captured dillad and desktop logs of these runs for every asset, blob and play id hex the
    tests used, which must find nothing.
- [ ] **Step 6:** commit `tests: two clients play server sounds; joiner, race and kick scenarios`.

### Task 12: Docs, shots and release notes (sonnet for shots, haiku for docs)

**Files:**
- `docs/superpowers/specs/2026-12-12-soundboard-design.md`:
  - "5 seconds" becomes 10 s (:63, :72-73, :75 `"3.6 s of 10 s"`, :89);
  - its "Not designed yet" section points to the 2026-12-13 spec. Item 5 records Jonas's tile menu and remove dialog
    (2026-12-13); rename and change icon stay open.
- `docs/user/voice.md`: a new "## Soundboard" section before "## Sounds" (:435). It covers:
  - the button;
  - playing and stopping;
  - favourites;
  - your volume;
  - adding (formats, 10 s, levelled, 48 per server, names);
  - who may do what (the two permissions);
  - "sounds are on their way";
  - and that a server mute or timeout stops your sounds.
  - removing a sound (the tile menu, by right-click or Shift+F10, for its uploader and Manage-sounds holders) and the
    48-sound cap.
  - Add Known limits (:528): sounds cannot be renamed, or given a new icon, yet.
- `docs/user/desktop.md`: one line in the voice part.
- `README.md` "What works today" (:86): the soundboard in the voice row. "What is not there yet" (:104): renaming
  sounds.
- `docs/user/screenshots/manifest.json` and new shots `soundboard.png` and `add-sound.png`, through
  `npm run docs:shots:desktop`, from a fixture reachable from the shipping client. Add native goldens
  `soundboard-open` and `add-sound-trim` under `D/parity/references/linux/native/`, blessed once and looked at.
- `D/dilla-desktop/Cargo.toml`: `0.2.0-alpha.37`.
- `docs/releases/server/0.3.0.md`:
  - "Before you upgrade": migrations 00063 (wire-8 sessions), 00064 (the two permissions for `@everyone`), 00065
    (community asset references), 00066 (the assets group kind) and 00067 (the sound upload classes), with no
    rollback without a database restore; every desktop must update (wire 8) (pre-flight F27).
  - "What changes": server sounds, the two permissions on for everyone.
  - "Protocol": wire 8, with the `07` row in brief.
  - It ends with `Wire: 8`.
- `docs/releases/desktop/0.2.0-alpha.37.md`:
  - "Needs server v0.3.0 (wire 8)";
  - bullets: the soundboard button, playing, favourites, adding, removing (tile menu);
  - "Please check" items: add a sound and hear it on a second account; a joiner gets the sounds; a server mute stops
    a sound;
  - it ends with `Wire: 8`.

- [ ] **Step 1:** check `git tag -l 'server-v*'` and `D/dilla-desktop/Cargo.toml`, and adjust the two versions if
  another release landed.
- [ ] **Step 2:** add the goldens and docs shots. Name each beside its drawing in the task report, for Jonas:
  `soundboard-open` beside `docs/design/signal/voice-panel/png/soundboard.png`, and `add-sound-trim` beside
  `png/add-sound.png`.
- [ ] **Step 3:** write the docs and the release notes (this is where `check:release-notes`, red since Task 1, turns
  green), then run `npm run check:docs`, `npm run check:release-notes`,
  `node --test scripts/check-release-notes.test.mjs` and `npm run check:docs-shots`.
- [ ] **Step 4:** run:
  - `node scripts/gen-gpui-tokens.mjs --check`;
  - `node scripts/gen-gpui-strings.mjs --check`;
  - `npm run vectors` with no diff;
  - `npm run target:cap`;
  - `df -h /home`;
  - `npm run ci:local`.

  All are green.
- [ ] **Step 5:** commit `desktop alpha.37 + server v0.3.0: the soundboard (wire 8)`, listing the goldens that
  changed in the body.

## Follow-ups (not in this plan)

- **Rename and change icon (needs Jonas).** Removal is in Task 10, as Jonas specified on 2026-12-13. Renaming a sound
  and changing its icon come later, and need his design.
- **Spec errata for Jonas** (deliberate deviations, both recorded in Rulings): pairing groups keep classes 0 to 2
  (R2, pre-flight F25), and the spec's migration "00063" ships as 00064 (R7, pre-flight F1).
- Whether `GET …/assets-group` folds into the community snapshot.
- Whether `PlayoutSink`'s 16 slots need raising for busy calls.
- An Ogg Opus canonical format (`format` 1) once an encoder is checked.
- Batch Adds on community join for the assets group (R4 uses external commits, like channels).
