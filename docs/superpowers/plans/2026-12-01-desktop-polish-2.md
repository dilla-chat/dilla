# Desktop Polish 2 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fix what batch 1 left behind: dialogs that strand people during a reconnect, GIFs that grow memory without
bound, a film strip that hides its selection, global shortcuts that ignore the live keyboard layout, screenshot tests
that never read text, four load-only flakes and the late-review minors. No new features. One branch, one PR.

**Architecture:** A dialog's request opts into a 15 s "unsent" deadline through a scope (`dilla_client::waited`) that the
client's spawn carries into the socket request queue. A delete reads its timeout from local state, with an engine hook
that repairs a stale copy. GIF decodes become reference-counted, visible-only slots with byte budgets. Each global-key
backend rebuilds its `Matcher` from a live layout table. The automation `text-bounds` reply carries the drawn strings,
and native goldens gain a `-2x.txt` sidecar that the parity gate compares.

**Tech Stack:** Rust 2024, GPUI (gpui-pre 0.3.12, vendored at `core/vendor/gpui-pre`), tokio, dilla-client, x11rb (`xkb`),
windows-sys, Carbon/TIS (`extern "C"`), the parity harness (`dilla_parity::screen`), Go (Bot service, testports), POSIX
sh (installers), Node ESM scripts.

**Spec:** `docs/superpowers/specs/2026-12-01-desktop-polish-2-design.md` (approved by Jonas 2026-12-01; binding).

## Global Constraints

- Branch `feat/desktop-polish-2`, one PR. Execution is subagent-driven, with two builders in parallel lanes on disjoint
  files (see the lane table).
- **Flakes are bugs.** Do not add retries, raise timeouts or tolerances, or add sleeps as fixes. Each flake task starts by
  reproducing the failure under load and ends with before/after counts ("k of N runs failed").
- **Every task has a test that fails without its fix.** Layout tasks fake the layout at the `Matcher` seam, per backend.
  Run each test and see it fail before you implement.
- **Never log** E2EE content, decrypted bodies, drafts, member or display names, keys (crypto or keyboard), chords,
  layout contents, pixels or window titles. Logs carry outcome codes only.
- **Copy** goes through the catalogue. Changed wording goes in `packages/web/src/strings/desktopOverrides.ts`. New keys go
  in their area file under `packages/web/src/strings/`. Then run `node scripts/gen-gpui-strings.mjs` and never hand-edit
  `dilla-desktop/src/strings.rs`. Use curly apostrophes (’) and write "Dilla" in sentences. The approved new copy is
  **"Couldn’t reach the server. Try again."** Any other new string is a ruling for Jonas, asked as an AskUserQuestion
  prompt before the task that needs it starts (T6).
- Tasks marked **[strings]** edit the string tables. Two [strings] tasks never run at the same time.
- **Build env:** `CARGO_TARGET_DIR=$PWD/target CC=clang CXX=clang++ CARGO_BUILD_JOBS=4`. Run one cargo command at a
  time, never chained or backgrounded within a task. Builders in parallel lanes share `target/`, and cargo's lock
  serialises them. After each build or test run, delete `target/debug/incremental`. Never `cargo clean`.
- **Format:** `rustfmt --edition 2024 <your files>`, `gofmt -w <your files>`, and nothing else. Each builder formats and
  stages only its own task's files.
- **Git:** run plain, separate git commands (the worktree guard refuses chained ones). Commit with `git commit -s` (DCO)
  and add the session's attribution trailers. Do not push before T15.
- **Goldens:** re-bless with `DILLA_PARITY_BLESS=1 cargo test -p dilla-desktop --features automation --test <file>
  <test> -- --exact` only for a deliberate change, and look at each blessed golden. After T8, a bless writes the PNG and
  its `-2x.txt` sidecar together. Keep or update the golden's row in `clients/desktop/parity/references/linux/README.md`,
  then run `node --test scripts/behaviour-gates.test.mjs`. Every report lists the goldens it blessed. The one-time
  text-only bless (`DILLA_PARITY_BLESS=text`) belongs to T8 alone.
