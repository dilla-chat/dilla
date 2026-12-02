# Batch 4: Daily Friction Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fix what a small community hits every day: two release flakes first (#221, #220), then catching up after
being away (a "new messages" divider, jump to first unread, mark unread, per-thread unread, replies as mentions, an @
rail tile with a mentions inbox), group DMs from the picker, device-local blocking, and voice moderation that a
modified client cannot bypass (server mute, deafen, move and disconnect, logged in the moderation log). Plus the
permissions docs fixed. One branch, one PR.

**Architecture:**
- **Read state** stays in the client core (`core/dilla-core`). It gains:
  - a per-(group, thread root) marker table, seeded from the group marker so an upgrade marks nothing unread;
  - a marker that can move backwards;
  - replies to you as mentions;
  - a device-local block list;
  - a mentions query.
  `activity()` keeps its 6-element rows, but counts top-level unread only and leaves blocked senders out.
- **Voice moderation** is server state in two new tables. Every grant path (`grantFor`, `admitGrant`,
  `reconcileOutcome`) reads it, so the SFU enforces it. Changes go out through the existing `RequestSync` grant push and
  op 54.
- **Move and disconnect** reuse the AFK pending-cut path with two new reason codes (4 and 5) and a sixth snapshot
  element, `moved_to`.
- **The Bot** gets each action from a stored event table as `bot_event` kind 11, live and replayed in every cold-start
  snapshot. It seals each into its own state area, and a new sealed page (app op 165) shows them in the Moderation log.

**Tech Stack:**
- Go: dillad `internal/api`, the store (SQLite and Postgres, goose migrations), the Bot (`cmd/dillabot`,
  `internal/bot/service`), `internal/media` (pion/rtp and LiveKit's samplebuilder).
- Rust 2024: `dilla-core` (rusqlite), `dilla-client`, `dilla-media`, and the GPUI desktop (`dilla-desktop`).
- The CBOR wire, and Markdown docs.

**Spec:** `docs/superpowers/specs/2026-12-02-batch-4-daily-friction-design.md`, commit `a1b7eb4d8`. It is binding: it
records Jonas's decisions and the controller's calls.

## Global Constraints

### Branch, PR and builders

- Branch `feat/batch-4-daily`, one PR against `main`.
- Execution is subagent-driven: two builders in parallel lanes, on disjoint files (see the lane table).

### Flakes and tests

- **Flakes are bugs.** No retries, no raised timeouts, no sleeps in tests.
- The #220 allow-list in `cmd/dilla-mediabot/main_test.go` (the `switch` at ~302-311) is never widened.
- **Every task has a test that fails without its change.** Run it and see it fail before implementing.

### Privacy and logging

- **Never log** E2EE content, drafts, names, keys, chords, pixels, window titles, message excerpts or block-list entries.
- Server and Bot logs carry ids, counts and outcome codes only.
- A block is never sent to the instance or to the person blocked, and never logged.

### Strings

- **New user-visible strings** go through `clients/desktop/dilla-desktop/src/strings.rs`.
- T8 adds every key this plan lists, in one commit, so the sorted table has one owner per wave.
- A builder who needs a key T8 lacks stops and reports it. The controller adds it between waves.
- Wording follows the house style: sentence case, curly apostrophes, and the action labels of `shell.message.*` in
  lower case.

### Compatibility rulings (from the code)

- **op 50 `voice_state` never carries moderator bits.** The shipped alpha.8 desktop refuses an op-50 frame whose
  flags exceed 31 and drops it (`gateway/frames.rs:382`, `:643`). That would freeze a moderated member's voice state on
  every older client. Moderator state therefore travels as:
  - `GET /v1/communities/{id}/voice-moderation`, and
  - an op 54 `community_changed` nudge.
  The new client still widens op 50 to accept and mask unknown bits. That meets the spec's "unknown bits are ignored".
- **The AFK snapshot gains two reason codes and one element.** Reasons are `4` (a moderator moved you) and `5` (a
  moderator disconnected you). The sixth element is `moved_to(bstr16|null)`. An older desktop reads 4 and 5 as its
  generic `2`, as protocol/09 allows ("a client reads any value it does not know as pending"). Its `decode_afk` reads
  `at_least(3)`, so a sixth element is fine.
- **Voice cases get their own Bot page and state area.** The alpha.8 desktop decodes moderation-log page 60 (app op 160)
  strictly (`state/bot_admin.rs:595-604`), so one voice row there would fail the whole page. Voice cases are app op
  `165` (v1 op `65`) in Bot state area `10`, offered as `FeatureExisting` with `view_audit_log`.
- **Core tables are additive.** The core stays at schema 13, so a rollback to alpha.8 still opens the store. The thread
  markers and the block list are created in `migrate_conn` (`client/schema.rs:530`). The thread-marker seed runs once,
  under the `app_meta` key `thread_read_v1`. This is the precedent of `ensure_leaf_checked`.

### Server schema

- One goose migration `00059_voice_moderation.sql` per dialect, plus the schema file `052_voice_moderation.sql` per
  dialect. Each has a migration test.

### Build environment and formatting

- **Build env:** `CARGO_TARGET_DIR=$PWD/target CC=clang CXX=clang++ CARGO_BUILD_JOBS=4`.
  - One cargo command at a time, never chained or backgrounded within a task. Lanes share `target/`, and cargo's lock
    serialises them.
  - After each build or test run, delete `target/debug/incremental`. Never `cargo clean`.
- **Real-server Rust tests** (`dilla-client/tests/*`, `dilla-media --test call`) need, once per session, from the repo
  root:
  ```sh
  cargo build -p dilla-core-wasi --target wasm32-wasip1 --release --locked
  go build -o target/dilla-testhost ./cmd/dilla-testhost
  go build -tags dilla_testhost -o target/dillabot ./cmd/dillabot
  cargo build -p dilla-bot-core --release --locked
  export DILLA_TESTHOST="$PWD/target/dilla-testhost" DILLA_CORE_WASI="$PWD/target/wasm32-wasip1/release/dilla_core_wasi.wasm"
  ```
  This is what `EXTRA_JOBS['desktop-gpui']` in `scripts/ci-local-plan.mjs` does. ffmpeg must be on PATH. Rebuild the
  test host after any server task lands.
- **Format:** `rustfmt --edition 2024 <your files>` and `gofmt -w <your files>`, nothing else. Each builder formats and
  stages only its own files.

### Goldens

- A desktop builder blesses (`DILLA_PARITY_BLESS=1`) only the goldens of its own screen.
- T13's rail change re-blesses every rail-bearing golden, after T15 has committed (the controller sequences it).
- A fixture never sets a divider, so no existing timeline golden gains one.

### Git

- Plain, separate git commands (the worktree guard refuses chained ones).
- `git commit -s` with the session's attribution trailers.
- Commit style: `area: sentence`. No push before T17.

### Review tiers

- **Opus builds and reviews** T2 (#220), T4 and T6 (voice moderation server: authz and the SFU), T10 (the Bot feed,
  sealed cases, protocol) and T9 (the block ring path).
- **Sonnet** builds and reviews the rest. T8 gets a haiku build.
- **T17:** haiku docs and an opus whole-branch review.

### Before push

- `npm run ci:local -- --changed` is green before the push (T17).

## Review Focus

1. **The upgrade marks old thread replies unread.** A store that read its channels under the old rule (the group marker
   covered thread replies) must show no thread unread after upgrading.
   - T3 `an_upgraded_store_keeps_old_thread_replies_read`.
2. **Escaping a server mute.** The mute must stand through each of these:
   - leaving and rejoining the call or the community;
   - reconnecting with a token minted before the mute;
   - a moderator-muted moderator trying to unmute themselves.
   Tests:
   - T4 `TestAServerMuteSurvivesLeavingAndRejoiningTheCommunity`;
   - T4 `TestARejoinTokenOfAMutedMemberHasNoMicrophone`;
   - T4 `TestServerMuteNeedsAHigherRole` (the self case).
3. **Undo restores the call live.** After unmute the member's microphone is heard again without rejoining. After
   undeafen they hear the room again.
   - T4 `TestARevokedSubscribeDropsTracksAndARestoredOneResubscribes`;
   - T12 `a_revoked_and_restored_microphone_is_published_again`.
4. **The first unread is not in the loaded page.** Someone away for 300 messages presses "Jump to first unread". The log
   loads earlier pages until the divider row exists, then scrolls to it. It never jumps to the oldest loaded row
   instead.
   - T11 `jump_to_first_unread_loads_earlier_until_it_reaches_the_divider`.
5. **A blocked person reaches you anyway.** None of these may ring, notify, count, or appear in the @ tile or the inbox:
   - an `@everyone`, a role mention or a reply from them;
   - a group-DM call they start.
   A ring from someone else in the same group still rings. Tests:
   - T5 `a_blocked_senders_messages_count_nowhere`;
   - T9 `a_ring_from_a_blocked_caller_never_rings`.

## Lanes and models

| Task | Lane | Builder | Review | Runs beside |
|---|---|---|---|---|
| T1 Flake #221: privacy check reads attribute values | A | sonnet | sonnet | T2 |
| T2 Flake #220: root-cause the malformed-prefix drop | B | opus | opus | T1 |
| T3 Core: thread markers, marker that moves back, replies as mentions | A | sonnet | sonnet | T4 |
| T4 Server: voice-moderation state, mute and deafen in the SFU | B | opus | opus | T3 |
| T5 Core: block list and the mentions query | A | sonnet | sonnet | T6 |
| T6 Server: move and disconnect | B | opus | opus | T5 |
| T7 Client: unread plumbing and the mentions inbox | A | sonnet | sonnet | T8 |
| T8 Strings catalogue for the batch | B | haiku | sonnet | T7 |
| T9 Client: blocking (ring, notify, DM list) | A | opus | opus | T10 |
| T10 Bot feed kind 11, sealed voice cases, the log page | B | opus | opus | T9 |
| T11 Desktop: divider, jump, mark unread, thread counts | A | sonnet | sonnet | T12 |
| T12 Client: voice-moderation plumbing and media | B | sonnet | sonnet | T11 |
| T16 Group DMs from the picker | A | sonnet | sonnet | T14 |
| T14 Desktop: voice-moderation UI | B | sonnet | sonnet | T16 |
| T15 Desktop: blocking UI | A | sonnet | sonnet | T13 |
| T13 Desktop: @ rail tile and mentions inbox | B | sonnet | sonnet | T15 |
| T17 Docs, gpui9 notes, review, ci:local, push | controller | haiku docs, opus review | — | — |

Waves: (1) T1 ‖ T2, (2) T3 ‖ T4, (3) T5 ‖ T6, (4) T7 ‖ T8, (5) T9 ‖ T10, (6) T11 ‖ T12, (7) T16 ‖ T14, (8) T15 ‖ T13,
(9) T17. T1 is expected to land first; nothing waits on T2.

**Lane A owns:**
- `internal/bot/music/playback_end_test.go`;
- `core/dilla-core/src/client/{schema,messages,sync}.rs` and `core/dilla-core/tests/client_unread.rs`;
- `dilla-client`: `src/client.rs`, `state/{mod,unread,threads,dms}.rs`, `features/{threads,mentions,blocks,ring,notify,dms,mod}.rs`;
- `dilla-desktop`: `screens/timeline.rs`, `messages/{ui,actions}.rs`, `threads/*`, `keys.rs`,
  `user_settings/keyboard.rs`, `dms/{picker,home,privacy}.rs`, `members/mod.rs` and `voice/{menu,mod}.rs` (T15, wave
  8 only).

**Lane B owns:**
- `internal/media/**` and `cmd/dilla-mediabot/**`;
- `internal/api/{voicemod*,calls,callgrants,afk,bot_feed}*.go`, `internal/store/**`, `internal/sfu/grants_test.go`,
  `internal/gateway/codec.go` and `internal/dillad/routes.go`;
- `cmd/dillabot/**`, `internal/bot/{service,catalog,protocol}/**` and `protocol/**`;
- `dilla-desktop/src/strings.rs`;
- `dilla-client`: `state/{bot_admin,voice,ring,roles}.rs`, `features/{bot_admin,voice,voice_moderation,roles,members}.rs`,
  `gateway/frames.rs`, `http/routes.rs` and `sync/mod.rs`; also `features/mod.rs` in wave 6 (T12), while lane A's T11
  stays in the desktop crate;
- `dilla-media/src/room.rs`;
- `dilla-desktop`: `members/modlog.rs`, `voice/{menu,mod}.rs`, `members/mod.rs` and `user_panel.rs` (T14, wave 7),
  `screens/{rail,activity,mod,shell}.rs` (T13).

**Ordering inside lanes and across them:**
- `features/ring.rs` is T9's (wave 5) and then T12's (wave 6).
- `features/members.rs` is T14's (wave 7) and then T15's (wave 8).
- `voice/{menu,mod}.rs` and `members/mod.rs` are T14's (wave 7) and then T15's (wave 8).

---

### Task 1: Flake #221: the privacy check reads attribute values, not timestamps

**Files:**
- Modify: `internal/bot/music/playback_end_test.go:106-110`. New helpers go in the same file; `failed_track_test.go`'s
  `lockedLog` is not touched.

**Interfaces:**
- Produces (test package `music_test`):
  - `func logRows(t *testing.T, l *lockedLog) []map[string]any`: every JSON line, whatever its `msg`.
  - `func secretIn(rows []map[string]any, secrets []string) (key string, found bool)`:
    - It walks every key of every row except the top-level `time`, recursing into nested objects and arrays.
    - It renders each scalar with `fmt.Sprint`. JSON numbers decode as `float64`, so `98000` renders `98000`, and
      strings stay as they are.
    - It reports the first key whose rendered value contains a secret.

- [ ] **Step 1: Write the failing tests:**
  - `TestSecretInSkipsTheTimestamp`: `secretIn([{"time":"2026-12-02T10:49:00.098000123+01:00","msg":"bot music playback ended"}], {"98000"})` is not found.
  - `TestSecretInFindsADurationAttribute`:
    - `{"time":"…","duration_ms":98000.0}` is found, with key `duration_ms`;
    - `{"track":{"len":"97000"}}` is found, with key `len`;
    - `{"msg":"took 49000"}` is found, with key `msg`.
- [ ] **Step 2: Run them and see them fail:** `go test ./internal/bot/music -run 'TestSecretIn' -count=1` fails with
  "undefined: secretIn".
- [ ] **Step 3: Implement the helpers.** Replace the `strings.Contains(r.log.String(), secret)` loop at :106-110 with
  `secretIn(logRows(t, r.log), []string{"98000", "97000", "49000"})`. On a hit, the failure message names the key, not
  the whole log.
- [ ] **Step 4: Run and see them pass:**
  - `go test ./internal/bot/music -run 'TestSecretIn|TestPlaybackEndVerdicts' -count=1`;
  - `go test -race ./internal/bot/music -run TestPlaybackEndVerdicts -count=50`.
- [ ] **Step 5: Commit:** `bot: the playback-end privacy check reads attribute values, not timestamps (#221)`.

### Task 2: Flake #220: root-cause the malformed-prefix drop

**Files:**
- Modify:
  - `internal/media/decryptor.go` (`Counters` ~13-58, `DecryptFrame` ~99-130);
  - `internal/media/subscribe.go` (`depacketizer` 21-33, `decryptPackets` 91-136), only as step 2 decides;
  - `cmd/dilla-mediabot/main.go` (`report` ~50-56: the drop samples);
  - `cmd/dilla-mediabot/main_test.go`: may only add a `t.Logf` of the samples on failure. The allow-list `switch` at
    ~302-311 stays byte-identical.
- Test: `internal/media/media_test.go` (next to `h264Packets` ~546 and `receiveH264` ~581).

**Interfaces:**
- Produces:
  - `type DropSample struct { Codec string; Code string; Len int; Prefix [16]byte; PrefixLen int }`.
  - `func (c *Counters) DropSamples() []DropSample`: the last 8 drops.
  - The samples carry only clear codec header bytes (the SFrame clear prefix, which is never encrypted). They are never
    logged; the mediabot puts them in its JSON report as `drop_samples`.
- The fix's interface depends on step 2:
  - If H1 (pion's H.264 depacketiser keeps a half-filled FU-A buffer across a discarded sample): a fresh depacketiser
    per sample, behind `func newSampleBuilder(c webrtc.RTPCodecParameters) (*samplebuilder.SampleBuilder, error)` in
    `subscribe.go`.
  - If the cause is LiveKit's blank H.264 frame in a STAP-A: `FrameDecryptor` recognises the SIF trailer however the
    frame was packetised, through `func isSIF(payload, sif []byte, codec sframe.Codec) bool` in `decryptor.go`.

- [ ] **Step 1: Instrument.**
  - Test `TestADropKeepsItsCodecLengthAndPrefix`: a VP8 frame of 9 bytes (`5002009d012a8002e0`) through
    `DecryptFrame` gives one sample: `Codec "vp8"`, `Code "E_SFRAME_MALFORMED_PREFIX"`, `Len 9`, `PrefixLen 9`.
  - Implement it, and wire `drop_samples` into the mediabot report.
- [ ] **Step 2: Reproduce and root-cause.**
  - Run `go test ./cmd/dilla-mediabot -run TestTwoBotsDecryptEachOtherThroughTheSFU -count=30 -v`. Record k of 30 and
    every malformed sample.
  - Then script candidates through `receiveH264` and `decryptPackets` with `h264Packets`, no SFU:
    1. `TestAnFUAWithALostTailNeverLeaksIntoTheNextFrame` (H1): drop the last FU-A packet of frame f. Frame f+1 must
       decrypt, and the counts are `{"incomplete" or the auth drop of f only}`, never `E_SFRAME_MALFORMED_PREFIX`.
    2. `TestAnSFUInjectedBlankFrameInAStapAIsRecognisedAsSIF`: a STAP-A whose NALs are LiveKit's blank frame plus the
       SIF trailer (the bytes from `room.SifTrailer()`), between real frames. It counts as `sif`.
    3. Any packet sequence the samples point at (a reorder, a duplicate, padding inside an FU-A run).
  - The test that reproduces the captured prefix (same codec, length class and first bytes) names the cause.
  - **If no scripted sequence reproduces it, or the SFU run shows 0 of 30:** stop. Revert every change of this task,
    including the instrumentation. Report the samples and the sequences tried. Change nothing, and never widen the
    allow-list.
- [ ] **Step 3: Fix the cause.** The outcome is fixed whatever the cause:
  - a real frame is never dropped as malformed;
  - an SFU-injected frame is `sif` however it was packetised;
  - the allow-list is as strict as today.
  A comment at the fix names the sequence and the test.
- [ ] **Step 4: Run and see them pass:**
  - `go test ./internal/media -count=1`;
  - `go test -race ./internal/media -count=1`;
  - the SFU test 30 times again: 0 of 30 failures;
  - `git diff main -- cmd/dilla-mediabot/main_test.go` shows no change inside the `switch`.
- [ ] **Step 5: Commit:** `media: <the cause in words> (#220)`. The report carries the before and after counts and the
  reproducing sequence. Do not comment on the issue.

### Task 3: Core: thread read markers, a marker that moves back, replies as mentions

**Files:**
- Modify:
  - `core/dilla-core/src/client/schema.rs` (`migrate_conn` 530-627; new `THREAD_READ_SCHEMA`; doc block ~138);
  - `core/dilla-core/src/client/messages.rs` (`mark_read` 620-645, `activity` 647-684, new methods next to them, the
    authority rescan ~2340-2375);
  - `core/dilla-core/src/client/sync.rs` (`mention:` at ~396 and ~1004).
- Create: `core/dilla-core/tests/client_unread.rs` (the `client_support` harness; `start` and `post_in` copied from
  `client_threads.rs:21-52`).

**Interfaces:**
- Table: `app_thread_read_state(group_id BLOB CHECK(length=16), root BLOB CHECK(length=16), last_read_seq INTEGER NOT NULL DEFAULT 0, last_read_at INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(group_id, root)) WITHOUT ROWID`.
  - `root` is the thread root's `msg_id`.
  - The seed runs once (meta `thread_read_v1`): for every (group, root) with a held root and at least one reply, the row
    is the group's `app_read_state.last_read_seq`.
- **"A thread reply"** is a type-0 row whose `thread_id` names a held root. This is exactly the rows `timeline_sql()`
  leaves out of the main timeline; reuse that predicate, never a second copy. Every other row is "top-level".
- `pub fn set_read_marker(&mut self, id: &[u8; 16], seq: u64, now: u64) -> Result<(), ClientError>`: the group marker
  becomes `min(seq, head)`, lower or higher.
- `pub fn read_marker(&self, id: &[u8; 16]) -> Result<u64, ClientError>`: 0 when none.
- `mark_read`: unchanged signature and still forward only. Its doc says it covers top-level rows only.
- `pub fn mark_thread_read(&mut self, id: &[u8; 16], root: &[u8; 16], seq: u64, now: u64) -> Result<(), ClientError>`:
  forward only, clamped to head.
- `pub fn set_thread_read_marker(&mut self, id: &[u8; 16], root: &[u8; 16], seq: u64, now: u64) -> Result<(), ClientError>`.
- `pub fn thread_read_marker(&self, id: &[u8; 16], root: &[u8; 16]) -> Result<u64, ClientError>`.
- `activity()` keeps its 6-element rows (`state/unread.rs:26` reads exactly 6):
  - `unread`: unread top-level rows from others, against the group marker.
  - `mentions`: unread top-level mentions, plus unread thread mentions, each thread against its own marker.
    **Ruling:** the channel's mention badge covers its threads; its unread count does not.
  - `last_seq` and `last_ts` are from top-level rows; `last_read_seq` is the group marker.
- `pub fn thread_activity(&self, id: &[u8; 16]) -> Result<Vec<u8>, ClientError>`: CBOR `[[root_msg_id(bstr16), unread(uint), mentions(uint), last_read_seq(uint)]…]`.
  Only threads with an unread reply are listed, ordered by root.
- `pub(super) fn replies_to_me(c: &rusqlite::Connection, group: &[u8; 16], reply_to: Option<&[u8; 16]>, own: &[u8; 16]) -> Result<bool, StorageError>`:
  - true when `fold::resolve` finds the target and its `sender_user == own`;
  - false for an unheld target (computed at store time, as today's flag is).
  The `mention` value at both insert sites, and the rescan's `now`, become `gated || replies_to_me(..)`.
- No wasm or wasi export changes.

- [ ] **Step 1: Write the failing tests** in `client_unread.rs`:
  - `reading_the_channel_leaves_thread_replies_unread`:
    - setup: root R (seq 2), two replies in R (3, 4) and one top-level post (5), all from the peer; `mark_read(5)`;
    - `activity` row: `unread 0`;
    - `thread_activity`: `[[R, 2, 0, 0]]`.
  - `opening_a_thread_reads_only_that_thread`: `mark_thread_read(R, 5)`. `thread_activity` is empty and `activity` is
    unchanged.
  - `set_read_marker_moves_back_and_mark_read_still_only_moves_forward`:
    - after `mark_read(5)`, `set_read_marker(2)` gives `read_marker == 2` and `unread == 1` (only seq 5 is top-level);
    - `mark_read(1)` then leaves 2;
    - `set_read_marker(99)` clamps to the head.
  - `a_reply_to_me_is_a_mention`:
    - me posts M; the peer replies to M with no token: `mentions 1`;
    - the peer replies to its own post: no change;
    - the peer replies to an unheld msg id: no change.
  - `a_role_view_rescan_keeps_a_reply_mention`: the peer's reply to M contains `<@everyone>`. `authority_set` then denies
    the peer `mention_everyone`, and `mentions` stays 1.
  - `a_thread_mention_counts_on_the_channel_badge`: the peer writes `<@me>` in a reply in R. `activity` gives
    `unread 0, mentions 1`, and `thread_activity` gives `[[R, 1, 1, 0]]`.
  - `an_upgraded_store_keeps_old_thread_replies_read` (Review Focus 1):
    - setup: replies in R, then `mark_read(head)`;
    - simulate a pre-batch store: `DROP TABLE app_thread_read_state` and delete meta `thread_read_v1`;
    - reopen through the migrate path `client_migrate.rs` uses;
    - `thread_activity` is empty, and a reply that arrives after the reopen counts 1.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-core --all-features --test client_unread --locked`.
- [ ] **Step 3: Implement.** The doc block at `schema.rs:138` names the new table and the seed.
- [ ] **Step 4: Run and see them pass,** plus:
  - `cargo test -p dilla-core --all-features --test client_threads --locked`;
  - `--test client_sync`, `--test client_migrate`;
  - `cargo test -p dilla-core --all-features --lib --locked`.
- [ ] **Step 5: Commit:** `core: per-thread read markers, a marker that can move back, and replies to you as mentions`.

### Task 4: Server: voice-moderation state; mute and deafen enforced in the SFU

**Files:**
- Create:
  - `internal/api/voicemod.go` and `internal/api/voicemod_test.go`;
  - `internal/store/{sqlite,postgres}/migrations/00059_voice_moderation.sql`;
  - `internal/store/{sqlite,postgres}/schema/052_voice_moderation.sql`;
  - `internal/store/voice_moderation_test.go`.
- Modify:
  - `internal/store/store.go` (new `VoiceModeration` interface, embedded in `Repository`);
  - `internal/store/rows.go`;
  - `internal/store/sqlite/repo.go` and `internal/store/postgres/repo.go` (raw SQL, as `PutMemberTimeout` ~3650);
  - `internal/store/dump.go:67`;
  - `internal/store/schema_test.go:283`;
  - `internal/store/contract_test.go` (~201, ~349, ~416);
  - `internal/api/calls.go` (`Register` 409, `grantFor` 1207-1213, `admitGrant` 1218-1223);
  - `internal/api/callgrants.go` (`reconcileOutcome` ~322-331);
  - `internal/sfu/grants_test.go` (a new test after :447);
  - `protocol/09-http-api.md` (the routes and a "Voice moderation" section).

**Interfaces:**
- Store:
  ```go
  type VoiceModerationRow struct { CommunityID, UserID, ByUser id.ID; Muted, Deafened bool; Updated int64 }
  type VoiceModerationEventRow struct {
      Seq int64; EventID, CommunityID, Actor, Target, ChannelID id.ID; ToChannelID *id.ID; Action uint8; At int64
  }
  type VoiceModeration interface {
      GetVoiceModeration(ctx context.Context, community, user id.ID) (VoiceModerationRow, error) // ErrNotFound: none
      PutVoiceModeration(ctx context.Context, r VoiceModerationRow) error // upsert; both flags false deletes the row
      ListVoiceModeration(ctx context.Context, community id.ID) ([]VoiceModerationRow, error) // by user id
      PutVoiceModerationEvent(ctx context.Context, r VoiceModerationEventRow) (int64, error) // returns Seq
      ListVoiceModerationEvents(ctx context.Context, community id.ID, afterSeq, since int64, limit int32) ([]VoiceModerationEventRow, error) // by Seq
  }
  ```
- Tables:
  - `voice_moderation(community_id, user_id, muted 0|1, deafened 0|1, by_user, updated, PK(community_id, user_id))`:
    - `community_id` references `communities(id) ON DELETE CASCADE`. **Ruling:** not `members`, so leaving and
      rejoining the community does not clear a mute (Review Focus 2).
    - `user_id` references `users(id) ON DELETE CASCADE`.
    - `by_user` is as `community_member_timeouts.by_user`.
  - `voice_moderation_events(seq` autoincrement (SQLite `INTEGER PRIMARY KEY AUTOINCREMENT`, Postgres `BIGSERIAL`)`,
    event_id BLOB UNIQUE CHECK(len 16), community_id → communities CASCADE, actor, target, action CHECK(1..6),
    channel_id, to_channel_id NULL, at)`, indexed on `(community_id, seq)`.
  - `PutVoiceModerationEvent` deletes the community's rows with `at < r.At - 30*86400` in the same transaction.
- Actions (Go constants in `voicemod.go`, the same numbers on the Bot wire): `VoiceModMute = 1`, `VoiceModUnmute = 2`,
  `VoiceModDeafen = 3`, `VoiceModUndeafen = 4`, `VoiceModMove = 5`, `VoiceModDisconnect = 6`.
- Routes, registered from `Calls.Register` through `h.registerVoiceModeration(mux)` as `mux.Socket`:
  - `PUT /v1/communities/{id}/voice-moderation/{user_id}`, body `[muted(uint 0|1), deafened(uint 0|1)]`, answers `204`.
    It sets both flags:
    - `moderate(r, h.repo, PermMuteMembers)`. That is the community-wide `Resolve` with no overwrites, which is the
      spec's "community level".
    - Then `outranks`, so the owner, oneself and an equal or higher role are refused `403`.
    - A target who is not a member gets `404`.
    - In one transaction: `LockCommunity`, `stillModerates(tx, m, PermMuteMembers)`, then the old row and the new row.
      For each flag that changed: one event row (`ChannelID` zero, since mute and deafen are community-wide) and one
      `tx.Audit` row, `Action` `voice.mute|voice.unmute|voice.deafen|voice.undeafen`, `Target` the user, `Detail` the
      community id.
    - After the commit:
      - `h.RequestSync(ctx, community, &target, nil)` (the grant push);
      - `h.afkNotify.Changed(ctx, community)` (op 54);
      - `h.voiceFeed.VoiceModerationChanged(community)` when it is set.
    - An unchanged body writes nothing and still answers `204`.
  - `GET /v1/communities/{id}/voice-moderation`, for community membership: `200 [[user_id(bstr16), flags(uint)]…]`.
    `flags` is `1` muted, `2` deafened; rows are by user id.
- `type VoiceModerationFeed interface { VoiceModerationChanged(community id.ID) }` and
  `func (h *Calls) WithVoiceModerationFeed(f VoiceModerationFeed) *Calls`. T10 wires it; nil tells nobody.
- `func (h *Calls) voiceModerationOf(ctx context.Context, row store.VoiceSessionRow, dev id.ID) (muted, deafened bool, err error)`:
  - false and false for a DM's call or no row;
  - a read error is returned, so each caller's existing error path fails closed.
- `func moderatedGrant(speak, video, screen, muted, deafened bool) *livekit.ParticipantPermission`:
  - it is `sfu.PublishGrant(speak && !muted && !deafened, video, screen)`, with `CanSubscribe = !deafened`;
  - **Ruling:** server mute removes the microphone only; a screen share keeps its audio;
  - `grantFor`, `admitGrant` (via `baseGrant`) and `reconcileOutcome` build their grant with it, before
    `restrictBotCallGrant`. The penalised or AFK branches stay all-none.

- [ ] **Step 1: Write the failing tests:**
  - Store (`voice_moderation_test.go`, SQLite always, Postgres where the suite's DSN is set):
    - `TestVoiceModerationRoundTrip`: put [1,0], get, list; put [0,0] deletes.
    - `TestVoiceModerationEventsPageBySeqAndExpireAfter30Days`.
    - `TestVoiceModerationMigrationUpAndDown`: goose `00059` up, then down, then up (pattern
      `control_music_migration_test.go`).
  - API (`voicemod_test.go`, `newMembershipCallEnv`):
    - `TestServerMuteNeedsMuteMembersCommunityWide`: the bit only through a channel overwrite gives `403`; through a
      role, `204`.
    - `TestServerMuteNeedsAHigherRole`: an equal role, the owner and oneself each give `403`.
    - `TestAServerMutedMembersGrantHasNoMicrophone`: after `PUT [1,0]` and the sync drain, the stub's last
      `UpdatePermission` for `memberDev` has no `MICROPHONE` and has `CanSubscribe` true.
    - `TestAServerDeafenedMembersGrantNeitherPublishesNorSubscribes`.
    - `TestUndeafenLiftsTheMuteUnlessAServerMuteStands`:
      - `[1,1]` to `[1,0]`: no microphone, subscribe true;
      - `[1,0]` to `[0,0]`: the microphone is back.
    - `TestARejoinTokenOfAMutedMemberHasNoMicrophone`: the start's token grant and `AdmitRoom`'s answer both lack the
      microphone.
    - `TestAServerMuteSurvivesLeavingAndRejoiningTheCommunity`.
    - `TestTheVoiceModerationListNamesFlags`: `[[member, 3]]` after `[1,1]`; a non-member gets `404`.
    - `TestEveryChangeIsAuditedAndRecordedOnce`: `[0,0]` to `[1,1]` gives audit rows `voice.mute` and `voice.deafen`
      and two events. The same `PUT` again adds nothing.
    - `TestVoiceStateFlagsNeverCarryModeratorBits`: after a mute, every `Participants(call)` flag is ≤ 31.
  - SFU (`grants_test.go`, the real server, like `TestAGrantChangeTakesEffectWithoutAReconnect`):
    `TestARevokedSubscribeDropsTracksAndARestoredOneResubscribes`:
    - bob's grant goes to `CanSubscribe=false`, and alice's mic track unsubscribes at bob within 2 s;
    - restored to true, bob has the track subscribed again within 5 s.
    - **If LiveKit does not resubscribe by itself**, assert what it does instead and say so in the report: T12 then
      resubscribes from the client. Do not weaken the assertion to pass.
- [ ] **Step 2: Run them and see them fail:**
  - `go test ./internal/store -run VoiceModeration -count=1`;
  - `go test ./internal/api -run 'ServerMute|ServerDeafen|Undeafen|RejoinToken|VoiceModeration|VoiceState' -count=1`;
  - `go test ./internal/sfu -run Resubscribes -count=1`.
- [ ] **Step 3: Implement,** and document the routes and the grant rule in `protocol/09-http-api.md`: the routes table
  near `bans` (~628, ~869) and a "Voice moderation" section.
- [ ] **Step 4: Run and see them pass,** plus:
  - `go test -race ./internal/api ./internal/store/... ./internal/sfu -count=1`;
  - `npm run check:docs`, `npm run check:socket-routes`.
- [ ] **Step 5: Commit:** `server: server mute and deafen per member, enforced in the SFU's grant`.

### Task 5: Core: the device-local block list and the mentions query

**Files:**
- Modify: `core/dilla-core/src/client/{schema.rs,messages.rs}`. The queries are T3's `activity`, `thread_activity` and
  the new `mentions`.
- Test: `core/dilla-core/tests/client_unread.rs`.

**Interfaces:**
- Consumes: T3's thread predicate and markers.
- Table: `app_blocked_users(user_id BLOB PRIMARY KEY CHECK(length(user_id)=16), since INTEGER NOT NULL) WITHOUT ROWID`,
  created in `migrate_conn` (additive).
- `pub fn block_user(&mut self, user: &[u8; 16], now: u64) -> Result<(), ClientError>`: blocking the own user is
  `E_CORE_INPUT`; a repeat keeps the first `since`.
- `pub fn unblock_user(&mut self, user: &[u8; 16]) -> Result<(), ClientError>`.
- `pub fn blocked_users(&self) -> Result<Vec<u8>, ClientError>`: CBOR `[[user_id, since]…]`, by user id.
- `activity`, `thread_activity` and `mentions` leave out rows with
  `sender_user IN (SELECT user_id FROM app_blocked_users)`.
- `pub fn mentions(&self, before_ts: u64, before_group: &[u8; 16], before_seq: u64, limit: u32) -> Result<Vec<u8>, ClientError>`:
  - Rows are `[group_id, seq, msg_id, thread_root(bstr16|null), sender_user, recv_ts, unread(uint 0|1), excerpt(tstr)]`.
  - It lists status-0 type-0 rows with `mention = 1` in joined or resyncing groups, newest first by
    `(recv_ts, group_id, seq)` descending, strictly below the cursor. `before_ts = 0` starts from the newest.
  - `limit` must be 1..=50, else `E_CORE_INPUT`.
  - `unread` is against the row's own marker, thread or group.
  - `excerpt` is `fold::excerpt` of the shown body.
  - **Ruling:** the inbox lists read and unread mentions; the client marks the unread ones.

- [ ] **Step 1: Write the failing tests:**
  - `a_blocked_senders_messages_count_nowhere` (Review Focus 5):
    - the peer posts two messages, `<@everyone>`, a reply to me, and a `<@me>` in a thread; then `block_user(peer)`;
    - `activity` gives `unread 0, mentions 0`, `thread_activity` is `[]` and `mentions(0, …, 50)` is `[]`;
    - `unblock_user(peer)` restores every count.
  - `blocking_yourself_is_refused`: `E_CORE_INPUT`.
  - `the_block_list_round_trips`: block two users, then `blocked_users()` lists both, in order, with their `since`.
  - `mentions_are_newest_first_and_page`: five mentions, `limit 2`. Pages are `[5,4]`, `[3,2]`, `[1]` by seq, each
    cursor taken from the last row.
  - `a_read_mention_is_listed_as_read`: `mark_read` past it gives `unread 0`.
  - `a_thread_mention_names_its_root`: `thread_root == R`.
  - `a_reply_to_me_is_in_the_inbox`.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-core --all-features --test client_unread --locked`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus T3's step 4 commands.
- [ ] **Step 5: Commit:** `core: a device-local block list and the mentions query, blocked senders counted nowhere`.

### Task 6: Server: move and disconnect

**Files:**
- Modify:
  - `internal/api/voicemod.go` (two routes);
  - `internal/api/afk.go` (`afkPendingEntry` 70-73, the reason constants 47-52, `setAFKPendingLocked` 77-82,
    `afkSnapshot` 89-96 and its writer);
  - `protocol/09-http-api.md` (the AFK snapshot row ~1235 and the voice-moderation section).
- Create: `internal/api/voicemod_move_test.go`.

**Interfaces:**
- Consumes: T4's store, event and audit pattern, feed hook and `outranks`.
- Reason constants: `afkPendingModMoved = 4` and `afkPendingModDisconnected = 5`.
- `afkPendingEntry` gains `to *id.ID`, and `func (h *Calls) setAFKPendingToLocked(dev id.ID, reason uint64, to *id.ID)`.
- `afkSnapshot` gains a sixth field, `MovedTo *id.ID`: `moved_to(bstr16|null)`, set while the device's pending reason is
  4.
- `POST /v1/channels/{id}/voice/{user_id}/move`, body `[to_channel_id(bstr16)]`, answers `204`:
  - `{id}` and the target are voice channels (`ChannelVoice`) of one community, and differ.
  - The actor holds `PermMoveMembers` by `ResolveChannel` in both. Then `outranks`.
  - The user's devices are found among `h.sfu.Participants` of `{id}`'s live room (base identity before `#`, device's
    user). None gives `404 E_NOT_FOUND`.
  - The target's live call room being full (`callFull`) gives `409 E_CALL_FULL`.
  - The member's `ResolveChannel` in the target lacking view or connect gives `403`. The AFK grant counts (`s.AFK`).
  - Per device, as `moveAFK` does (`afk.go:686-768`):
    1. pending 4 with `to` is set before `RemoveParticipants`;
    2. on a failed removal, the previous entry is restored;
    3. then `revokeRelay`;
    4. then `afkNotify.ChangedTo(community, [user])`.
  - Afterwards, one event (`VoiceModMove`, channel, to) and one audit row `voice.move` (Detail
    `<community> <from> <to>`), plus the feed hook.
- `POST /v1/channels/{id}/voice/{user_id}/disconnect`, body `[]`, answers `204`:
  - `PermMoveMembers` by `ResolveChannel` in `{id}`, then `outranks`;
  - the same cut with pending 5 and no `to`;
  - event `VoiceModDisconnect` and audit `voice.disconnect`.
  - A stored mute or deafen is untouched.

- [ ] **Step 1: Write the failing tests** (`pendingEnv`, `afk_pending_test.go:28`):
  - `TestMoveNeedsMoveMembersInBothChannels`: an overwrite denying `move_members` on the target gives `403`, and nothing
    is removed.
  - `TestDisconnectNeedsMoveMembersInTheSourceChannel`.
  - `TestAMoveCutsTheDeviceAndItsSnapshotNamesTheDestination`: `removedDevice` is true, and the member's snapshot gives
    `pending 4` with `moved_to == target`.
  - `TestAMoveIntoAFullChannelIsRefusedAndCutsNothing`: the stub lists `MaxVoiceParticipants` others in the target room.
    The answer is `409`, and nothing is removed.
  - `TestAMoveWhereTheMemberCannotConnectIsRefused`.
  - `TestAMoveOfSomeoneNotInTheCallIsNotFound`.
  - `TestADisconnectedMemberMayRejoinButStaysServerMuted`: pending 5; the rejoin `POST …/calls` gives `200`, and its
    grant has no microphone.
  - `TestTheAFKSnapshotKeepsItsFirstFiveElements`: a moved device's snapshot decodes the first five elements as before.
- [ ] **Step 2: Run them and see them fail:** `go test ./internal/api -run 'Move|Disconnect|AFKSnapshotKeeps' -count=1`.
- [ ] **Step 3: Implement,** and update protocol/09: the AFK row's reason list gains 4 and 5, and the sixth element.
- [ ] **Step 4: Run and see them pass,** plus:
  - `go test -race ./internal/api -count=1`;
  - `npm run check:docs`, `npm run check:socket-routes`.
- [ ] **Step 5: Commit:** `server: moderators move and disconnect members through the pending-cut path`.

### Task 7: Client: unread plumbing and the mentions inbox

**Files:**
- Modify:
  - `clients/desktop/dilla-client/src/client.rs`: the `Update` enum; `Update::Focus` and `Update::MarkRead` ~1755-1765;
    `refresh_groups` ~2283; `refresh_channels` ~2350; `mark_read` ~2389-2412, whose doc now says top-level only;
  - `state/unread.rs`, `state/mod.rs` (`AppState` ~177), `state/threads.rs` (`ThreadSummary` 16-21);
  - `features/threads.rs` (`open` 172-197, a new `mark_unread`);
  - `features/mod.rs`.
- Create:
  - `clients/desktop/dilla-client/src/features/mentions.rs`;
  - `clients/desktop/dilla-client/tests/unread.rs` (real server: see the setup block).

**Interfaces:**
- Consumes: T3's `read_marker`, `set_read_marker`, `mark_thread_read`, `set_thread_read_marker` and `thread_activity`;
  T5's `mentions`.
- `pub struct DividerKey { pub channel: ChannelId, pub thread: Option<MessageId> }`.
- `AppState.dividers: HashMap<DividerKey, u64>`: the read marker as it stood when the view opened.
  - It is set in `Update::Focus(Some(c))` before `mark_read`, and only when the channel has unread top-level rows.
  - It is removed when focus moves to another channel.
  - Threads: set in `Threads::open` before `mark_thread_read`, and removed by `Threads::close`.
- `pub fn Client::mark_unread(&self, channel: ChannelId, seq: u64) -> oneshot::Receiver<Result<(), ClientError>>`:
  - it sends `Update::MarkUnread`, which runs `set_read_marker(group, seq - 1)` and sets the divider to `seq - 1`;
  - it holds auto-marking (`held: Option<DividerKey>` in the loop) until focus moves.
  - While held, `refresh_groups` and `Update::Focus` of the same channel do not mark read.
- `pub fn Threads::mark_unread(&self, channel: ChannelId, root: MessageId, seq: u64) -> Done<()>`: the same, for a
  thread, held until the pane closes.
- `ThreadSummary` gains `unread: u32, mentions: u32`, merged from `thread_activity` for tracked channels on each refresh.
  A root not listed there gets 0 and 0.
- `pub fn mention_total(state: &AppState) -> u32` in `state/unread.rs`: the sum of `state.unread[*].mentions` over
  every channel and DM. A muted channel's mentions count, as `rail_counts` does.
- `AppState.mentions: MentionsInbox { rows: Vec<MentionRow>, more: bool, loading: bool, error: Option<String> }` and
  `MentionRow { channel: ChannelId, community: Option<CommunityId>, seq: u64, msg_id: MessageId, thread_root: Option<MessageId>, sender: UserId, ts: u64, unread: bool, excerpt: String }`.
  `MentionRow`'s Debug redacts `excerpt` (`state::Redacted`).
- `Client::mentions() -> Mentions`:
  - `load(&self) -> Done<()>` reads the first 25;
  - `more(&self) -> Done<()>` reads the next 25 from the last row's cursor.
  - A row of a group bound to no known channel is skipped.

- [ ] **Step 1: Write the failing tests:**
  - Unit (`state/unread.rs`): `mention_total_sums_servers_and_dms_and_keeps_muted_mentions`.
  - Real server (`tests/unread.rs`; B posts, A reads):
    - `focusing_a_channel_captures_the_divider_before_it_marks_read`: B posts 3. A focuses the channel.
      `dividers[(ch, None)] == 0`, and the badge is gone.
    - `mark_unread_holds_until_the_channel_is_left`:
      - after `mark_unread(ch, seq of B's 2nd)`, the badge is `unread 2` and the divider is that seq − 1;
      - B posts again while A stays: `unread 3`;
      - A focuses elsewhere and back: the divider is kept from the reopen, and the badge is 0.
    - `opening_a_thread_reads_it_and_the_channel_count_skips_replies`: B replies twice in a thread.
      - The channel badge gives `unread 0`, and the summary gives `unread 2`.
      - `Threads::open` sets the thread divider, and the summary becomes `unread 0`.
    - `the_mentions_inbox_pages_newest_first`: B mentions A 30 times. `load` gives 25 rows newest first with
      `more == true`, and `more` gives the last 5 with `more == false`.
- [ ] **Step 2: Run them and see them fail:**
  - `cargo test -p dilla-client --lib state::unread --locked`;
  - `cargo test -p dilla-client --test unread --locked`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus:
  - `cargo test -p dilla-client --locked`;
  - `cargo test -p dilla-client --test messages --locked -- --ignored`, if it carries ignored real-server cases.
- [ ] **Step 5: Commit:** `client: divider captured before auto-read, mark unread, per-thread counts, mentions inbox`.

### Task 8: The batch's strings

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/strings.rs` only, in sorted position.

**Interfaces (the keys every later task uses; wording final unless the reviewer finds a house-style miss):**

| Key | Value | Used by |
|---|---|---|
| `messages.newDivider` | `New messages` | T11 |
| `messages.jumpUnread` | `Jump to first unread` | T11 |
| `shell.message.markUnread` | `mark unread` | T11 |
| `keyboard.jumpUnread` | `Shift+Page Up` | T11 |
| `keyboard.jumpUnreadAction` | `Jump to the first unread message` | T11 |
| `nav.mentions` | `Mentions` | T13 |
| `nav.mentionsCount` | `Mentions, {n} unread` | T13 |
| `activity.more` | `Show older mentions` | T13 |
| `activity.unread` | `unread` | T13 |
| `block.block` | `Block` | T15 |
| `block.unblock` | `Unblock` | T15 |
| `block.collapsed` | `Blocked message — show` | T15 |
| `block.listTitle` | `Blocked people` | T15 |
| `block.listEmpty` | `You haven’t blocked anyone.` | T15 |
| `block.listBody` | `Blocked people can’t ring you, and their messages don’t notify you or count as unread. They are not told. This list is kept on this device only.` | T15 |
| `block.blocked` | `{name} is blocked.` | T15 |
| `block.unblocked` | `{name} is unblocked.` | T15 |
| `block.tile` | `Blocked` | T15 |
| `voiceMod.mute` | `Server mute` | T14 |
| `voiceMod.unmute` | `Undo server mute` | T14 |
| `voiceMod.deafen` | `Server deafen` | T14 |
| `voiceMod.undeafen` | `Undo server deafen` | T14 |
| `voiceMod.move` | `Move to {room}` | T14 |
| `voiceMod.disconnect` | `Disconnect` | T14 |
| `voiceMod.mutedMarker` | `Muted by a moderator` | T14 |
| `voiceMod.deafenedMarker` | `Deafened by a moderator` | T14 |
| `voiceMod.moved` | `A moderator moved you to {room}.` | T14 |
| `voiceMod.disconnected` | `A moderator disconnected you.` | T14 |
| `admin.bot.moderationLog.voice` | `Voice` | T10 |
| `admin.bot.moderationLog.loadVoice` | `Load voice actions` | T10 |
| `admin.bot.moderationLog.voiceEmpty` | `No voice actions were returned.` | T10 |
| `admin.bot.moderationLog.voiceMute` | `{actor} server-muted {target}` | T10 |
| `admin.bot.moderationLog.voiceUnmute` | `{actor} undid the server mute of {target}` | T10 |
| `admin.bot.moderationLog.voiceDeafen` | `{actor} server-deafened {target}` | T10 |
| `admin.bot.moderationLog.voiceUndeafen` | `{actor} undid the server deafen of {target}` | T10 |
| `admin.bot.moderationLog.voiceMove` | `{actor} moved {target} from #{from} to #{to}` | T10 |
| `admin.bot.moderationLog.voiceDisconnect` | `{actor} disconnected {target} from #{channel}` | T10 |
| `shell.dms.startGroup` | `Start group` | T16 |
| `shell.dms.chosen` | `{n} chosen` | T16 |
| `shell.dms.groupLimit` | `A group holds up to {max} people, you included.` | T16 |
| `shell.dms.groupMore` | `{names} +{n}` | T16 |

Existing keys are reused, not duplicated:
- `activity.title`, `activity.empty`, `activity.emptyTitle`, `activity.mention`, `activity.mentionEmpty`,
  `activity.where`, `activity.dm` and `activity.newCount` (the thread count "{n} new");
- `callStage.menu.moveTo`.

- [ ] **Step 1:** Add the rows.
- [ ] **Step 2:** Run:
  - `cargo test -p dilla-desktop --lib strings --locked`: `the_table_is_sorted_and_has_no_empty_value` passes;
  - `npm run check:copy`: no forbidden word.
- [ ] **Step 3: Commit:** `desktop: the strings of unread, blocking, voice moderation and group DMs`.

### Task 9: Client: blocking (rings, notifications, the DM list)

**Files:**
- Create: `clients/desktop/dilla-client/src/features/blocks.rs`.
- Modify:
  - `features/mod.rs`; `client.rs` (accessor; the list loads at sign-in; a change re-reads the badges);
  - `state/mod.rs` (`AppState.blocked: BTreeSet<UserId>`);
  - `features/ring.rs` (`on_ring` 732-771, `check_ring` ~777);
  - `features/notify.rs` (`NotifyContext` 330-340, `should_notify` 351-382, and wherever `NotifyContext` is built);
  - `state/dms.rs` (`listed_dms`).
- Test: unit tests in `notify.rs` and `state/dms.rs`; `clients/desktop/dilla-client/tests/ring.rs` (real server).

**Interfaces:**
- Consumes: T5's `block_user`, `unblock_user` and `blocked_users`.
- `Client::blocks() -> Blocks`:
  - `load(&self) -> Done<()>`;
  - `block(&self, user: UserId) -> Done<()>`;
  - `unblock(&self, user: UserId) -> Done<()>`.
  Each writes the core only, then publishes `AppState.blocked` and re-reads every badge.
- `pub fn is_blocked(state: &AppState, user: UserId) -> bool`.
- Naming: `check_ring`'s existing `blocked` means a send-blocked group (trust). The person block is `caller_blocked`.
  Never conflate the two.
- Ring: a state-1 `call_ring` whose `f.user_id` is blocked is dropped in `on_ring`, before the DM re-read and before the
  book:
  - no `IncomingRing`, no sound, no notification;
  - no decline is sent (the caller is never told);
  - a later state 0 for it finds nothing.
  This applies to a pair DM and to a group DM alike.
- `NotifyContext.blocked: BTreeSet<UserId>`. `should_notify` returns false first when `notice.sender_user` is in it.
- `pub fn listed_dms<'a>(state: &'a AppState) -> impl Iterator<Item = &'a DmSummary>`:
  - every DM except a pair DM whose `peer` is blocked;
  - group DMs always stay.

- [ ] **Step 1: Write the failing tests:**
  - `a_blocked_senders_message_never_notifies` (unit): with the mode `All` and the window not focused, a `Notice` from
    a blocked sender gives false; from anyone else, true.
  - `blocking_hides_the_pair_dm_and_unblocking_brings_it_back` (unit): pair DM with X; X blocked: not listed; a group
    DM with X: listed; X unblocked: the pair is listed.
  - `a_ring_from_a_blocked_caller_never_rings` (real server, Review Focus 5):
    - B blocks A, and A calls B in their DM. B's `state.ring.rings` stays empty, B's `RecordingNotifier` shows
      nothing, and A's outgoing ring is never declined.
    - A starts a call in a group DM of A, B and C: B is not rung, and C is.
    - C's call there rings B.
  - `the_block_list_survives_a_restart` (real server): block, sign out of the client and back in on the same store.
    `AppState.blocked` holds the user.
- [ ] **Step 2: Run them and see them fail:**
  - `cargo test -p dilla-client --lib features::notify state::dms --locked`;
  - `cargo test -p dilla-client --test ring --locked`.
- [ ] **Step 3: Implement.** Add no log line in `blocks.rs`. `on_ring`'s existing logs gain no user field.
- [ ] **Step 4: Run and see them pass,** plus `cargo test -p dilla-client --locked`.
- [ ] **Step 5: Commit:** `client: a blocked person never rings, notifies or counts, and their DM leaves the list`.

### Task 10: The Bot's voice feed, sealed voice cases, and the log page

**Files:**
- Modify (dillad):
  - `internal/gateway/codec.go:160-180` (`BotEventVoiceModeration uint64 = 11`);
  - `internal/api/bot_feed.go`:
    - `feedBot` gains `voice bool` and `voiceSeq int64`;
    - `take`, `process`, `goOffline`;
    - the snapshot writer;
    - a new `VoiceModerationChanged`;
  - `internal/dillad/routes.go:124` (`calls.WithVoiceModerationFeed(p.botFeed)` when the feed is set).
- Modify (the Bot):
  - `cmd/dillabot/feed.go` (`feedVoiceModeration = 11`, `decodeFeedEvent` 136-165, the `Feed` interface 85-98, apply);
  - the `Feed` implementation in `cmd/dillabot`;
  - `cmd/dillabot/moderation_maintenance.go` (purge the new area);
  - `cmd/dillabot/main.go` ~768-777 (the sink and the reader).
- Modify (Bot service and protocol):
  - `internal/bot/service/moderation_interactions.go` (`Handlers` 74-80, a new `listVoiceCases`);
  - `internal/bot/protocol/codec.go` (`OpModerationVoice Operation = 65`, `OpAppModerationVoice Operation = 165`);
  - `internal/bot/catalog/catalog.go:212-215`;
  - `protocol/02-delivery-service.md` (the kinds table ~631-641 and the snapshot paragraph);
  - `protocol/10-community-bot.md` (~190, ~733), and `protocol/vectors` where the catalog vector lists app operations.
- Modify (clients):
  - `clients/desktop/dilla-client/src/state/bot_admin.rs` (`MODERATION_VOICE`, `VoiceCase`, `decode_voice_page`);
  - `features/bot_admin.rs` (`moderation_page` ~1147: accept 65);
  - `clients/desktop/dilla-desktop/src/screens/members/modlog.rs` (`Source::Voice`, `Log.voice`);
  - the section that draws it (`members/mod.rs`, found by `modlog::`; also `commands/modlog_dialog.rs` if it lists
    sources). This is lane B's only touch of `members/mod.rs` before T14 in wave 7.
- Create: `internal/bot/service/voice_cases.go` and `voice_cases_test.go`.

**Interfaces:**
- Consumes: T4's `ListVoiceModerationEvents`, `VoiceModerationFeed` and the action codes.
- Wire, `bot_event` kind 11 `voice_moderation`:
  `[community_id, event_id(bstr16), actor, target, action(uint 1..6), channel_id, to_channel_id(bstr16|null), at(uint unix s)]`.
  - **Live:** after `VoiceModerationChanged(community)`, the worker sends the events after `voiceSeq`, ringed (`n ≠ 0`).
  - **Snapshot:** before `snapshot_end`, the community's events of the last 30 days, at most the newest 200, with
    `n = 0`. `voiceSeq` is set to the newest.
  - **Ruling:** the event table plus the snapshot replay makes an action that happened while the Bot was offline still
    reach the log. The Bot de-duplicates by `event_id`.
  - An older Bot refuses the unknown kind in `decodeFeedEvent`, then acknowledges and skips it (`feed.go:549-556`).
    That is the spec's "older Bots ignore".
- Bot:
  - `type VoiceCase struct { EventID, Actor, Target, Channel id.ID; ToChannel *id.ID; Action uint8; At time.Time }`.
  - `func NewVoiceCaseSink(n moderationCaseNative, now func() time.Time) (*VoiceCaseSink, error)`.
  - `func (s *VoiceCaseSink) Record(ctx context.Context, c VoiceCase) error`:
    - state area `voiceCaseStateArea = uint64(10)`; first grep `StateArea` to confirm 10 is free;
    - key `vc1-<hex(MaxUint64 - at_ms, big-endian 8 bytes)><hex(event_id)>`, so an ascending scan is newest first;
    - the value is deterministic CBOR `[1, instance, community, installation, event_id, actor, target, action, channel, to|null, at_ms]`;
    - a present key is left as it is (idempotent).
  - `PurgeExpired` uses `moderationCaseRetention` (90 days).
  - `listVoiceCases` answers op 65 and app op 165:
    - it checks `view_audit_log` afresh, as `ModerationCaseReader.List` does;
    - args are `[cursor|null]`; data is `[1, rows, cursor|null]`, at most 8 rows;
    - each row is `[event_id, actor, target, action, channel, to|null, at]`.
  - Catalog: `app(FeatureExisting, "voice moderation log", protocol.OpAppModerationVoice, permViewAuditLog, ScopeCommunity)`.
- Client:
  - `pub const MODERATION_VOICE: u64 = 65`.
  - `pub enum VoiceAction { Mute, Unmute, Deafen, Undeafen, Move, Disconnect }`.
  - `pub struct VoiceCase { pub key: String, pub actor: UserId, pub target: UserId, pub action: VoiceAction, pub channel: ChannelId, pub to_channel: Option<ChannelId>, pub at: u64 }`.
  - `pub fn decode_voice_page(data: &[u8]) -> Result<(Vec<VoiceCase>, Option<String>), DecodeError>`: strict, and an
    unknown action is an error.
- Desktop: `Source::Voice` reads 65. Each row uses the `admin.bot.moderationLog.voice*` strings, with member and channel
  names from state (an unknown name falls back as the log does today). An older Bot's refusal hides the voice source.

- [ ] **Step 1: Write the failing tests:**
  - dillad (`bot_feed_test.go`):
    - `TestAVoiceActionReachesTheBotOnce`: a `PUT …/voice-moderation` gives one op-65 kind-11 frame, with every field
      checked.
    - `TestTheSnapshotReplaysRecentVoiceActions`: events at 31, 29 and 1 days old give the two recent ones, before
      `snapshot_end`; 250 recent ones give the newest 200.
  - Bot:
    - `TestAnUnknownFeedKindIsAcknowledgedAndSkipped` (`cmd/dillabot`): kind 12 is dropped and acknowledged, and the
      next event applies.
    - `TestAVoiceFeedEventBecomesOneSealedCase`: the same event twice, live then in a snapshot, gives one case.
    - `TestTheVoiceLogNeedsViewAuditLog`.
    - `TestTheVoiceLogPagesNewestFirst` (`voice_cases_test.go`).
  - Client: `voice_page_decodes_every_action` and `an_unknown_voice_action_is_refused`
    (`state/bot_admin/tests.rs`).
  - Desktop: `the_voice_source_reads_operation_65` and `a_voice_move_reads_as_one_line` (`modlog.rs` unit tests).
- [ ] **Step 2: Run them and see them fail:**
  - `go test ./internal/api -run 'BotFeed|VoiceAction|ReplaysRecentVoice' -count=1`;
  - `go test ./cmd/dillabot ./internal/bot/... -run 'Voice|UnknownFeedKind' -count=1`;
  - `cargo test -p dilla-client --lib state::bot_admin --locked`;
  - `cargo test -p dilla-desktop --lib screens::members::modlog --locked`.
- [ ] **Step 3: Implement,** with the protocol docs.
- [ ] **Step 4: Run and see them pass,** plus:
  - `go test -race ./internal/api ./cmd/dillabot ./internal/bot/... -count=1`;
  - `npm run check:bot-ops`, `npm run test:bot-ops-check`, `npm run check:docs`.
- [ ] **Step 5: Commit:** `bot: voice moderation reaches the moderation log as sealed cases (feed kind 11, op 165)`.

### Task 11: Desktop: the divider, jump to first unread, mark unread, thread counts

**Files:**
- Modify:
  - `clients/desktop/dilla-desktop/src/screens/timeline.rs` (`RowShape` ~255-265, `row_tops` 266, the draw ~1143);
  - `screens/messages/ui.rs` (`MessageUi`: the pill, `jump_to` ~991, a new `jump_to_first_unread`);
  - `screens/messages/actions.rs` (`message_actions` 80-152);
  - `screens/threads/{view,mod}.rs` (the pane's divider, pill and mark unread; the list's and header's counts);
  - `src/keys.rs` (the binding);
  - `screens/user_settings/keyboard.rs` (the table row).
- Test: unit tests in `timeline.rs` and `messages/ui.rs`; `tests/messages.rs` and `tests/threads.rs` (automation).

**Interfaces:**
- Consumes: T7's `AppState.dividers`, `Client::mark_unread`, `Threads::mark_unread` and `ThreadSummary.unread`; T8's
  keys `messages.newDivider`, `messages.jumpUnread`, `shell.message.markUnread`, `keyboard.jumpUnread`,
  `keyboard.jumpUnreadAction` and `activity.newCount`.
- `pub fn divider_before(items: &[TimelineItem], last_read: u64) -> Option<usize>`: the first item that is `state Ok`,
  not `own`, and has `seq > last_read`.
- `RowShape` gains `new_divider: bool`: a labelled rule in the accent (look is the builder's) above that row.
- The pill shows while the divider row's top is above the viewport. It is shown in the log's top edge, and pressing it
  or the shortcut calls `jump_to_first_unread`.
- `fn jump_to_first_unread(&mut self, cx)`: if the divider row is not loaded, it grows the page (load earlier) until
  the row exists or nothing is left, then `jump_to(key)` (Review Focus 4).
- Shortcut: **Shift+PageUp** (the controller's pick, Discord's). It is listed in the keyboard table.
- Action `mark-unread`: on every `Ok` item with a `seq`, own included. It calls `mark_unread(channel, seq)` in the log,
  or `Threads::mark_unread` in the pane.
- The thread list row and the pane header show `activity.newCount` when `unread > 0`.

- [ ] **Step 1: Write the failing tests:**
  - `divider_sits_above_the_first_unread_from_someone_else`: items 1-6 with 4 own, `last_read 3`: index of seq 5.
  - `no_divider_when_nothing_is_unread`.
  - `the_divider_stays_put_as_messages_arrive`: the same `dividers` value, with two items appended: the same index.
  - `mark_unread_is_offered_on_every_readable_message`, own included.
  - `jump_to_first_unread_loads_earlier_until_it_reaches_the_divider`: the fixture timeline holds rows after the
    divider only. One page load later the jump target is the divider row.
  - Automation: `messages/new-divider` and `threads/unread-count`. New goldens: a fixture sets `dividers` and
    `ThreadSummary.unread`. Bless these two only.
- [ ] **Step 2: Run them and see them fail:**
  - `cargo test -p dilla-desktop --lib screens::timeline screens::messages --locked`;
  - `cargo test -p dilla-desktop --features automation --test messages --locked`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus `--test threads` and `--test shell` without blessing.
- [ ] **Step 5: Commit:** `desktop: a new-messages divider, jump to first unread, mark unread and thread counts`.

### Task 12: Client: voice-moderation plumbing and the media session

**Files:**
- Create: `clients/desktop/dilla-client/src/features/voice_moderation.rs`.
- Modify:
  - `features/mod.rs`;
  - `state/voice.rs` (`VoiceState` 160-185, a `moderation` map and constants);
  - `gateway/frames.rs` (`check` :382 and `voice_state_of` :643: accept any uint, then mask with 31);
  - `features/ring.rs` (`AfkRead` and `decode_afk` 355-410);
  - `state/ring.rs` (`AfkSnapshot` 80-92: `moved_to`);
  - `features/voice.rs` (`after_end` ~1074: the move's rejoin; the mic and deafen while moderated);
  - `features/roles.rs` (`access_of` ~420);
  - `state/roles.rs` (`CommunityAccess` 43-62);
  - `http/routes.rs` (the four routes);
  - `sync/mod.rs` (op 54 ~719: also reload the community's moderation list);
  - `clients/desktop/dilla-media/src/room.rs` (`republish_microphone`).
- Test: unit tests in the touched files; `clients/desktop/dilla-client/tests/calls.rs` (real server);
  `clients/desktop/dilla-media/tests/call.rs`.

**Interfaces:**
- Consumes: T4's routes and flags; T6's reasons 4 and 5 and `moved_to`; T4's report on resubscription.
- `pub mod moderation { pub const MUTED: u8 = 1; pub const DEAFENED: u8 = 2; }` in `state/voice.rs`.
- `VoiceState.moderation: HashMap<CommunityId, BTreeMap<UserId, u8>>`.
- `pub fn moderated(state: &AppState, community: CommunityId, user: UserId) -> u8`.
- `Client::voice_moderation() -> VoiceModeration`:
  - `load(&self, community: CommunityId) -> Done<()>`;
  - `set(&self, community: CommunityId, user: UserId, muted: bool, deafened: bool) -> Done<()>`;
  - `move_member(&self, from: ChannelId, user: UserId, to: ChannelId) -> Done<()>`;
  - `disconnect(&self, channel: ChannelId, user: UserId) -> Done<()>`.
  It loads on community load and on op 54.
- `AfkRead` and `AfkSnapshot` gain `moved_to: Option<ChannelId>`. The reasons are 0, 1, 3, 4 and 5 as they are, and
  any other is 2.
- On a landed notice with reason 4 and `moved_to`, the voice feature joins `moved_to` once per notice seq, as Move to
  does (`voice/menu.rs:435`). Reason 5 joins nothing.
- While the own user is `MUTED` or `DEAFENED` in the call's community:
  - the media session keeps the microphone muted, and the self-mute toggle answers an error code
    `E_MODERATOR_MUTED` without changing `self_mute`;
  - `DEAFENED` also mutes playout (`set_deafened(true)`).
  When the flag clears:
  - playout comes back, unless self-deafened;
  - the microphone is republished, unless self-muted: `pub async fn republish_microphone(&self) -> Result<(), MediaError>`
    on the room, because the SFU unpublished it (`TestAGrantChangeTakesEffectWithoutAReconnect` shows a regrant needs a
    new publish);
  - if T4 reported that LiveKit does not resubscribe after `CanSubscribe` returns, the session resubscribes its
    remotes here.
- `CommunityAccess` gains `mute_members: bool` and `move_members: bool` (community-wide; the server decides per channel).

- [ ] **Step 1: Write the failing tests:**
  - `a_voice_state_with_unknown_bits_is_kept_and_masked` (`frames.rs`): flags `0x7f` decode with `flags == 31`.
  - `decode_afk_keeps_a_moderator_move_and_its_destination`: reason 4 with `moved_to`; reason 5 with null; reason 9
    reads as 2.
  - `access_of_reads_mute_and_move_members`.
  - `the_moderation_list_reloads_on_community_changed` (real server): A mutes B, and B's state shows `MUTED` after the
    op 54.
  - `a_moderator_move_rejoins_the_new_channel` (real server, `tests/calls.rs` patterns): B ends in the target channel's
    call; `call.channel == target`.
  - `a_moderator_muted_member_cannot_unmute`: `toggle_mute` gives `E_MODERATOR_MUTED`, and `self_mute` is unchanged.
  - `a_revoked_and_restored_microphone_is_published_again` (`dilla-media --test call`, real SFU, Review Focus 3): after
    a revoke and a regrant, the remote hears 440 Hz again within 5 s.
- [ ] **Step 2: Run them and see them fail:**
  - `cargo test -p dilla-client --lib --locked gateway::frames features::ring features::roles`;
  - `cargo test -p dilla-client --test calls --locked`;
  - `cargo test -p dilla-media --test call --locked -- --ignored --exact --test-threads=1 a_revoked_and_restored_microphone_is_published_again`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus:
  - `cargo test -p dilla-client --locked`;
  - `npm run check:socket-routes` (the client's route table).
- [ ] **Step 5: Commit:** `client: moderator mute, deafen, move and disconnect reach the call and the media session`.

### Task 13: Desktop: the @ rail tile and the mentions inbox

**Files:**
- Create: `clients/desktop/dilla-desktop/src/screens/activity.rs`.
- Modify:
  - `screens/rail.rs` (`render` ~203-330, `Handlers`, the model);
  - `screens/mod.rs`;
  - `screens/shell.rs` (`apply` 604-628: `Route::Activity`; the main pane's render branch; `on_mentions`).
- Test: unit tests in `rail.rs` and `activity.rs`; `tests/shell.rs` (automation).

**Interfaces:**
- Consumes: T7's `mention_total`, `Mentions` and `MentionRow`; T8's `nav.mentions`, `nav.mentionsCount`,
  `activity.more` and `activity.unread`; the existing `activity.*` strings.
- Rail: a new tile right under the DM tile, in the same round style.
  - It shows the `IconName::AtSign` glyph, with a mention count at its corner when `mention_total > 0`.
  - Its a11y label is `nav.mentionsCount`, or `nav.mentions` at 0. It is selected while the route is
    `Route::Activity`, and it is the second roving stop.
  - **Ruling (flag for Jonas):** the DM tile's glyph changes from `AtSign` to `IconName::MessagesSquare`, so the rail
    never shows two @ tiles.
- `pub fn view(state: &AppState, window: &mut Window, cx: &mut App) -> AnyElement` in `activity.rs`: the inbox.
  - The title is `activity.title`.
  - Rows are newest first. Each row has the sender's name, `activity.where` (or `activity.dm`), and `activity.mention`
    with the excerpt (`activity.mentionEmpty` without one).
  - An unread row has the accent dot and an a11y `activity.unread`.
  - "Show older mentions" shows while `more`. The empty state is `activity.emptyTitle` plus `activity.empty`.
  - Opening it calls `Mentions::load`.
- Opening a row:
  - a channel row: `Route::Channel { community, channel }` (or `Route::Dm`), then `MessageUi::jump_to` its key, as
    `jump_from_pins` does;
  - a thread row: `threads::open_thread(channel, root, …)`.
  The channel or thread then reads itself as opening it does.

- [ ] **Step 1: Write the failing tests:**
  - `the_mentions_tile_counts_unread_mentions_everywhere` (rail): the count of a server channel, a muted channel and a
    DM. The a11y label is `Mentions, 3 unread`.
  - `the_inbox_lists_newest_first_and_offers_older`.
  - `opening_a_channel_mention_routes_and_jumps`; `opening_a_thread_mention_opens_its_thread`.
  - Automation: `activity/inbox` and `activity/empty` (new goldens).
- [ ] **Step 2: Run them and see them fail:**
  - `cargo test -p dilla-desktop --lib screens::rail screens::activity --locked`;
  - `cargo test -p dilla-desktop --features automation --test shell --locked`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Bless and verify.**
  - After T15's commit (the controller says when), run each automation test file with `DILLA_PARITY_BLESS=1` once.
  - Then run them all again without it.
  - In the report, list every golden that changed, and confirm from each image diff that only the rail changed. Any
    other difference is a bug to fix, not to bless.
- [ ] **Step 5: Commit:** `desktop: an @ tile with the unread mention count opens the mentions inbox`.

### Task 14: Desktop: the voice-moderation UI

**Files:**
- Modify:
  - `clients/desktop/dilla-desktop/src/screens/voice/menu.rs` (`person_menu` 159-373, `choose` 375);
  - `screens/voice/mod.rs` (`person_row` ~2439, `tile_caption` ~3200, the stage's mic and speaker controls);
  - `screens/members/mod.rs` (`profile_card` 834-895, `choose` 709);
  - `screens/user_panel.rs` (the mic and speaker buttons);
  - `clients/desktop/dilla-client/src/features/members.rs` (`MenuAction` 441, `menu_for` 454-489).
- Test: unit tests in `menu.rs`, `features/members.rs` and `members/mod.rs`; `tests/voice.rs` (automation).

**Interfaces:**
- Consumes: T12's `VoiceModeration`, `moderated`, `CommunityAccess.mute_members` and `move_members`, and
  `E_MODERATOR_MUTED`; T8's `voiceMod.*` keys and `callStage.menu.moveTo`.
- Person menu, on another person's tile in a community voice channel, offered when:
  - `access.mute_members` and `rank::can_moderate`:
    - `voiceMod.mute` or `voiceMod.unmute`, by the current flag;
    - `voiceMod.deafen` or `voiceMod.undeafen`;
  - `access.move_members` and rank: `callStage.menu.moveTo` with the community's other voice channels
    (`menu::rooms`), each `voiceMod.move`, then `voiceMod.disconnect`.
  - In a DM or group-DM call, nothing new.
  - A refusal toasts through `report_when_done`.
- `MenuAction` gains `ServerMute`, `ServerUnmute`, `ServerDeafen` and `ServerUndeafen`. `menu_for` takes the target's
  current flags, so the profile card offers the undo even when the target is not in voice.
- Markers: the voice member list and the tile caption show `voiceMod.mutedMarker` or `voiceMod.deafenedMarker`, with
  `IconName::MicOff` or `IconName::HeadphoneOff` in the danger colour. These are distinct from the self-mute icons.
- The affected member's own mic (and speaker, when deafened) is disabled. Its tooltip and a11y say
  `voiceMod.mutedMarker` or `voiceMod.deafenedMarker`, and pressing it does nothing.
- The stage notice for reason 4 is `voiceMod.moved` (room name), and for reason 5 `voiceMod.disconnected`, through
  `ring::afk_moved` (`ring/mod.rs:534`).

- [ ] **Step 1: Write the failing tests:**
  - `menu_offers_moderation_only_with_the_permission_and_rank` (`menu_for` and `person_menu` items).
  - `the_undo_shows_on_the_profile_card_after_they_leave_voice`.
  - `a_moderator_muted_members_mic_is_locked_and_says_why`.
  - `the_stage_says_a_moderator_moved_you`.
  - Automation: `voice/moderated-markers` (a new golden; a fixture sets `voice.moderation`).
- [ ] **Step 2: Run them and see them fail:**
  - `cargo test -p dilla-desktop --lib screens::voice screens::members --locked`;
  - `cargo test -p dilla-client --lib features::members --locked`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus `cargo test -p dilla-desktop --features automation --test voice --locked`
  and `--test members` without blessing (except the new golden).
- [ ] **Step 5: Commit:** `desktop: moderators server-mute, deafen, move and disconnect from the person menu`.

### Task 15: Desktop: the blocking UI

**Files:**
- Modify:
  - `screens/members/mod.rs` (the card's actions and the member menu ~916);
  - `screens/voice/menu.rs` (`person_menu`);
  - `screens/voice/mod.rs` (the tile marker and its mute chip);
  - `screens/timeline.rs` and `screens/threads/view.rs` (the collapsed row);
  - `screens/dms/privacy.rs` (the "Blocked people" list);
  - `screens/dms/home.rs` (`listed_dms`);
  - `clients/desktop/dilla-client/src/features/members.rs` (`MenuAction::Block` and `Unblock`).
- Test: unit tests there; `tests/members.rs`, `tests/messages.rs`, `tests/dms.rs` and `tests/user_settings.rs`
  (automation).

**Interfaces:**
- Consumes: T9's `Blocks`, `is_blocked` and `listed_dms`; T14's menus; T8's `block.*` keys.
- Block and Unblock are on the profile card, the member menu and the voice person menu, never on oneself. They act at
  once (reversible) and toast `block.blocked` or `block.unblocked`.
- Timeline and thread pane: a row whose sender is blocked draws one line, `block.collapsed`.
  - Clicking it (or Enter on it) reveals that row only, for that view, until the view closes (`MessageUi.revealed:
    HashSet<String>` by row key).
  - Replies quoting it keep their excerpt.
- Voice tile: a blocked person's tile shows `block.tile`, plus a one-click chip that toggles `toggle_mute_for_me`
  (`voice/menu.rs:119`). They are still heard until it is pressed.
- Settings → Privacy (`dms/privacy.rs`): a "Blocked people" block, `block.listTitle` and `block.listBody`, then one row
  per blocked user (name, Unblock), or `block.listEmpty`.
- The DM list (`dms/home.rs`) draws `listed_dms(state)`.

- [ ] **Step 1: Write the failing tests:**
  - `a_blocked_persons_message_is_collapsed_until_shown`.
  - `show_reveals_only_that_message`.
  - `block_is_offered_on_others_never_on_yourself`.
  - `a_blocked_persons_voice_tile_is_marked_and_mutes_for_me_in_one_click`.
  - `the_privacy_section_lists_blocked_people_and_unblocks`.
  - `a_blocked_pair_dm_leaves_the_list`.
  - Automation: `messages/blocked-collapsed` and `user-settings/privacy-blocked` (new goldens).
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-desktop --lib --locked screens::`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus the automation `--test members`, `--test messages`, `--test dms` and
  `--test user_settings`, without blessing old goldens.
- [ ] **Step 5: Commit:** `desktop: block and unblock a person; their messages collapse and their DM leaves the list`.

### Task 16: Group DMs from the picker

**Files:**
- Modify:
  - `clients/desktop/dilla-client/src/features/dms.rs:186-198` (drop `#[cfg(feature = "testing")]`, rewrite the doc);
  - `clients/desktop/dilla-desktop/src/screens/dms/picker.rs` (`PickerModel` 37, `pick` 104, `on_key` 143,
    `picker_overlay` 183);
  - `screens/dms/home.rs` (the group's name);
  - `examples/parity_world/seed/dms.rs:47` keeps compiling unchanged.
- Test: unit tests in `picker.rs` and `home.rs`; `clients/desktop/dilla-client/tests/dms.rs` (real server).

**Interfaces:**
- Consumes: T8's `shell.dms.startGroup`, `shell.dms.chosen`, `shell.dms.groupLimit` and `shell.dms.groupMore`.
- `pub const GROUP_DM_MAX: usize = 25;`: the server's default `livekit.max_voice_participants`, the opener included.
  The client is not told the instance's value. **Ruling:** a stricter instance's refusal shows in the dialog
  (`dm-picker-error`).
- `PickerModel.chosen: BTreeSet<UserId>`.
- `pub fn toggle(m: &mut PickerModel, user: UserId) -> bool`: false (and unchanged) when it would pass
  `GROUP_DM_MAX - 1`.
- Space or a click on a row's check toggles it. A row's own press (Enter, its "message" button) with nothing chosen
  opens the pair DM as today. With two or more chosen, "Start group" opens `open_group_dm(chosen)`. The footer shows
  `shell.dms.chosen`, and `shell.dms.groupLimit` at the cap.
- `pub fn group_name(names: &[String]) -> String`: up to three names joined `", "`, then `shell.dms.groupMore` with the
  rest counted.
- Membership is fixed. The same members again make a fresh group (today's rule).

- [ ] **Step 1: Write the failing tests:**
  - `toggling_stops_at_the_cap`: 24 chosen; the 25th answers false.
  - `one_chosen_opens_a_pair_dm_and_two_a_group`.
  - `group_name_lists_three_then_counts`: five names give `"A, B, C +2"`.
  - `a_group_dm_made_from_the_picker_lists_everyone` (real server): `open_group_dm([b, c])` gives a DM of kind group
    with three members in A's list.
- [ ] **Step 2: Run them and see them fail:**
  - `cargo test -p dilla-desktop --lib screens::dms --locked`;
  - `cargo test -p dilla-client --test dms --locked`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run and see them pass,** plus:
  - `cargo build -p dilla-desktop --examples --locked`;
  - `cargo test -p dilla-desktop --features automation --test dms --locked` (bless only a new `dms/picker-group`
    golden).
- [ ] **Step 5: Commit:** `desktop: start a group DM by choosing several people in the picker`.

### Task 17: Docs, the gpui9 notes draft, review, ci:local and push (controller)

- [ ] **Step 1 (haiku): The permissions, rechecked against the code:**
  - **manage messages:** remove anyone's message with a reason (`moderation_removal.go:226`).
  - **bypass slow mode:** works.
  - **view audit log:** opens the Moderation log in server settings, the Bot's sealed log, now with voice actions
    (`server_settings/model.rs:41`). The instance's own `audit_log` is for instance admins.
  - **mute members** and **move members:** work (link to voice.md).
  - **manage nicknames:** still no effect; no route changes another member's nickname. Confirm with
    `grep -n PermManageNicknames internal/api/*.go`.
  - Fix:
    - `README.md:112-113` (known limitations);
    - `docs/user/getting-started.md:326-337` ("Permissions that do nothing yet", now only manage nicknames and the
      add-reactions caveat), plus its cross-reference at ~1420-1423;
    - the threads limitation at ~1424, which now has per-thread unread.
- [ ] **Step 2 (haiku): User docs, only where a person sees a change:**
  - `docs/user/voice.md`: a "Moderating voice" section (server mute and deafen, until undone, persist after leaving;
    move, disconnect, the markers, the locked mic, who may, the Moderation log). Also its "Known limits" (~434).
  - `docs/user/getting-started.md`: the "New messages" line, Jump to first unread (Shift+Page Up), Mark unread,
    thread unread counts, the @ tile and the mentions inbox, replies count as mentions; group DMs from the picker
    (fixed members, up to 25 people); blocking (what it does, that it is per device, that they are not told, Settings →
    Privacy).
  - `docs/user/desktop.md`: the keyboard table row.
  - `README.md` "what works": the Messages row (~75) and the Accounts row (~38): unread catch-up, group DMs, blocking,
    voice moderation.
  - Screenshots: `npm run docs:shots:desktop` for every shot whose screen changed. The rail changed, so list them with
    `--list`. Add the new automation tests to `docs/user/screenshots/manifest.json`: `activity/inbox`,
    `voice/moderated-markers`, `messages/new-divider`, `dms/picker-group` and `user-settings/privacy-blocked`.
  - Run `npm run check:docs`, `npm run check:docs-shots` and `npm run check:private-refs`.
- [ ] **Step 3: Release notes draft** `docs/deploy/releases/v0.1.0-gpui9.md`, in gpui8's shape:
  - **Before you upgrade**, confirmed from the diff:
    - migration `00059` (two tables);
    - the new routes;
    - AFK snapshot reasons 4 and 5 and its sixth element;
    - `bot_event` kind 11 and Bot op 165 (upgrade the Bot to see voice actions; an older Bot ignores them);
    - an older desktop shows a moderator move as the generic "moved" notice and cannot moderate voice.
  - **Moderators control voice.**
  - **The two flakes, fixed** (#220 with its cause, #221).
  - **## Desktop alpha.9:** catching up, group DMs, blocking, voice moderation.
  - No sentence about byte identity: the release workflow appends that section. `npm run check:release-notes` passes.
- [ ] **Step 4: "Needs Jonas" checks, listed in the PR body:**
  1. Mute a friend in voice from a second account. They cannot unmute, and a rejoin keeps them muted. Undo, and they
     are heard again without rejoining.
  2. Move someone. Their app lands in the new channel by itself.
  3. Leave a busy channel for an hour. Come back: the divider, Shift+Page Up, and the @ tile's count.
  4. Block someone who then calls you. Nothing rings on your side, and on theirs it rings out.
  5. The DM rail tile's new glyph (`MessagesSquare`), and the @ tile under it: confirm the design call.
- [ ] **Step 5: Whole-branch review** (opus) against this plan and the spec, with the Review Focus list in hand. One fix
  wave.
- [ ] **Step 6: Run `npm run ci:local -- --changed`** and see it go green. Delete `target/debug/incremental`. Push and
  open the PR against `main`.
  - The PR body says "Closes #221" and "Closes #220" with T1's and T2's evidence. Do not comment on the issues.
  - Act on the first failing CI job at once.