- **Review tiers:** opus reviews T1 (the request deadline), T3 (the delete path touches the engine's refusal handling),
  T4 (GIF memory release), and T6 and T7 (global keys). Sonnet reviews the rest. T14's docs get a haiku build and a sonnet
  review.
- **Mac work** (T7, T13's testports check) builds and tests on dilla-MacBook as a headless build server. Do not use
  prompts, unlocks or GUI steps there.
- **Load** for flake reproduction means every core busy, with `stress-ng --cpu $(nproc) --timeout <n>s`, or one
  `yes >/dev/null` per core when stress-ng is missing. Stop the load before you take the "after" numbers in the same
  conditions as the "before" numbers. Both runs use the same N and the same load.
- `npm run ci:local -- --changed` must be green before the push (T15).

Paths below are relative to `clients/desktop/` unless they start with `packages/`, `docs/`, `scripts/`, `deploy/`,
`internal/`, `testkit/` or `README.md`.

## Review Focus

1. **A request written just before its deadline.** A dialog request is written at 14.9 s and the socket drops at
   15.1 s. It must keep the in-flight rules: it is re-sent with the same idempotency key, or fails `E_OUTCOME_UNKNOWN`.
   It must never fail `E_NETWORK` as "not sent" (T1,
   `a_request_written_just_before_its_deadline_keeps_the_in_flight_rules`).
2. **The request after the toast.** Once the dialog said "Couldn’t reach the server", the request must never be written,
   including after the socket comes back (T1, `a_failed_unsent_request_is_never_written_later`; T2's integration test
   checks that the owner never sees the removal).
3. **Lightbox and card share a GIF.** The lightbox is open on a GIF while its inline card scrolls off, or the card is on
   screen while the lightbox closes. Neither side may free the picture the other still draws (T4,
   `the_lightbox_keeps_a_gif_its_card_let_go`).
4. **Layout switch while push-to-talk is held.** A switch that remaps or unmaps the push-to-talk key releases it, so the
   microphone never stays open. A held modifier stays known, so the next chord still matches (T6,
   `a_layout_change_releases_what_is_held`).
5. **Sidecars that depend on time or motion.** A fixture string that moves with the clock ("now", a timer) or a caret
   would make the text gate flaky. The native suite passes twice in a row after the bless (T8 step 5, with the run
   twice).

## Lanes and models

| Task | Lane | Builder | Review | [strings] | Runs beside |
|---|---|---|---|---|---|
| T1 Unsent deadline in the request queue | A | opus | opus | | T8 |
| T8 Screenshot tests compare text | B | sonnet | sonnet | | T1 |
| T3 Delete without a network read | A | opus | opus | | T4 |
| T4 GIF memory | B | opus | opus | | T3 |
| T2 Busy dialogs opt in, and the copy | A | sonnet | sonnet | yes | T5 |
| T5 Film strip reveals its selection | B | sonnet | sonnet | | T2 |
| T6 Layouts: core, X11, the row | A | opus | opus | yes (Jonas gate) | T9, then T10 |
| T9 Flake: Go walk enters `target/` | B | sonnet | sonnet | | T6 |
| T10 Flake: Storybook phone shot | B | sonnet | sonnet | | T6 |
| T7 Layouts: Windows and macOS | A | opus | opus | | T11 |
| T11 Flake: next queued track gap | B | sonnet | sonnet | | T7 |
| T12 Flake: role panel "conflict" | A | sonnet | sonnet | | T13 |
| T13 Minors: installers, testports, testkit | B | sonnet | sonnet | | T12 |
| T14 Release-notes and deploy docs | B | haiku | sonnet | | T15 steps 1–3 |
| T15 User docs, review, ci:local, push | controller | haiku for docs, opus for the review | — | | T14 |

The waves run in this order: (1) T1 ‖ T8, (2) T3 ‖ T4, (3) T2 ‖ T5, (4) T6 ‖ T9 then T10, (5) T7 ‖ T11,
(6) T12 ‖ T13, (7) T14 ‖ T15 steps 1–3, then T15 steps 4–6.

Each wave runs one task from lane A and one from lane B, and the two file sets are disjoint. Lane A is ordered by its
files. T1, T3 and T2 build on each other (`client.rs`, `waited`). T6 must finish before T7 (`global_keys/mod.rs`, the
seam). T2 and T6 are both [strings] tasks and both run in lane A, so they never overlap. In lane B, T8 comes first so its
text gate covers every later golden.

---

### Task 1: An unsent deadline in the request queue

**Files:**
- Modify: `dilla-client/src/sync/requests.rs` (`Pending`, `request_route`, `pump`, `settle`, new
  `on_unsent_deadline`), `dilla-client/src/client.rs` (`Inner::spawn`, `Inner::spawn_holding`, `Client::spawn`, new
  `waited`), `dilla-client/src/lib.rs` (re-export `waited`)
- Test: `dilla-client/src/sync/requests/tests.rs`, unit tests in `client.rs`

**Interfaces:**
- Produces:
  - `pub const UNSENT_DEADLINE: Duration = Duration::from_secs(15);`
  - `tokio::task_local! { pub(crate) static DIALOG_WAIT: (); }` and `pub(crate) fn waited_now() -> bool`, both in
    `sync/requests.rs`.
  - `pub fn waited<T>(start: impl FnOnce() -> T) -> T` in `dilla_client`. It sets a thread-local flag for the duration
    of `start`. Any client spawn made inside `start` runs its future under `DIALOG_WAIT.scope((), …)`. T2 wraps every
    dialog submit in it, for example `let rx = dilla_client::waited(|| admin.delete_webhook(c, id));`.
  - The deadline's error is `ApiError::local(0, "E_NETWORK", "the request was not sent within 15 s")`. The desktop
    sees it as code `E_NETWORK`.

- [ ] **Step 1: Write the failing tests.** Use `#[tokio::test(start_paused = true)]` with `tokio::time::advance`. Each
  waited request runs inside `DIALOG_WAIT.scope((), …)`.
  - `a_waited_request_never_written_fails_at_15_s`: the socket is attached but never ready. At 14.9 s the request is
    still pending. At 15 s it fails `E_NETWORK`, with `script.written() == 0`.
  - `a_failed_unsent_request_is_never_written_later`: continue the previous case with `on_ready`. Then
    `script.written() == 0`.
  - `an_unwaited_request_keeps_waiting`: the same request outside the scope is still pending at 300 s. `on_ready`
    writes it.
  - `the_in_flight_cap_and_a_full_writer_count_as_unsent`: with `MAX_IN_FLIGHT` GETs in flight and unanswered, a
    waited 65th request fails at 15 s, and the 64 are untouched. With a sink that always answers
    `GatewayError::Full`, a waited request fails at 15 s.
  - `a_request_written_just_before_its_deadline_keeps_the_in_flight_rules`: a waited POST is written at 14.9 s. Call
    `on_down` at 15.1 s, advance to 30 s, then `on_ready`. The request is written again with the same idem, and is not
    failed by the deadline.
  - In `client.rs`: `waited_reaches_the_spawned_task`. A future spawned through the client's spawn inside
    `waited(|| …)` sees `waited_now() == true`. Spawned outside, it sees `false`.
- [ ] **Step 2: Run them and see them fail.** Run `cargo test -p dilla-client --lib sync::requests` and
  `cargo test -p dilla-client --lib client::tests::waited`.
- [ ] **Step 3: Implement.** `request_route` reads `waited_now()`. If it is set, it arms a timer (with the abort handle
  in `Pending`) for `UNSENT_DEADLINE`. `pump` aborts the timer the moment a request is first written (`written` turns
  true). From then on only `ATTEMPT_TIMEOUT`, `RESEND_WINDOW` and the stale rules apply. `on_unsent_deadline(seq)`
  removes the request by `seq` from `queue` (or `waiting`) only while `!written`, settles it with the error above, then
  calls `pump`. `settle` aborts the timer. Nothing else changes for requests outside the scope: the outbox, resyncs,
  cursors, Bot traffic and startup reads. Update the module doc comment with one paragraph on the deadline.
- [ ] **Step 4: Run the tests and see them pass,** along with the rest of `cargo test -p dilla-client --lib sync`.
- [ ] **Step 5: Commit** (`client: a dialog's request fails 15 s after it was queued if it was never sent`).

### Task 2: Busy dialogs opt in, and the unreachable copy [strings]

**Files:**
- Modify: `dilla-desktop/src/screens/messages/actions.rs` (`report_failure`, new `failure_text`),
  `dilla-desktop/src/screens/messages/dialogs.rs` (`confirm_delete`), `dilla-desktop/src/screens/messages/moderation.rs`
  (the removal submit), `dilla-desktop/src/screens/bot_admin/bot_page.rs` (webhook create, rotate and delete, the rename,
  and the `ConfirmDialog` at ~1202), `dilla-desktop/src/screens/user_settings/section.rs` (device rename, the key
  dialog's confirm, the plain removal at ~888), `dilla-desktop/src/screens/server_settings/body/draw.rs` and the
  handlers behind its five `ConfirmDialog`s (leave, channel permissions, channel delete, server delete, transfer),
  `dilla-desktop/src/screens/server_settings/view.rs:416`, `dilla-desktop/src/screens/members/mod.rs` (the
  `ConfirmDialog`s at ~1236 and ~1937), `dilla-desktop/src/screens/settings_host.rs:372`, the factor `ConfirmDialog`
  submits (`screens/factor/settings.rs`, `forced.rs`, `step_up.rs`), `packages/web/src/strings/en.ts`, `strings.rs`
  (generated)
- Test: unit tests in `actions.rs`; `dilla-desktop/tests/integration.rs` (`#[ignore]`, real dillad)

**Interfaces:**
- Consumes: `dilla_client::waited` and the `E_NETWORK` code (T1).
- Produces: `pub fn failure_text(code: &str) -> String` in `actions.rs`. `E_NETWORK` maps to
  `t("shell.banner.unreachable")`, and any other code maps to `tf("shell.banner.commandError", code)`. `report_failure`
  uses it. A site that shows a refusal inline today (`ConfirmDialog::error`) uses `failure_text` too, so the deadline
  reads the same everywhere. That is a ruling: the spec names the toast, and those sites never toasted.
- New key: `shell.banner.unreachable` = "Couldn’t reach the server. Try again." in `en.ts`, beside
  `shell.banner.commandError`.

- [ ] **Step 1: Write the failing tests.**
  - `failure_text_names_an_unreachable_server`: `failure_text("E_NETWORK") == "Couldn’t reach the server. Try again."`,
    and `failure_text("E_FORBIDDEN")` is the command error with the code.
  - Integration test `a_busy_dialog_unlocks_when_its_request_cannot_be_sent`. Ada opens the message-removal dialog on
    Bea's message. Her gateway is held down (the testhost's link drop that the `offline` step uses). She confirms.
    Within 30 s, by a condition wait rather than a sleep, the dialog is no longer busy, Escape closes it, and the
    window's toast reads the new copy. After the gateway is back, the owner still sees Bea's message, so the removal
    never landed.
  - Integration test `a_confirm_dialog_unlocks_the_same_way`: the same check for the members kick `ConfirmDialog`.
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement.** Wrap every submit listed in Files in `dilla_client::waited(|| …)`, at the call that returns
  the receiver. Leave the outbox send, edits and reactions unwrapped. Each site keeps what it does on a refusal today:
  it clears busy, then shows the toast or the inline error. In the report, list each site with its route's transport
  from `dilla-client/src/http/routes.rs`. An `Http` route is not covered by the socket deadline: mark it "HTTP, own
  transport timeout, unchanged". Run `node scripts/gen-gpui-strings.mjs` and
  `node --test scripts/gen-gpui-strings.test.mjs`.
- [ ] **Step 4: Run the tests and see them pass.** `cargo test -p dilla-desktop --features automation --test messages`
  and `--test members` pass without blessing.
- [ ] **Step 5: Commit** (`desktop: a dialog stuck on a reconnect unlocks after 15 s and says so`).

### Task 3: Delete without a network read

**Files:**
- Modify: `dilla-client/src/features/messages.rs` (`delete`, new `delete_path`, new `on_delete_refused`),
  `dilla-client/src/sync/mod.rs` (`SyncHooks::fold_refused` with a default no-op; the call in `on_post_refused`'s
  catch-all arm; a `testing` counter), `dilla-client/src/client.rs` (`impl SyncHooks for Hooks`)
- Test: unit tests in `features/messages.rs`; `dilla-client/tests/members.rs` (`#[ignore]`, real dillad)

**Interfaces:**
- Produces:
  - `pub(crate) enum DeletePath { Fold, Instance }`.
  - `pub(crate) fn delete_path(state: &AppState, community: CommunityId, me: UserId, now_s: u64) -> DeletePath`. It
    returns `Instance` only when `state.people.timeouts[community][me] > now_s`, with `now_s` taken from
    `inner.api().server_now_s()`.
  - `fn fold_refused(&self, group: Gid, msg: Gid, kind: u8, target: Option<Gid>, code: &str) {}` on `SyncHooks`.
  - `#[cfg(feature = "testing")] pub fn fold_refusals(&self) -> u64` on `Engine`.
- **Ruling on a stale local copy (spec §1):** a fold for a delete (kind 2) that the instance refuses with
  `E_FORBIDDEN` ("member is timed out", `internal/api/postpolicy.go`) calls `fold_refused`. The client then reads its
  own timeout once (`Moderation::timeout_of`, which also refreshes `people.timeouts`). If the member is timed out, the
  client deletes `target` through `DeleteGroupMessage`, as the timed-out path does today. Otherwise the row stays failed,
  as before. The person sees the message go; no toast is needed.

- [ ] **Step 1: Write the failing tests.**
  - `the_local_copy_decides_the_delete_path`: with no entry the path is `Fold`. With an expiry after `now_s` it is
    `Instance`. With an expiry at or before `now_s` it is `Fold`.
  - Extend `a_timed_out_member_still_deletes_their_own_message`, the stale case. Before the delete, assert that Ada's
    `people.timeouts` has no entry for her. After the owner sees the message deleted, assert that it has one and that
    `fold_refusals() == 1`.
  - `a_timed_out_member_whose_copy_knows_deletes_through_the_instance`: Ada first reads `timeout_of`. The delete lands
    at the owner with `fold_refusals() == 0`.
  - `a_normal_delete_reads_no_timeout`: a `RouteObserver` set on Ada's socket records no pattern ending in `/timeout`
    while she deletes her message.
- [ ] **Step 2: Run them and see them fail.** Run `cargo test -p dilla-client --lib features::messages` and
  `cargo test -p dilla-client --test members -- --ignored timed_out normal_delete`.
- [ ] **Step 3: Implement.** `delete` takes the path from `delete_path` and never calls `timeout_of` on the way. The
  instance path's `socket_route` call stays inside the caller's `waited` scope (T2 wraps the dialog). The hook's
  repair runs on the client runtime and is never dialog-waited. Log nothing but the outcome code.
- [ ] **Step 4: Run the tests and see them pass,** along with `cargo test -p dilla-client --lib sync`.
- [ ] **Step 5: Commit** (`client: a delete reads the member's timeout locally and repairs a stale copy`).

### Task 4: GIF memory

**Files:**
- Modify: `dilla-desktop/src/screens/attachments/ui.rs` (`AttachmentsUi`, `land_image`, `ensure_image_from`,
  `evict_thumbs`, `close_lightbox`, `forget_owner`, new hold, release and sweep functions),
  `dilla-desktop/src/screens/attachments/mod.rs` (the GIF card at ~238–290 and `gif_visibility`)
- Test: unit tests in `attachments/ui.rs`; `dilla-desktop/tests/attachments.rs`

**Interfaces:**
- Produces, in `attachments/ui.rs`:
  - `pub const GIF_BYTES_PLAYING: u64 = 256 * 1024 * 1024;`
  - `pub const THUMB_BYTES_KEPT: u64 = 128 * 1024 * 1024;`. This value is my ruling: the spec says "counts bytes" but
    names no number.
  - `pub enum Holder { Card, Lightbox }`.
  - `pub fn hold_whole(key: ImageKey, holder: Holder, cx: &mut App)` and `pub fn let_go_whole(key: ImageKey, holder:
    Holder, cx: &mut App)`. When the last holder goes, the slot, its byte count and its `media_owners` entry are
    removed, and the image goes through `release_pictures`.
  - `pub fn gif_seen(key: ImageKey, window: WindowId, cx: &mut App)`. A card that paints at least half visible calls
    it.
  - `pub fn gifs_frame_done(window: WindowId, cx: &mut App)`. Each playing GIF of `window` not seen in this frame is let
    go as `Holder::Card`. Call it once per frame from a canvas placed after the message log, so it paints after the
    rows.
  - `land_image` gains `bytes: u64` (`decoded_size`, computed in the existing `background_spawn`).
  - `#[cfg(any(test, feature = "test-hooks"))] pub fn released_count() -> usize`.
- **Rulings:**
  - A GIF evicted by the budget while still visible shows its still until it scrolls off and back. It does not decode
    again in a loop.
  - `gif_plays` entries go only in `forget_owner`, never on scroll-off or eviction, so the 5-minute limit survives.

- [ ] **Step 1: Write the failing tests.**
  - `a_gif_scrolled_off_lets_go_of_its_frames`: the whole slot is `Ready`. The card is seen in frame 1 and not in
    frame 2. After `gifs_frame_done`, the slot is gone, `released_count()` went up by 1, and `gif_plays[card].since` is
    unchanged.
  - `scrolling_back_shows_the_still_until_the_decode_lands`: the slot is `Loading` and the thumbnail is shown.
    `gif_played` does not restart `since`.
  - `the_play_limit_survives_scroll_off`: the GIF first plays at t0, scrolls off at t0+1 min and is back at t0+4 min.
    `may_play(t0 + 5 min)` is false.
  - `the_lightbox_keeps_a_gif_its_card_let_go`: hold the key as Card and Lightbox. The card goes, and the slot stays
    `Ready` with no release. `close_lightbox` then releases it once.
  - `the_playing_budget_evicts_the_least_recently_visible`: A, B and C land at 100 MB each and were seen in frames 1, 2
    and 3. A is released, and B and C stay.
  - `thumbnail_eviction_releases_the_decode`: 513 thumbnails give one eviction and one release.
    `thumbnails_are_bounded_by_bytes`: three thumbnails of 50 MB keep the newest two.
  - The existing `thumbnails_are_bounded`, `forget_owner_still_clears_all` and
    `a_posted_gif_plays_while_half_visible_for_five_minutes` keep passing.
- [ ] **Step 2: Run them and see them fail** (`cargo test -p dilla-desktop --lib screens::attachments`).
- [ ] **Step 3: Implement.** Both the inline card and the lightbox use the whole key (`thumb: false`). `close_lightbox`
  lets go as `Lightbox` instead of `retain(thumb)`. Evicted thumbnails go through `release_pictures`. The byte map is
  kept in step with `images` in every removal path (`forget_owner` and `release` included).
- [ ] **Step 4: Run the tests and see them pass.** `cargo test -p dilla-desktop --features automation --test
  attachments` passes without blessing.
- [ ] **Step 5: Commit** (`desktop: GIFs decode only while visible, within a byte budget`).

### Task 5: The film strip reveals its selection

**Files:**
- Modify: `dilla-desktop/src/screens/voice/mod.rs` (`VoiceUi` gains `strip_scroll: ScrollHandle`; the strip at
  ~3502–3540; `stage_key` at ~3666; the pointer selection at ~4227)
- Test: unit tests in `voice/mod.rs`; `dilla-desktop/tests/voice.rs`

**Interfaces:**
- Produces:
  - `fn strip_index(selected: usize, focused_at: Option<usize>) -> Option<usize>`. It returns `None` when `selected`
    is the focused tile, `selected - 1` when it comes after it, and `selected` otherwise.
  - `fn reveal_selected(ui: &VoiceUi)`, which calls `strip_scroll.scroll_to_item(i)`. GPUI's `FirstVisible` strategy
    already scrolls minimally on x (`core/vendor/gpui-pre/src/elements/div.rs:4455`). It measures the scroll container's
    direct children, so the tiles become direct children of the tracked `voice-film-strip` element, or use the anchor
    form at `div.rs:4275`. The pixels must not change: no golden is re-blessed.
- **Ruling (pointer):** a click on a strip tile makes it the main tile today, so it leaves the strip. The pointer path
  calls the same `reveal_selected`, which is then a no-op. No other pointer behaviour is added.

- [ ] **Step 1: Write the failing tests.**
  - `strip_index_skips_the_main_tile`: `(0, Some(0))` gives `None`, `(3, Some(1))` gives `Some(2)`, and `(0, Some(2))`
    gives `Some(0)`.
  - `an_arrow_selection_reveals_its_strip_tile`: a call with 10 tiles at 1280×800 and tile 0 focused. After 9 presses of
    Right, the bounds of `voice-strip-tile-8` lie inside `voice-film-strip`, and its right edge is within 1 px of the
    strip's right edge less `TILE_GAP` (minimal, not centred). One press of Left leaves the scroll offset unchanged.
  - `selecting_the_main_tile_scrolls_nothing`: scroll the strip by wheel, then select the main tile with the pointer.
    The offset is unchanged.
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the tests and see them pass.** `cargo test -p dilla-desktop --features automation --test voice`
  passes without blessing.
- [ ] **Step 5: Commit** (`desktop: the film strip scrolls to show the selected tile`).

### Task 6: Shortcut keys on the live layout: core, X11 and the row [strings]

**Gate:** ask Jonas before this task starts, using AskUserQuestion. The spec's "existing 'can't be used' state" does not
exist for system-wide rows. The recommended option is a new key, `signalSettings.keyboard.globalNotOnLayout` = "This key
isn’t on your current keyboard layout". The alternative is to reuse `globalNoBackend` ("System-wide shortcuts aren’t
available here"). Apply his answer.

**Files:**
- Modify: `dilla-desktop/src/native/global_keys/mod.rs` (`Unsupported::NotOnLayout`, `Matcher::unmapped`,
  `Matcher::relayout`), `dilla-desktop/src/native/global_keys/x11.rs` (`Mapping` becomes `GroupMap`; the observer
  selects XKB state), `dilla-desktop/src/screens/user_settings/keyboard.rs` (`global_reason_on` for the new variant),
  `packages/web/src/strings/signalSettings.ts`, `strings.rs` (generated)
- Test: unit tests in `global_keys/mod.rs`, `x11.rs` and `keyboard.rs`

**Interfaces:**
- Produces, for T7:
  - `Unsupported::NotOnLayout`.
  - `pub(super) fn unmapped(&self) -> Vec<VoiceAction>`: bound actions none of whose chords' keys mapped.
  - `pub(super) fn relayout(&mut self, keys: &VoiceKeys, key_of: impl Fn(&str) -> Option<u32>, out: &mut Vec<(VoiceAction,
    Edge)>)`: it releases every active action into `out`, keeps `held`, and rebuilds `chords`.
  - `pub(super) fn registrations(&self, bound: &[VoiceAction]) -> Vec<(VoiceAction, Registration)>`: `Active`, or
    `Unsupported(NotOnLayout)` for unmapped actions. A backend sends it as `Event::Registered(generation, …)` after a
    relayout.
  - The seam stays `Matcher::with`'s `key_of`, and each backend builds `key_of` from its layout table.
- X11: `struct GroupMap { min: u32, per: usize, keysyms: Vec<u32> }`, with `fn keysym(&self, code: u32, group: u8) ->
  u32` (level 0 of that group, falling back to group 0 where the key has fewer groups) and `fn types(&self, keysym: u32,
  group: u8) -> bool`. Events feed `keysym(code, current_group)`. `key_of` is `keysym(k)` filtered by
  `types(v, current_group)`. The observer reads the current group with `xkb_get_state` and follows `StateNotify` group
  changes and `NewKeyboardNotify`/`MapNotify`, plus the existing `MappingNotify` (x11rb `xkb`, no new crate). Wayland is
  unchanged.

- [ ] **Step 1: Write the failing tests.**
  - `an_unmapped_chord_is_reported_not_dropped`: mute "ctrl-shift-ö" with a `key_of` that has no 'ö' gives
    `unmapped() == [Mute]` and `registrations` → `Unsupported(NotOnLayout)` for Mute and `Active` for the others.
  - `a_layout_change_releases_what_is_held`: hold PTT and Ctrl, then `relayout` to a table without the PTT key. `out`
    holds `(PushToTalk, Released)`, and a following Ctrl+mute key still yields `(Mute, Pressed)`.
  - `the_current_group_s_keysym_matches` (x11.rs): keycode 47 is `semicolon` in group 0 and `odiaeresis` (0xf6) in
    group 1. "ctrl-ö" is unmapped in group 0. In group 1, feeding `(47, keysym(47, 1))` with Ctrl down yields Mute
    Pressed.
  - `a_group_switch_remaps` (x11.rs): "ctrl-;" matches in group 0 and is unmapped after the switch to group 1.
  - `not_on_layout_has_its_reason` (keyboard.rs): the row's note is the gated string.
- [ ] **Step 2: Run them and see them fail** (`cargo test -p dilla-desktop --lib native::global_keys
  screens::user_settings::keyboard`).
- [ ] **Step 3: Implement.** Captured keys that need Shift or AltGr stay refused (`ptt.rs` is unchanged). Never log a
  keysym, a group's contents or a chord. Run `node scripts/gen-gpui-strings.mjs` if the gate added a key.
- [ ] **Step 4: Run the tests and see them pass,** along with `cargo test -p dilla-desktop --features automation --test
  user_settings`. Re-bless the Keyboard golden only if its pixels changed (they should not).
- [ ] **Step 5: Commit** (`desktop: system-wide shortcuts follow the X11 layout group`).

### Task 7: Shortcut keys on the live layout: Windows and macOS

**Files:**
- Modify: `dilla-desktop/src/native/global_keys/windows.rs` (`key_vk` and `vk_of` go through a layout scan; the hook
  thread re-reads the layout; the overlong `key_edge` doc at ~135–146), `dilla-desktop/src/native/global_keys/macos.rs`
  (`key_kvk` and `kvk_of` go through a `UcTable`; the layout-change observer), `dilla-desktop/Cargo.toml`
  (`windows-sys` features for `VkKeyScanExW`, `GetKeyboardLayout`, `SetWinEventHook`; the macOS Carbon links if any are
  missing)
- Test: unit tests in `windows.rs` and `macos.rs`. They are pure, so they run on Linux, on the Windows CI job and on
  dilla-MacBook.

**Interfaces:**
- Consumes: `Matcher::relayout`, `registrations`, `Unsupported::NotOnLayout` (T6).
- Produces:
  - Windows: `fn key_vk_on(key: &str, scan: &dyn Fn(char) -> Option<(u32 /*vk*/, u8 /*shift state*/)>) -> Option<u32>`.
    Named keys and F1–F24 keep their fixed codes. A character maps only with shift state 0; Shift or AltGr gives `None`
    (unmapped). Characters outside the BMP give `None`. Production `scan` is `VkKeyScanExW(c, hkl)`, where `hkl` is
    `GetKeyboardLayout` of the foreground window's thread. The `PUNCTUATION` table goes.
  - macOS: `pub(super) struct UcTable(Vec<(char, u32)>)` with `UcTable::current()`. It reads
    `TISCopyCurrentKeyboardLayoutInputSource` and runs `UCKeyTranslate` over the character key codes 0x00..=0x7E with
    no modifiers and no dead keys, lower-cased. It also provides `fn key_kvk_on(key: &str, table: &UcTable) ->
    Option<u32>`. The `ANSI` table goes, and the named and function tables stay.
- **Rulings:**
  - Windows re-reads the foreground layout on `EVENT_SYSTEM_FOREGROUND` (`SetWinEventHook`, out of context, on the hook
    thread) and on a `LAYOUT_TICK_MS: u32 = 200` thread timer. GPUI's `WM_INPUTLANGCHANGE` reaches only Dilla's own
    windows, and Windows keeps a layout per thread. The thread rebuilds only when the HKL changed, and never inside the
    hook proc.
  - macOS calls TIS on the main thread only (macOS 14 asserts the main queue). Layout changes come from
    `kTISNotifySelectedKeyboardInputSourceChanged` on the distributed notification center, observed on the main run
    loop. The built table goes to the tap thread over a channel, and that thread calls `relayout`.

- [ ] **Step 1: Write the failing tests.**
  - `swedish_punctuation_matches_through_the_layout`: a Swedish scan has '+' at 0xBB, '-' at 0xBD and '§' at 0xDC, all
    state 0. "ctrl-+", "ctrl--" and "ctrl-§" each yield Pressed for their vk.
  - `non_ascii_maps_on_windows`: 'ö' at 0xC0 in state 0 maps.
  - `a_character_needing_shift_is_not_on_the_layout`: '/' at (0x37, 1) gives `None`, so the action is unmapped.
  - `a_layout_change_remaps_on_windows`: "ctrl-ö" is unmapped under a US scan and maps under the Swedish scan after
    `relayout`.
  - `azerty_a_is_read_where_azerty_types_it` (macOS): a French `UcTable` has 'a' at 0x0C. "cmd-shift-a" pressed at 0x0C
    yields Pressed, and at 0x00 yields nothing.
  - `a_layout_change_remaps_on_macos`.
  - Update the existing `vk_of_maps_chords` and `carbon_of`/`kvk_of` tests to pass a US scan or table.
  - Doc check: `LC_ALL=C.UTF-8 awk 'NR>=135 && NR<=146 && length > 120' dilla-desktop/src/native/global_keys/windows.rs`
    prints nothing.
- [ ] **Step 2: Run them and see them fail** (`cargo test -p dilla-desktop --lib native::global_keys`, then the macOS
  FFI build on dilla-MacBook with the same command).
- [ ] **Step 3: Implement.** Allocate nothing and do no work in the Windows hook proc or the macOS tap callback beyond
  `Matcher::feed`. Log nothing about layouts or keys.
- [ ] **Step 4: Run the tests and see them pass** on Linux and on dilla-MacBook. The Windows FFI build is proven by the
  Windows CI job after the push (T15).
- [ ] **Step 5: Commit** (`desktop: system-wide shortcuts follow the Windows and macOS layout`).

### Task 8: Screenshot tests compare text

**Files:**
- Modify:
  - `dilla-desktop-ui/src/text.rs`: `Hooks.probe` becomes `report: Option<fn(&mut Window, Bounds<Pixels>, &str, u64)>`,
    called where a `Line` paints its text with the string as drawn (after the ellipsis cut) and its box group.
    `paragraph` gives its lines one group.
  - `dilla-desktop/src/automation.rs`: `record_text`, `text_lines`, `text_probe`, `typed_text_probe`,
    `typed_line_probe` (each typed line reports its text), and the `text-bounds` reply.
  - `parity/src/driver.rs`: `TextLine` and `text_lines()`; `text_bounds()` keeps returning `ElementInfo` for the mask.
  - `parity/src/screen.rs`: `native_screen` writes and compares the sidecar; `ParityFailure::Text`.
  - `parity/Cargo.toml`: `similar`, which is already in the lockfile.
  - `parity/TOLERANCES.md` and `parity/references/linux/README.md`: a "Text sidecars" section.
- Create: `parity/src/text_check.rs` and `parity/references/linux/native/<golden>-2x.txt` (one per native PNG, 85 at
  plan time).
- Test: unit tests in `text_check.rs`; `parity/tests/screen.rs`; an automation test in `dilla-desktop/src/automation.rs`

**Interfaces:**
- Produces:
  - `text-bounds -> ok <json>`, where the JSON is `[[x, y, w, h, group, "drawn text"], …]` in logical pixels. It is
    sent only in the automation build.
  - `pub struct TextLine { pub bounds: ElementInfo, pub group: u64, pub text: String }`.
  - `pub enum TextRule { Exact, WholeLines }`.
  - `pub fn sidecar_of(lines: &[TextLine]) -> String`: one line per box, boxes in reading order. Rows are tops within
    2 logical px of each other, ordered top to bottom, then left to right. A box's wrapped lines are joined with `\t`,
    and a literal tab or backslash in the text is escaped as `\\t` or `\\\\`.
  - `pub fn compare_text(expected: &str, drawn: &[TextLine], rule: TextRule) -> Result<(), String>`. The `Err` holds a
    unified line diff.
  - `ParityFailure::Text { golden: String, diff: String }`.
- **Rules:**
  - `Exact` (Linux) compares sidecar lines byte for byte.
  - `WholeLines` (macOS, and the `assert_native_screen_with` one-system-font control run) first removes every space
    and tab from both sides of a box, so wrap points don't count. It then compares exactly, except when a cut is
    involved. A drawn box ending in "…" must have its text before the "…" as a prefix of the expected box with any
    trailing "…" removed. A Linux-cut expected box ("…") that macOS draws in full must be a prefix of the drawn box.
    The second case is my ruling: the spec covered only the macOS cut.
  - Web-referenced screens keep the mask only. Pixels inside text boxes stay masked.
  - `DILLA_PARITY_BLESS=1` writes the PNG and the `.txt`. `DILLA_PARITY_BLESS=text` writes only the `.txt`.

- [ ] **Step 1: Write the failing tests.**
  - `linux_compares_every_line_exactly`: one changed character fails, with a diff that shows `-` and `+` lines.
  - `a_missing_or_extra_box_fails`.
  - `reading_order_is_rows_then_columns`: boxes at (x 50, y 10), (x 10, y 11) and (x 0, y 30) give the order
    x 10, x 50, then the y 30 box.
  - `mac_joins_wrapped_lines`: expected "hello\tworld" passes `WholeLines` against a drawn "hello world" and fails
    `Exact`.
  - `mac_accepts_a_cut_prefix_only`: "Pick a conv…" passes against "Pick a conversation or start one", and
    "Pick a cam…" fails.
  - `mac_accepts_a_linux_cut_it_draws_whole`.
  - `sidecar_escapes_tabs`.
  - Automation: `text_bounds_reply_carries_the_drawn_string`. An ellipsised `Line` reports text ending in "…", and a
    3-line `paragraph` reports one group.
  - Harness negative control in `parity/tests/screen.rs`: `a_wrong_string_fails_the_native_gate`. Copy one golden and
    its `.txt` into a temp root, change one character in the `.txt`, and `assert_native_screen_at` gives
    `ParityFailure::Text`.
- [ ] **Step 2: Run them and see them fail** (`cargo test -p dilla-parity --lib text_check`, then `--test screen`).
- [ ] **Step 3: Implement.** A missing `.txt` beside a native PNG fails, unless blessing.
- [ ] **Step 4: Bless every native sidecar once, then review that large diff.**
  1. Run `DILLA_PARITY_BLESS=text cargo test -p dilla-desktop --features automation`.
  2. Run `git status --porcelain clients/desktop/parity/references`. It shows only new `-2x.txt` files, as many as
     there are native PNGs, and no modified PNG.
  3. A new file-only test, `every_native_golden_has_a_sane_sidecar` in `parity/tests/screen.rs`, checks that every
     native PNG has a `.txt` and that no line is empty, contains U+FFFD, or is only "…". It passes.
  4. Determinism: run the native suite twice without blessing. Both runs pass (Review Focus 5).
  5. The review is split in four. Four sonnet reviewers run in parallel, each on an alphabetical quarter of the
     goldens. They open each PNG next to its `.txt` and check that every visible string appears once, in reading
     order, with "…" where the picture shows a cut, and nothing invisible appears. Each reviewer reports
     `golden: line: problem` only.
  6. A reported problem is a capture bug. Fix the probe (never by hand-editing a `.txt`), re-bless text only, and
     repeat sub-steps 2–4.
  7. The README gets one section ("Native goldens carry a text sidecar since desktop polish 2") rather than per-row
     edits. Run `node --test scripts/behaviour-gates.test.mjs`.
- [ ] **Step 5: Run the tests and see them pass.** The whole `cargo test -p dilla-desktop --features automation` and
  `cargo test -p dilla-parity` pass.
- [ ] **Step 6: Commit** (`parity: native goldens compare their drawn strings`). The sidecars go in the same commit.

### Task 9: Flake: the Go package walk enters `target/`

**Files:**
- Modify: `scripts/go-shard.mjs` (`SETS.go`, `goList`, `discover`), plus any other `./...` from the repository root in
  `scripts/ci-local.mjs` (find them with grep)
- Test: `scripts/go-shard.test.mjs`

**Interfaces:**
- Produces: `export function moduleRoots(root, { readdir } = {}) -> string[]`. It returns `./<dir>/...` for each
  top-level directory that holds `.go` files of this module (no nested `go.mod`), and never one named `target`,
  `node_modules`, or starting with `.` or `_`. It adds `.` if the root itself has `.go` files. `discover` expands a
  `./...` pattern through it.

- [ ] **Step 1: Reproduce.** While a loop creates and deletes temporary directories under `target/` (as a Rust build
  does), run `node scripts/go-shard.mjs go --list` N=50 times under load. Record k/50 failures with the `go list`
  stderr, with paths only.
- [ ] **Step 2: Write the failing test** `the_go_walk_never_names_target`. With an injected `readdir` holding `cmd`,
  `internal`, `target` and `node_modules`, the patterns given to `list` are exactly `./cmd/...` and `./internal/...`.
  The existing `discover` tests keep passing. Run `node --test scripts/go-shard.test.mjs` and see it fail.
- [ ] **Step 3: Implement.** Check once, on a quiet tree, that the union of the new patterns lists the same packages as
  `go list ./...` minus anything under `target/`. Put the diff, which should be empty, in the report.
- [ ] **Step 4: Run the test and see it pass.** Repeat step 1 for the "after" count: 0/50.
- [ ] **Step 5: Commit** (`ci: the Go package walk never enters target/`).

### Task 10: Flake: the Storybook phone screenshot times out

**Files:**
- Modify: `packages/ui/scripts/shoot-stories.mjs` and whatever the root cause names (a story, the static server, the
  shooter's page lifecycle)
- Test: the shooter's existing node tests, or a new `packages/ui/scripts/shoot-stories.test.mjs` case for the root cause

- [ ] **Step 1: Reproduce.** Run the phone viewport shoot N=20 times under load and record k/20. For each failure, keep
  the story id, the page's console and page errors, and whether `#storybook-root` was empty or never rendered. That is
  the shooter's own output, with no screenshots of user data.
- [ ] **Step 2: Find the root cause** (superpowers:systematic-debugging) and write a test that fails because of it,
  for example a story that throws under a phone viewport, or a server that serves partial assets under load. Run it and
  see it fail.
- [ ] **Step 3: Fix the cause.** Keep the 60 s timeouts as they are.
- [ ] **Step 4: Run the test and see it pass.** Repeat step 1 for the "after" count: 0/20.
- [ ] **Step 5: Commit** (`ui: <root cause> no longer stalls the phone screenshot`).

### Task 11: Flake: `bot_next_queued_track_gap_is_under_150_ms`

**Files:**
- Modify: whatever the root cause names: `dilla-media/tests/call.rs` (~463–560) and its music helpers, or the Bot's
  player under `internal/bot/` (find it from the `/play` queue path)
- Test: `dilla-media/tests/call.rs` (`#[ignore]`, real dillad, Bot and SFU)

- [ ] **Step 1: Reproduce.** Run `cargo test -p dilla-media --test call -- --ignored --exact
  bot_next_queued_track_gap_is_under_150_ms` N=20 times under load and record k/20. Keep the test's edge lists and the
  Bot's journal codes (no titles or ids).
- [ ] **Step 2: Find the root cause** of "the next track never started". Candidate races to rule in or out: the queue
  add lands after the first 5 s track already ended (the test queues on wall-clock timing), the advance missing a queue
  that changed during the switch, or the listener's subscription to the new track's stream. Write a test that fails for
  that cause, deterministically if the cause allows it (an event-ordered unit test in the Bot's player, for example).
  Run it and see it fail.
- [ ] **Step 3: Fix the cause.** A test-side fix may only replace a wall-clock wait with a wait on the event it means.
  The 150 ms threshold and the 11 s window stay.
- [ ] **Step 4: Run the test and see it pass.** Repeat step 1 for the "after" count: 0/20.
- [ ] **Step 5: Commit.**

### Task 12: Flake: the role panel's "helper status: conflict"

**Files:**
- Modify: whatever the trace names, starting from `internal/bot/service/role_panel_interactions.go` (~84–190) and
  `interaction_dispatch.go` (status 4 at :22, the retry at ~696)
- Test: a Go test in `internal/bot/service/`; `dilla-desktop/tests/bot.rs::a_role_panel_published_from_the_command_registers`
  (`#[ignore]`, real dillad)

- [ ] **Step 1: Trace first.** Find every path that returns `interactionStatusConflict` (4) for a publish. Search the
  handler, its store calls and the helper beneath them, not only `publish`. Then reproduce: run the desktop test N=20
  times under load and record k/20. Log only the status and code at each return (temporary, removed before commit).
- [ ] **Step 2: Write the failing Go test** that drives the conflicting order you found (for example a revision read
  before a concurrent registration commits). Run `go test ./internal/bot/service -run <name>` and see it fail.
- [ ] **Step 3: Fix the cause.** Do not widen `retryConflict` or add a retry.
- [ ] **Step 4: Run the test and see it pass.** Repeat step 1 for the "after" count: 0/20.
- [ ] **Step 5: Commit.**

### Task 13: Minors: installers, testports, testkit

**Files:**
- Modify: `deploy/install.sh:681-713` and `deploy/install-bot.sh` (the verbatim `prune_staging` block, both identical),
  `deploy/install_bot_test.sh` (~685–738), `internal/testports/testports.go:88-110`, `testkit/src/ds/remote.rs`
  (`Restarting` at ~811, `RestartingTransport::await_input`)
- Test: `deploy/install_bot_test.sh`, `internal/testports/testports_test.go`, `testkit/src/ds/remote.rs` tests

**Interfaces:**
- Produces:
  - In `prune_staging`, the self-skip becomes `[ "$ps_dir" -ef "$WORK" ] && continue`, in both files.
  - `free(ctx, port)` also tries a TCP listen on `127.0.0.1:<port>` and reports not free when that fails.
  - `Restarting<S>` keeps the deadline that the first interrupted read started under: each retry sets the remaining
    read timeout, and a spent deadline answers `ErrorKind::TimedOut`. The original timeout is restored afterwards.
    `await_input` retries with the remaining `NextTimeout` the same way.
  - Time comes from a `now: fn() -> Instant` field, with `Instant::now` as the default, so the test can use a fake
    clock without sleeping.

- [ ] **Step 1: Write the failing tests.**
  - In `install_bot_test.sh`, `an interrupted run's own staging directory survives a trailing-slash TMPDIR`: run with
    `TMPDIR="$BS/"` and this run's own staging directory touched 3 hours ago. It is not removed. The existing verbatim
    comparison of the two blocks still passes.
  - `TestFreeSeesALoopbackHolder`: hold a TCP listener on `127.0.0.1:p`, and `free(ctx, p)` is false. It fails on
    dilla-MacBook (`go test ./internal/testports -run TestFreeSeesALoopbackHolder`). Linux already passes, so record
    the macOS before/after in the report.
  - `an_interrupted_read_keeps_its_deadline`: a fake stream answers `Interrupted` every time and advances the fake
    clock by each read timeout it is given. The timeouts it sees shrink, and the read ends `TimedOut` once 60 s have
    passed in total. Today it never ends.
- [ ] **Step 2: Run them and see them fail** (`bash deploy/install_bot_test.sh`, the Go test on dilla-MacBook,
  `cargo test -p dilla-testkit --lib ds::remote`).
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the tests and see them pass,** along with `npm run test:install`.
- [ ] **Step 5: Commit** (`deploy, testports, testkit: late-review minors`).

### Task 14: Release notes and deploy docs

**Files:**
- Modify: `docs/deploy/releases/v0.1.0-gpui6.md` ("Installers clean up after themselves": name both prefixes,
  `dilla-install.XXXXXXXXXX` and `dilla-install-bot.XXXXXXXXXX`, as the published notes do; add the exception below),
  `docs/deploy/README.md` (near :516 and in **Old key copies**: removing superseded v1 database-key copies under
  `/var/backups/dillabot` is the one documented exception to "installers never delete a backup", Jonas 2026-12-01; a new
  `### Release notes checklist` subsection, since none exists yet, whose first item reads: "When a release ships a wasm
  core or Bot core byte-identical to the previous one, say so: its `.prev` rollback is then a no-op. Compare with
  `sha256sum` of the two releases' assets."), `docs/deploy/releases/v0.1.0-signal1.md:101-107` (replace "remove old
  copies by hand" with a pointer to the later installer behaviour and the exception)
- Test: `npm run check:docs` and `npm run check:private-refs`, which pass. A grep for "remove old copies by hand" in
  `docs/` returns nothing (it returns a match before).

- [ ] **Step 1:** Run the grep and see it match.
- [ ] **Step 2:** Edit as listed.
- [ ] **Step 3:** Run the grep and the checks and see them pass.
- [ ] **Step 4: Commit** (`docs: staging prefixes, the backup exception, and the byte-identical rule`).

### Task 15: User docs, review, ci:local and push (controller)

- [ ] **Step 1 (haiku): User docs.**
  - `docs/user/desktop.md`: the GIF line at ~81 (GIFs play while on screen; scrolling away stops one, and it shows its
    still until it plays again). The failed-action paragraph (grep "Try again"): a dialog that cannot reach the server
    unlocks after about 15 seconds with "Couldn’t reach the server. Try again." The layout note at ~319–328: shortcuts
    follow the active layout on X11, Windows and macOS, and a key missing from the current layout shows the T6 reason.
  - `docs/user/voice.md` around :157: the same layout rule.
  - `docs/user/getting-started.md` ~1191: the GIF paragraph.
  - `README.md` "what works": only if a row says otherwise today, for example a layout limitation under "not there
    yet".
- [ ] **Step 2: Screenshots.** Run `npm run docs:shots:desktop`, then `git status docs/user/screenshots`. Commit any
  re-shot screenshots. `npm run check:docs-shots` and `npm run check:docs` pass.
- [ ] **Step 3: Release notes draft.** Create `docs/deploy/releases/v0.1.0-gpui7.md` with "Before you upgrade" (nothing
  new expected; confirm from the diff), the installer and testports fixes, and "## Desktop alpha.7" (dialogs, GIFs, the
  film strip, layouts). Apply T14's checklist: compare the wasm core and the Bot core with gpui6's, and say whether they
  are byte-identical.
- [ ] **Step 4: "Needs Jonas" manual checks,** listed in the PR body and recorded with results once he has run them:
  1. X11: `setxkbmap -layout us,se -option grp:alt_shift_toggle`. Bind mute to Ctrl+Shift+Ö. It works in the `se`
     group from another window, and the row shows the T6 reason in `us`. Holding push-to-talk through a group switch
     releases it.
  2. Wayland (KDE): unchanged behaviour through the portal.
  3. Windows: a Swedish layout. Bind Ctrl+Plus and Ctrl+§. Switch layouts with Win+Space while a game or browser has
     focus. Check a Ctrl+Ö binding.
  4. macOS: a French (AZERTY) and a Swedish input source, switched from the menu bar while another app has focus.
  5. Busy dialogs: take the network down (Wi-Fi off), try a removal, a kick and a webhook delete. Each unlocks within
     about 15 s with the new copy, and nothing lands after the network returns.
  6. GIFs: scroll a GIF-heavy channel for a few minutes and watch the app's memory in the system monitor. It levels off
     and does not climb with every GIF passed.
  7. Film strip: arrow through ten or more tiles.
- [ ] **Step 5: Whole-branch review** (opus) against this plan and the spec, with the Review Focus list in hand. Run one
  fix wave.
- [ ] **Step 6: Run `npm run ci:local -- --changed`** and see it go green. Delete `target/debug/incremental`. Push and
  open the PR against `main`. Act on the first failing CI job at once (the Windows FFI build of T7 included). Leave
  issues untouched.
