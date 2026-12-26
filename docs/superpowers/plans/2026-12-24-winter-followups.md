# Winter follow-ups Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Close the follow-ups parked by the winter batch (PR #303): a pins loading and error state, gone voice channels and players, a livekit-client 2.26 re-audit, one error-code vocabulary, fewer privacy-guard false positives, a wider Windows throw guard, and the missing tests.

**Architecture:** Small, independent fixes in the GPUI desktop client (`clients/desktop/dilla-client`, `dilla-desktop`, `dilla-media`), the vendored webrtc-sys guard, the web media harness (`packages/media`) and `scripts/check-log-privacy.mjs`. T10 changes server retention, so the server ships with the next desktop release.

**Tech Stack:** Rust (GPUI, tokio), TypeScript (livekit-client 2.26.3), Node test runner, Go (comments only).

**Spec:** No design doc. The requirements are this plan plus the scout report `/home/thim/.cache/dg/winter-followups/scout.md` (file:line evidence for every item, as of f652698c4), and these decisions:
- **Jonas, 2026-12-24 (pins):** "Skeleton, then error + Retry". The dialog shows skeleton rows while the read is pending, and a one-line error with a Retry button when the read fails.
- **Ruling (naming):** a safe error cause is called `code` everywhere.
- **Ruling (`file_name`):** `file_name` stays flagged by the privacy guard; the `_name` rule is unchanged.
- **Ruling (Windows backtraces):** fix the comment in desktop-gpui.yml; don't enable line tables.

## Global Constraints

- Never log E2EE content, keys, ids, device names, paths, URLs, titles, app names, heights, fps, or who watches or speaks. New log lines log only a `code`.
- New UI strings go in `clients/desktop/dilla-desktop/src/strings.rs`, sorted, with the table guard tests passing.
- Builds: `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- <cmd> --locked`. Run only the targeted tests you touch; CI runs the full suites.
- Git: no compound git commands. `git add <paths>`, then `git commit -s --only <paths> -F /home/thim/.cache/dg/<msgfile>`. Trailers: `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and `Claude-Session: https://claude.ai/code/session_012Nny5K2B969mk49QX3XSXG`. Never add -A, stash, amend, rebase, --no-verify, or push.
- Run `bash /home/thim/.cache/dg/prune-dg.sh` after builds.
- Any change a user can see goes in `docs/user/` in the same task.

## Review Focus

1. Pins opened on a channel whose group isn't readable yet (parked read): it must show the skeleton, not the error, and land when the gate releases. Task 1 test `a_parked_pins_read_shows_the_skeleton_not_the_error`.
2. Pins Retry pressed twice quickly, or the dialog closed while the retried read is in flight: exactly one stale-safe read, no error left behind. Task 1 test `retry_clears_the_error_and_reads_once`.
3. Music NotFound, then the Bot is re-added to the call: polling resumes with the 1 s back-off, it doesn't stay parked. Task 2 test `a_not_found_player_is_not_read_again_until_a_snapshot_or_rejoin`.
4. The voice-gone refresh fires only for a gone channel, never on cancel or a full call, so no refresh storm. Task 2 table test.
5. Late pre-connect buffer under livekit-client 2.26.3: no mic audio can leave over the data channel before refusal. Task 3 test.

---

### Task 1: Pins dialog loading and error states

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/dialogs.rs:96-135` (`pins_dialog`)
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/ui.rs:1328` (`open_pins`, free fn), and the `MessageUi` close path
- Modify: `clients/desktop/dilla-desktop/src/strings.rs` (next to `shell.pins.empty`, :2443)
- Modify: `docs/user/desktop.md` (pins section)

**Interfaces:**
- Produces: `pub enum PinsView<'a> { Loading, Failed, Empty, List(&'a [PinnedItem]) }` and `pub fn pins_view(loaded: Option<&Vec<PinnedItem>>, failed: bool) -> PinsView<'_>` in dialogs.rs.
- Produces: a UI-side `pins_error: HashSet<ChannelId>` on the messages UI state, the same pattern as `bans_error` (`screens/members/mod.rs:141,328,338`).
- Consumes: `Skeleton::new(id, rows, label)` and `CouldNotLoad::new(id, message, retry_label, on_retry)` from `dilla-desktop-ui/src/components/settings/states.rs`, used the way `screens/members/pages.rs:332-350` uses them.

- [ ] **Step 1: Write the failing tests** in dialogs.rs `#[cfg(test)]`:
  - `pins_view_tells_unread_from_empty`:
    - `pins_view(None, false)` is `Loading`;
    - `pins_view(Some(&vec![]), false)` is `Empty`;
    - `pins_view(Some(&vec![item]), false)` is `List` with len 1;
    - `pins_view(None, true)` is `Failed`;
    - `pins_view(Some(&vec![item]), true)` is `Failed`. A failed retry wins over stale pins, because `close_pins` cleared them anyway.
  - `a_parked_pins_read_shows_the_skeleton_not_the_error`: the key is absent, no error is recorded, and the view is `Loading`.
  - `retry_clears_the_error_and_reads_once`: with `pins_error` holding the channel, the retry handler removes it before calling `load_pins` once. Assert the error set is empty, and that a fake or counting load hook was called exactly once after two presses within one frame. Guard: if the error is already cleared and a read is pending, a second press is a no-op.
- [ ] **Step 2: Run** `npm run cargo -- test -p dilla-desktop pins_view --locked`. Expected: FAIL (`pins_view` is not defined).
- [ ] **Step 3: Implement.**
  - `pins_dialog` matches on `pins_view(state.messages.pins.get(&channel), failed)`:
    - `Loading` shows `Skeleton::new("pins-loading", 3, t("shell.pins.loading"))`;
    - `Failed` shows `CouldNotLoad::new("pins-error", t("shell.pins.failed"), t("settingsRedesign.state.retry"), retry)`;
    - `Empty` and `List` behave as today.
  - In `open_pins`, the `load_pins` `Err` (dropped today, ui.rs:1330) inserts the channel into `pins_error`, logs only `e.code()`, and refreshes windows.
  - Opening, closing and retrying the dialog remove the channel from `pins_error`.
  - New strings:
    - `("shell.pins.loading", "Loading pinned messages…")`
    - `("shell.pins.failed", "Couldn't load pinned messages.")`
- [ ] **Step 4: Run** the tests from Step 2 plus `npm run cargo -- test -p dilla-desktop strings --locked`. Expected: PASS.
- [ ] **Step 5:** Add one sentence to the pins part of `docs/user/desktop.md` saying the list shows while it loads and offers Retry if it can't load. Commit.

### Task 2: Gone voice channels refresh the list; a gone music player stops polling

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/voice/mod.rs:2843-2860,2928` and `clients/desktop/dilla-desktop/src/screens/commands/builtins.rs:692`
- Modify: `clients/desktop/dilla-client/src/features/music.rs` (`refresh` :370-385, `retry_loop` ~:985, `follow_player` :920)
- Test: `clients/desktop/dilla-desktop/tests/voice.rs` (next to the `join_failure_key` table, :5442); music.rs tests (next to :1407)
- Modify: `docs/user/voice.md`, `docs/user/music.md`

**Interfaces:**
- Produces: `pub fn join_failure_refreshes(e: &ClientError) -> bool` in voice/mod.rs. It returns true exactly when `join_failure_key(e) == Some("voice.gone")`.
- Produces: `enum ReadOutcome { Retry, Permanent }` (private to music.rs), returned by the retry loop's read closure. `Permanent` means exactly that the refresh returned `MusicError::NotFound`.
- Consumes: `Client::refresh()` (dilla-client/src/client.rs:1240), which sends `Update::Structure`.

- [ ] **Step 1: Write the failing tests:**
  - `a_gone_voice_channel_refreshes_the_channel_list` (tests/voice.rs) checks the table:
    - true for `ClientError::Sync("E_HTTP_404")` and `Sync("E_NOT_FOUND")`;
    - false for `Sync("E_CALL_FULL")`, `Sync("E_CANCELLED")` and a network error.
  - `a_not_found_player_is_not_read_again_until_a_snapshot_or_rejoin` (music.rs, `#[tokio::test(start_paused = true)]`, the same harness as :1407 with `retrying(rx)`/`count`):
    - the read returns `Permanent`, and after `after(120s)` the count is still 1;
    - then `tx.send(playing(..))`, then back to unavailable: the count is 2 after 1 s, so the back-off restarted at `RETRY_FIRST`.
  - `refresh_maps_not_found_to_permanent`:
    - `NotFound` gives `Permanent`;
    - a transport error or `Unavailable` gives `Retry`.
- [ ] **Step 2: Run** `npm run cargo -- test -p dilla-desktop --test voice gone --locked` and `npm run cargo -- test -p dilla-client music:: --locked`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - Both join-failure arms call `client.refresh()` when `join_failure_refreshes(&e)`.
  - In `retry_loop`, on `Permanent` the loop parks: it awaits `states.changed()` until `!needs_read(state)` (then resets `wait = RETRY_FIRST` and continues) or `!bot_in_call` (return).
  - Statuses other than NotFound (Unavailable, status 12, transport) keep today's back-off.
- [ ] **Step 4: Run** the tests from Step 2. Expected: PASS.
- [ ] **Step 5: Docs.**
  - voice.md: a gone channel leaves the list after the notice.
  - music.md: "{bot} isn't playing music here" stays until the Bot plays or rejoins.
  - Commit.

### Task 3: livekit-client 2.26.3 re-audit (security)

**Files:**
- Modify: `packages/media/src/worker/manager.ts:~190-200` (`onPublished` and `refuseLateBuffer`) and its tests under `packages/media/test/`
- Modify: the comments only in `packages/media/src/connect.ts:67-83,244-251`, `packages/media/src/worker/pipeline.ts:52`, `packages/media/src/audio/rnnoise.ts:45`, `packages/media/harness/failclosed.ts:5`, `packages/media/harness/main.ts:1`, `packages/media/test/room.test.ts:1`, `packages/media/test/implements.ts:2`
- Modify: `packages/media/scripts/check-protocol-schema.mjs:2-17`
- Modify: the comments only in `internal/dillad/rtcv1_test.go:30,66`, `internal/dillad/rtcprotocol_test.go:17,20`, `internal/dillad/routes.go:324`, `internal/sfu/schema_test.go:20`

**Interfaces:**
- Consumes: livekit-client 2.26.3 in `node_modules/livekit-client/src`. It reads `getPreConnectBuffer()` at `LocalParticipant.ts:1433` before it emits `LocalTrackPublished` at `:1498`.
- Produces: none for other tasks.

- [ ] **Step 1: Write the failing test** `a_pre_connect_buffer_started_before_publish_never_reaches_the_data_channel` in packages/media/test. A stand-in participant starts a recorder before publishing, then publishes. Assert that no data-channel or byte-stream send carries buffered audio, and that the recorder is stopped. If the test passes on the current code, because `connect.ts` forces `preConnectBuffer: false` and `attachSender` refuses, keep it as the pin and record that in the report.
- [ ] **Step 2: Run** `npm --prefix packages/media test`. Expected: FAIL, or PASS documented as above.
- [ ] **Step 3: Implement.** If the late refusal can't stop a read that has already happened, refuse earlier: stop or flush the recorder on `LocalSenderCreated` or at `attachSender`, before publish. Rewrite the manager.ts:196 comment to the 2.26.3 order.
  - Update every 2.22.3 comment listed above to 2.26.3, and drop stale line numbers (cite symbols instead).
  - In `check-protocol-schema.mjs`, read `node_modules/@livekit/protocol/package.json`, state the real version, rerun the script, and fix every claim that no longer holds.
  - In `rtcprotocol_test.go:17`, the web client sends protocol 18 (see `internal/sfu/rtcjoin.go:33`).
- [ ] **Step 4: Run** `npm --prefix packages/media test`, `node packages/media/scripts/check-protocol-schema.mjs`, and `go test ./internal/dillad/ -run 'RTC|Protocol' ./internal/sfu/ -run Schema`. Expected: PASS.
- [ ] **Step 5: Commit.** Opus does both the implementing and the review, because this touches the E2EE plaintext boundary.

### Task 4: One vocabulary for safe error causes: `code`

**Files:**
- Modify:
  - `clients/desktop/dilla-client/src/client.rs:78-93` (`ClientError::code`) and `src/prefs.rs:30`;
  - `clients/desktop/dilla-media/src/app_audio/mod.rs:97` and `src/room.rs:215`;
  - `clients/desktop/dilla-desktop/src/native/autostart.rs:86`, the voice_prefs `values.rs:333`, `screens/voice/session.rs:3293`, and `screens/voice/mod.rs:2960` (`join_error_line`);
  - every call site of those methods;
  - `scripts/check-log-privacy.mjs:23,86,96` and its test.

**Interfaces:**
- Produces these renames:
  - `PrefsError::kind`, `AppAudioError::kind`, `StartupError::kind` and the voice_prefs `kind()` all become `code()`, returning `&'static str`;
  - `room_kind` becomes `room_code`, returning `&'static str` (no `String`);
  - `open_kind` becomes `open_code`.
- `std::io::Error::kind()` stays as it is.
- `ClientError::code()` maps these variants instead of `"other"`: Store `"store"`, NoIdentity `"no_identity"`, FactorRequired `"factor_required"`, UnknownChannel `"unknown_channel"`, Runtime `"runtime"`.
- `join_error_line` uses `e.code()` for the non-Sync arms and drops its own match.

- [ ] **Step 1: Write the failing test** `client_error_code_names_every_variant_without_its_text`. Build each `ClientError` variant carrying the secret string `"/home/x"`, and assert that `code()` equals its expected label and doesn't contain `"/home/x"`. Use an exhaustive `match` in the test helper, so a new variant fails to compile. Extend `scripts/check-log-privacy.test.mjs`: `room_code(` and `.code()` are allowed; `.kind()` is allowed only for `io::ErrorKind`, so keep `\.kind\(\)` in ALLOWED_ARG with a comment saying so.
- [ ] **Step 2: Run** `npm run cargo -- test -p dilla-client client_error_code --locked`. Expected: FAIL.
- [ ] **Step 3: Implement** the renames, and update ALLOWED_ARG and the two guard messages to name `.code()`. Grep for `"other"` consumers before changing the label.
- [ ] **Step 4: Run** the test from Step 2; `npm run cargo -- clippy -p dilla-client -p dilla-media -p dilla-desktop --tests --locked -- -D warnings`; `node --test scripts/check-log-privacy.test.mjs`; and `node scripts/check-log-privacy.mjs`. Expected: PASS, with `log privacy: ok`.
- [ ] **Step 5: Commit.**

### Task 5: Privacy guard false positives

**Files:**
- Modify: `scripts/check-log-privacy.mjs` (`readCall` :28-45, `splitArgs` ~:61, literal checks :92-100, `maskTestModules`, `loadAllowlist` :150-160)
- Test: `scripts/check-log-privacy.test.mjs`

**Interfaces:**
- Consumes: Task 4's ALLOWED_ARG.
- Produces: `maskComments(src): string`, which blanks `//` and `/* */` comments while keeping string, raw-string and char literals, and keeping newlines. Also `skipChar(src, i): number`, shared by `readCall`, `splitArgs` and `maskTestModules`.

- [ ] **Step 1: Write the failing tests:**
  - `findLeaks('log::warn!("x {e}", e = x.code());')` is `[]`, and `e = err` is flagged;
  - `// log::warn!("{e}")` and `/* log::warn!("{e}") */` give `[]`;
  - `log::warn!("{}", c == '(' )` parses and isn't flagged, and a `'}'` inside a cfg(test) module doesn't end the mask early;
  - `loadAllowlist` throws, naming the line, when a line has no `path:` part, and keeps a needle that contains ` #`. A comment is ` # ` with a space on both sides.
  - `_name` is unchanged (ruling): `{file_name}` is still flagged.
- [ ] **Step 2: Run** `node --test scripts/check-log-privacy.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement.** Named arguments map `{name}` to their expression, and the literal check skips a `{name}` whose expression matches ALLOWED_ARG. `maskComments` runs before `MACRO` matching. The char-literal regex is `/^'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F]+\}|.)|[^\\'])'/`; a lifetime has no closing quote, so it doesn't match. `loadAllowlist` splits on `/^(\S+):\s*(.*)$/`.
- [ ] **Step 4: Run** the test from Step 2 and `node scripts/check-log-privacy.mjs`. Expected: PASS, with `log privacy: ok`. Remove allowlist entries that are no longer needed.
- [ ] **Step 5: Commit.**

### Task 6: Windows throw guard and small text fixes

**Files:**
- Modify: `clients/desktop/dilla-desktop/tests/vendored_patches.rs:~663-700` (`webrtc_sys_throws_only_owned_errors`), `core/vendor/README.md:269-273`
- Modify: the continuation alignment at the `throw_error(` sites listed in scout §8 (`core/vendor/webrtc-sys/src/{frame_cryptor,jsep,peer_connection,peer_connection_factory,rtp_sender,rtp_transceiver}.cpp`, `include/livekit/yuv_helper.h:30-33`)
- Modify: `.github/workflows/desktop-gpui.yml:271` (comment), `internal/sfu/rtcjoin.go:43-51` (comment)
- Modify: `clients/desktop/dilla-desktop/src/instances/view.rs:831`

**Interfaces:**
- Produces: `fn offending_throws(text: &str) -> Vec<usize>` (1-based line numbers) in vendored_patches.rs.

- [ ] **Step 1: Write the failing tests:**
  - `offending_throws_flags_std_exceptions_with_parens_or_braces`: flags `throw std::runtime_error("x")`, `throw std::logic_error{msg}` and `throw std::invalid_argument(s)`;
  - it ignores `throw;`, `throw_error("x")`, `throw OwnedError(s)` and `// throw std::runtime_error(`;
  - `nvidia_sources_are_skipped`: the path filter skips any path with a `nvidia` component;
  - a test that the instances-window menu button's a11y name equals `t("titlebar.menu")`, following the titlebar.rs:1124 pattern.
- [ ] **Step 2: Run** `npm run cargo -- test -p dilla-desktop --test vendored_patches --locked`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - The regex over each line, after stripping `//`, is `\bthrow\s+(?:std::)?(?:runtime_error|logic_error|invalid_argument|domain_error|length_error|out_of_range|range_error|overflow_error|underflow_error|exception)\s*[({]`. The walk skips `src/nvidia/`.
  - README: "every throw under src/ (except the vendored NVIDIA SDK in src/nvidia/, whose exceptions own their text; NvCodecUtils.h's std::invalid_argument is a known exclusion) and include/".
  - Re-indent the continuations to the `throw_error(` paren.
  - The yml comment becomes: names its frame by symbol, not file:line, because `CARGO_PROFILE_*_DEBUG=0`.
  - Rewrite the rtcjoin.go comment as two full sentences.
  - view.rs uses `t("titlebar.menu")`.
- [ ] **Step 4: Run** the tests from Step 2 and the a11y test. Expected: PASS.
- [ ] **Step 5: Commit.**

### Task 7: Missing tests (AFK, pins, share cancel)

**Files:**
- Test: `clients/desktop/dilla-client/src/features/ring.rs` tests (orchestration around `read_afk` :1075-1126)
- Test: `clients/desktop/dilla-client/src/features/messages.rs` tests (next to :765)
- Modify and test: `clients/desktop/dilla-desktop/src/screens/voice/session.rs:3053-3078` (`publish_share`) and `publish_camera`
- Modify: `clients/desktop/dilla-client/src/features/history/share.rs` test `only_this_devices_claim…` (drop the 4th unused scripted answer)

**Interfaces:**
- Produces: `fn open_failure(kind: ShareKind, e: &OpenError) -> Option<VoiceNotice>`. It returns `None` for `OpenError::Cancelled` and `Some(VoiceNotice::ShareCancelled)` for everything else. Both `publish_share` and `publish_camera` use it, and the doubled `e != Cancelled` check collapses into one `if`.
- `AfkBook` already uses `tokio::time::Instant`, so tests use `start_paused = true` plus `tokio::time::advance`. No clock injection.

- [ ] **Step 1: Write the tests:**
  - `an_op_54_during_an_in_flight_read_reads_again_after_the_first_publishes`: the first read is parked on a oneshot. A second `read_afk(force = true)` returns without a second request. Releasing the first gives exactly 2 requests, with the snapshots published in order.
  - `a_failed_read_with_again_reads_after_the_back_off_once`: request #2 comes at +`AFK_RETRY` of virtual time, and a second want-again meanwhile adds no extra read.
  - `load_pins_reads_the_dialog_generation_when_called_not_when_polled`: call `load_pins`, `close_pins` before polling, then await; `pins` has no key.
  - `a_close_while_the_group_is_still_being_opened_publishes_nothing`: hold `group_of` on a gate, close, release; nothing is published.
  - `a_cancelled_open_says_nothing_other_failures_say_share_cancelled`: a table over `ShareKind::{Screen, Window, Camera}` × every `OpenError` variant.
- [ ] **Step 2: Run** them. The new tests on existing behaviour should PASS. If one fails, it's a real bug: fix it in this task and say so in the report. `open_failure` FAILs until it's extracted.
- [ ] **Step 3: Extract** `open_failure` and make the share.rs test tidy.
- [ ] **Step 4: Run** `npm run cargo -- test -p dilla-client afk pins history::share --locked` and `npm run cargo -- test -p dilla-desktop open_failure --locked`. Expected: PASS.
- [ ] **Step 5: Commit.**

### Task 8: Rust coverage for the browser-only media behaviours

**Context:** Jonas, 2026-12-24: "Remove, Rust peer". Task 9 deletes `packages/media` and the Chromium `e2e/media` suite. First, this task gives the behaviours only that suite checks a Rust test. The consumer and behaviour map is `/home/thim/.cache/dg/winter-followups/media-removal-scout.md`; verify each line before relying on it.

**Files:**
- Test: `clients/desktop/dilla-media/tests/live.rs` (the existing harness: `call-peer` processes through dilla-testhost's in-process SFU; reuse its helpers, add none in parallel)
- Test: `cmd/dilla-mediabot/main_test.go` (only for the mediabot lifecycle checks that are missing)
- Modify: `clients/desktop/BEHAVIOUR-GATES.md`: point each `e2e/media` row at its Rust or Go test, or mark it `dropped: browser-only (<reason>)`

**Interfaces:**
- Produces: the test names below. Task 9 cites them in BEHAVIOUR-GATES.md and deletes the browser rows.
- New tests are `#[ignore = "needs dilla-testhost (Go) and the WASI core"]`, like the existing ones. CI already runs `live` with `--ignored`.

- [ ] **Step 1: Read** `e2e/media/{e2ee-call,harness,cross-sdk,sender-binding,provider-opus,frame-accounting,real-sfu-guards,fail-closed}.spec.ts` and BEHAVIOUR-GATES.md. For each spec test, record in the report its existing Rust or Go equivalent (test name), or "gap". Browser-only tests (audio worklet/CSP, Firefox, worker failure, Firefox options) are dropped; name each one.
- [ ] **Step 2: Write the tests for the gaps:**
  - `three_peers_decode_each_other_and_a_join_and_a_leave_move_everyone_to_the_new_key` (live.rs): A and B in a call, C joins, then all three decode each other under the new epoch's key; B leaves; A and C move to the next key, and B's last key decodes nothing that was sent after it left.
  - `ciphertext_under_another_members_track_identity_is_never_rendered` (live.rs): a peer publishes frames that are valid under its own key but labelled with another member's track identity, and receivers render 0 of them, matching sender-binding.spec.
  - `the_go_peer_and_a_rust_client_decrypt_each_other` (live.rs), if cross-sdk.spec's Go peer is `cmd/dilla-mediabot` or a testhost peer that a Rust test can start. If it can't be started without the browser harness, record it as a gap with the reason, and don't write a stub.
  - Mediabot lifecycle (Go): a provider timeout sends TERM, then KILL, and reaps; the output cap stops the read. Write these only where `main_test.go` doesn't already cover them, and name the existing tests that do.
- [ ] **Step 3: Run** `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- test -p dilla-media --test live --locked -- --ignored <names>`, once its prerequisites are built (see the "Run the media call tests" step in desktop-gpui.yml for what it needs). Run `go test ./cmd/dilla-mediabot/`. Expected: PASS. If a new test fails on current code, that's a real bug: report it, and don't weaken the test.
- [ ] **Step 4: Update** the BEHAVIOUR-GATES.md rows. The behaviour-gates check (`node --test scripts/behaviour-gates.test.mjs`, `node scripts/behaviour-gates.mjs`) must pass.
- [ ] **Step 5: Commit.**

### Task 9: Remove packages/media, the e2e media suite and the wasm core

**Files:** every "Delete" and "Edit" line in `/home/thim/.cache/dg/winter-followups/media-removal-scout.md`. That includes `packages/media/`, `e2e/`, `clients/desktop/dilla-media/browser/`, `core/dilla-core-wasm/`, `call.rs` `desktop_and_web_in_one_call`, the three web steps in desktop-gpui.yml, check-ci-workflow.mjs and its test, ci-areas.mjs and its test, ci-local-plan.mjs, behaviour-gates.mjs and its test, root package.json and package-lock.json, Cargo.toml and Cargo.lock, .gitignore, dependabot.yml, and the docs listed.

**Interfaces:**
- Consumes: Task 8's test names, which the BEHAVIOUR-GATES.md rows cite.
- Keeps: `packages/protocol-vectors` (vitest and typescript), root devDeps `esbuild`, `js-yaml`, `typescript`, `typescript-api` and `playwright`, the Playwright Chromium install step (parity shooter), the Rust "Run the media call tests" step, and the job set and REQUIRED_JOBS.

- [ ] **Step 1: Ruling checks before deleting.** Each of these is decided by evidence, recorded in the report with file:line:
  - **`internal/sfu/testdata/livekit-signal-schema.json` and its ci-areas entry:** keep them if any Go test reads them, or delete them if only `check-protocol-schema.mjs` did.
  - **WASI-core copy to `internal/mlswasi/testdata` and the null sound card step:** delete them only if nothing but the web peer needs them. Check the Rust media step and the Go tests.
  - **`core/dilla-core/tests/vectors_wasm.rs` and the wasm32 lint:** the wasm32 target exists only for dilla-core-wasm, so delete both with the crate. The vectors stay checked natively. Name the native test that covers them.
  - **wasm-pack, binaryen and clang-23 installs:** delete them only if nothing else in the workflow or in ci-local-plan uses them.
- [ ] **Step 2: Delete and edit** per the map. Rewrite source comments of the form "ported from X.ts" or "as packages/media does" as plain descriptions; no path may point at a deleted file. Don't edit historical docs: `docs/spikes`, `docs/superpowers`, `docs/deploy/releases`.
- [ ] **Step 3: Regenerate** package-lock.json with `npm install` (no new versions; `npm ls vite livekit-client` must be empty). Regenerate Cargo.lock with `npm run cargo -- metadata --format-version 1 >/dev/null`, which must only remove packages.
- [ ] **Step 4: Run:**
  - `npm run check:ci`;
  - `npm run test:ci-check`;
  - `node --test scripts/behaviour-gates.test.mjs scripts/ci-areas.test.mjs scripts/ci-local.test.mjs`;
  - `npm test -w @dilla/protocol-vectors`;
  - `npm run cargo -- check --workspace --locked`;
  - `grep -rn "packages/media\|e2e/media\|dilla-core-wasm\|@dilla/media\|@dilla/e2e" --exclude-dir={node_modules,target,.superpowers,.claude} . | grep -v -E '^./docs/(spikes|superpowers|deploy/releases)/'`.

  Expected: all PASS, and the grep prints nothing.
- [ ] **Step 5: Docs.** README (what works, and the packages table), CONTRIBUTING CI areas, docs/dev/testing.md: media coverage is the Rust `dilla-media` live tests. No user-visible change.
- [ ] **Step 6: Commit.**

### Task 10: A member device with no cursor holds the prune floor

**Context:** Jonas, 2026-12-24: "Count cursorless as 0". `MinCursor` (`internal/store/sqlite/queries/messages.sql:121-136` and the Postgres twin) takes the minimum over `device_cursors` rows only, so the sweep (`internal/ds/retention.go:131`, `:149`) can prune past a member device that has never posted a cursor. That device then reads 410 `E_PRUNED` for good (`internal/ds/message.go:295`). This is the root of the Bot release-post failure on main; see `.superpowers/sdd/2026-12-24-winter-followups/bot-release-debug-report.md`.

**Files:**
- Modify: `internal/store/sqlite/queries/messages.sql` and `internal/store/postgres/queries/messages.sql` (`MinCursor`), then regenerate sqlc. Find the project's sqlc command; don't hand-edit `*.sql.go`.
- Modify: `internal/store/{sqlite,postgres}/repo.go` `MinCursor`, only if the signature must change.
- Test: `internal/ds/retention_test.go`. Replace the pinned "a row at zero versus no row" behaviour (`:619-625`, `silentMember`/`laggardMember`).
- Docs: the retention section of the design and deploy docs that describe the floor (grep "MinCursor" and "until every member cursor").

**Rule (exact):** the floor is the minimum over every eligible **current member device** of the group, where a member device with no cursor row counts as `0`.
- **Current member device:** a `group_members` row (or the equivalent) with no removed epoch.
- **Eligibility, cursor rows:** unchanged. The device isn't revoked, the user isn't disabled, and `c.updated >= activeSince`.
- **Eligibility, no cursor row:** the same, except that the horizon is measured from when the device became a member (its membership or added timestamp; use the column the schema has, and name it in the report). So a member added more than 90 days ago that has never read stops holding the floor, like an abandoned cursor.
- **Holding the floor:** a cursor row whose device or user row is missing still holds it (the existing LEFT JOIN rule).

**Interfaces:** `MinCursor(ctx, groupID, activeSince) (uint64, error)` keeps its signature unless the horizon needs another argument; if it changes, update every caller.

- [ ] **Step 1: Write the failing tests** in retention_test.go:
  - `a_member_device_with_no_cursor_holds_the_floor_at_zero`: two members, one cursor at 50, one member with no row; the sweep prunes nothing.
  - `a_cursorless_member_added_past_the_horizon_does_not_hold_the_floor`: the membership's added time is more than 90 days before now; the floor is the other cursor.
  - `a_removed_member_without_a_cursor_does_not_hold_the_floor`: removed epoch set; the floor is the other cursor.
  - `a_revoked_cursorless_device_does_not_hold_the_floor`.
  - Run them on SQLite and Postgres, the way the existing retention tests do.
- [ ] **Step 2: Run** them and expect the first test to FAIL. Then implement in both dialects and regenerate.
- [ ] **Step 3: Run** `go test ./internal/ds/ ./internal/store/...` on both dialects, using the repo's Postgres test setup (see server.yml's go-postgres job), plus `go vet`. Expected: PASS.
- [ ] **Step 4: Docs.** Note the change in the server release notes draft if the repo keeps one for the next release; otherwise mention it in the report. Commit.

### Task 11: A Bot stuck on E_PRUNED asks to be re-added

**Context:** Jonas, 2026-12-24: "Ask to be re-added". Today a text-group sync that gets `E_PRUNED` fails the group forever (`internal/bot/service/membership_reconcile.go:516-519`). The only `E_PRUNED` handling is in the music call join (`cmd/dillabot/music_call_join.go:523`). Task 10 makes this rare, but a long outage past the 90-day horizon can still cause it.

**Files:** `internal/bot/service/membership_reconcile.go` and its tests. Touch `cmd/dillabot/*` only where the re-add request is wired.

**Behaviour:**
- When a Bot channel's text-group sync gets `E_PRUNED`, the Bot forgets its local MLS state for that group. Reuse the existing forget path (`forgetNonBotChannelGroups` or the helper it calls), and don't write a new one.
- The channel is then reported through the existing `needsReAdd` and `channels.Membership(left, needsReAdd)` path, so it gets re-added exactly as when no Welcome arrives. Read where `needsReAdd` leads and confirm that this ends in a fresh Welcome. If it ends only in a log line, report it as NEEDS_CONTEXT, and don't invent a server call.
- The Bot does this once per pruned episode, with no loop: a group that keeps returning `E_PRUNED` after re-adding is logged once by error class.
- Log class only. New log lines carry no id, name or content.

- [ ] **Step 1: Write the failing tests:**
  - `a_pruned_bot_channel_group_is_forgotten_and_reported_for_re_add`
  - `a_pruned_group_does_not_stop_the_other_groups` (keep it if the debugger's fix round already added an equivalent; cite it)
  - `a_group_that_stays_pruned_is_reported_once`
- [ ] **Step 2: Implement.** Run `go test ./internal/bot/... ./cmd/dillabot/...` and `go vet`. Expected: PASS.
- [ ] **Step 3: Commit.**

### Task 12: The target cap sweeps cargo's per-package build layout

**Context:** found 2026-12-24. `npm run target:cap` reported "swept 0 files, capped 0 files" with `target/` at 189 GB. Since the Rust 1.100 upgrade (PR #284), cargo writes each workspace unit to `target/<profile>/build/<package>/<hash>/{fingerprint,out}` (for example `build/dilla-desktop/<hash>/out/voice-<hash>`, a 2.3 GB test binary), and `target/debug/build` held 144 GB of it: `dilla-desktop` 79 GB in 240 unit directories, `dilla-client` 27 GB in 178. `sweepTarget` and `capTarget` (`scripts/ci-local-fs.mjs:319-445`) only look in `deps/` and `examples/`, so nothing was superseded and nothing was capped.

**Files:**
- Modify: `scripts/ci-local-fs.mjs` (`supersededDeps`, `sweepTarget`, `capTarget`, and the helpers they share)
- Test: `scripts/ci-local-fs.test.mjs`
- Docs: `docs/dev/testing.md:63-75`, `docs/dev/ci-local.md:119-120`, `CONTRIBUTING.md:43`

**Behaviour:**
- The sweep's policy does not change; it gains the new layout. A unit directory `build/<package>/<hash>/` is superseded under the same rule `supersededDeps` applies to a hashed file in `deps/`: same stem, a newer sibling, not pinned (`stemPinned`, `bigBuildCrates`). The unit's stem is read from the unit directory itself (its `fingerprint/` names or its `out/` artifact), not guessed from the package name alone, because one package has many units (lib, each bin, each integration test).
- A superseded unit directory is removed whole. Third-party packages follow the same rule as their `deps/` files do today.
- The cap's fallback (oldest first, until under `DILLA_TARGET_CAP_GB`) counts and removes unit directories too, whole, never a pinned stem.
- Both layouts are handled in one pass through one shared rule: no second copy of the superseded logic for the new layout.
- Unchanged: skipped while cargo is busy, skipped when `target/debug` is a symlink, hard links counted once, the one-line report (it now counts unit directories as well as files; say so in the line).

**Interfaces:** `sweepTarget({ root, busy, fs })`, `capTarget({ root, capBytes, busy, fs })` and `runTargetCap(root, env, busy)` keep their signatures and result fields; a new count field may be added.

- [ ] **Step 1: Read** how `supersededDeps`, `HASHED`, `stemPinned` and `bigBuildCrates` decide today and how `ci-local-fs.test.mjs` fakes the file system. Inspect the real layout under `target/debug/build/dilla-desktop/` (read only) and record in the report which file names carry the unit's stem.
- [ ] **Step 2: Write the failing tests** on the fake file system:
  - `a_superseded_unit_directory_is_swept_and_the_newest_stays`
  - `units_of_one_package_with_different_stems_do_not_supersede_each_other` (a lib unit and a test unit of the same package both stay)
  - `a_pinned_stem_keeps_its_unit_directories`
  - `the_cap_removes_the_oldest_unit_directories_first_until_under_the_cap`
  - `the_old_deps_layout_is_still_swept` (keep or cite the existing test)
  - `a_busy_cargo_skips_the_new_layout_too`
- [ ] **Step 3: Implement.** Run `node --test scripts/ci-local-fs.test.mjs scripts/ci-local.test.mjs`. Expected: PASS.
- [ ] **Step 4: Prove it on the real tree**, only when no cargo is running (`pgrep cargo` prints nothing; if it does, skip this step and say so): run `npm run target:cap`, and record the before and after line. It must sweep more than 0.
- [ ] **Step 5: Docs** (the three places above describe the layout the sweep covers). Commit.

### Task 13: Starting a first camera or share no longer rebuilds everyone's incoming video

**Context:** found 2026-12-24 while debugging a 1-in-6 failure of the three-peer live test (`clients/desktop/dilla-media/tests/live.rs:488`). The root cause and the evidence are in the debug report kept in the plan's SDD workspace (`late-joiner-camera-debug-report.md`): when a participant publishes their first video, the vendored LiveKit SDK's `munge_x_google_start_bitrate` (`core/vendor/livekit/src/rtc_engine/peer_transport.rs:404-502`, called around `:579-611`) rewrites the fmtp of every video m-section of the single PeerConnection, receive-only ones included. libwebrtc then recreates every video receive stream, and a packet in flight during the recreation leaves a stream without its sink for good: frames decode and are dropped ("VideoReceiveStreamInterface not connected to a VideoSink"). For a person in a call, every watched video freezes for about half a second whenever anyone starts a first camera or share, and now and then one stays frozen until it is subscribed again.

**Files:**
- Modify: `core/vendor/livekit/src/rtc_engine/peer_transport.rs` (marked `DILLA PATCH`), `core/vendor/README.md` (the livekit heading: the change, its reason, the test that pins it, when to remove it)
- Modify: `clients/desktop/dilla-media/src/room.rs` (a read-out of inbound video statistics next to `Call::sent_video`, about `:2205`), `clients/desktop/dilla-media/examples/call-peer.rs` (a `received` command)
- Test: `clients/desktop/dilla-media/tests/live.rs`, `clients/desktop/dilla-media/tests/support/live.rs`, and a unit test of the SDP function beside it in the vendored file or in `clients/desktop/dilla-media/tests/` (follow how `core/vendor/README.md` says vendored patches are pinned, and `tests/vendored_patches.rs` if it lists them)
- Docs: `docs/user/voice.md` only if it describes the freeze as a known limit

**Behaviour:**
- The start-bitrate hint is written only into `m=video` sections that send. A section with `a=recvonly` or `a=inactive` is copied through byte for byte, and so is every non-video section.
- The hint keeps working for the published video: the sending section carries it exactly as today.
- With two PeerConnections the offer has no receive-only section, so nothing changes there.

**Interfaces:**
- Produces: `Call::received_video(...)` (name it to match `Call::sent_video`), giving at least the PLI count of one remote participant's inbound video; `call-peer` command `received`.

- [ ] **Step 1: Write the failing tests:**
  - A unit test of the SDP rewrite, `the_start_bitrate_hint_leaves_receive_only_video_sections_untouched`: an SDP with one sending and two receive-only video sections and an audio section; only the sending section changes, the rest is byte-identical.
  - `the_hint_is_still_written_into_the_sending_video_section`.
  - A live test, `starting_a_camera_does_not_rebuild_the_videos_being_watched`: Alice shares her camera; Bob shows frames of it; Bob shares his camera; Bob shows 30 more frames of Alice's; Bob's inbound video stream for Alice has a PLI count of 0. Unpatched it is at least 1.
- [ ] **Step 2: Run** them. Expected: the first and third FAIL.
- [ ] **Step 3: Implement** the per-section rewrite; add the read-out and the `received` command.
- [ ] **Step 4: Run** `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- test -p dilla-media --test live --locked -- --ignored --exact starting_a_camera_does_not_rebuild_the_videos_being_watched three_peers_decode_each_other_and_a_join_and_a_leave_move_everyone_to_the_new_key`, the vendored-patch guard test, and the CI step's first media command once. Expected: PASS. Loop the three-peer test ten times, one run at a time, and record the result.
- [ ] **Step 5: README entry, then commit.**

### Task 14: The Bot's passes survive one group's trouble

**Context:** the re-review of Task 11's Bot fix round (kept in the plan's SDD workspace as `task-11-bot-r1-review.md`: I-1, I-2, O-1), the final review of PR #310 (`pr310-final-review.md`: M-2, M-3, M-5, M-6) and Task 11's first review (`task-11-review.md`: M2). One theme: a pass, a poll or an installation must not stop because one group, one Welcome or one attempt is in trouble, and a failure that concerns the whole server must still end the pass at once.

**Files:**
- Modify: `internal/bot/service/membership_reconcile.go`, `internal/bot/service/text_resync.go`, `internal/bot/native/groups.go` (only to share `decodeExternalJoin`)
- Modify: `cmd/dillabot/membership_pass.go`, `cmd/dillabot/gateway_runtime.go`, `cmd/dillabot/event_loop.go`, and the readiness path they feed (`cmd/dillabot/main.go` around the call at `:926`)
- Test: the `_test.go` files beside them

**Behaviour:**
1. **One try per pass, fairly.** Only a resync try that reached the server (made a post) counts as the pass's one try. A try that fails before any post (a read that fails, a helper that refuses to stage) gets a short back-off of its own, kept in memory, and the scan moves on to the next pruned group.
2. **Readiness.** The installation's main pass goes on past a group that failed alone, as the text poller does: the installation comes up and its music stays open while one group waits or retries. The failure is still reported, with its class.
3. **A refused Welcome.** A Welcome the helper refuses for a reason that will not change is acknowledged (the Welcome cursor moves past it), logged once by class, and its channel is reported for a re-add; the rest of the pass runs. A transient helper failure still ends the pass. A resync in flight yields to a Welcome only once the helper has accepted that Welcome.
4. **What is isolated and what ends the pass.** In the sync loop a refusal about this group (the server answered 4xx other than 429) is isolated. A failure of the server or the transport (5xx, a timeout, a connection error), a deferral, a 429 or a cancelled context ends the pass at that group.
5. **The poller sees the difference.** A pass that completed with isolated group failures lets the poll go on to the subscribe and the journal drain. A pass that ended early stops the poll, and that poll leaves the events-failure run as it was. A poll that was skipped because the helper is not current or usable (`gateway_runtime.go:470-472`) says nothing about the journal either.
6. **Every isolated failure is reported.** The pass error carries the failure class of every isolated group, each class once.
7. **`More` is honoured.** When a pass reports `More`, another pass is requested. A group waiting on a back-off has a pass scheduled at the back-off's end, so its retry does not wait for an unrelated event.
8. **No endless retry.** A definitive refusal that is in neither the final list nor the transient list becomes final after three answered attempts: the group is forgotten and its channel reported for a re-add.
9. **Tidying.** `decodeExternalJoin` has one implementation, used by the native layer, the text resync and the music join. The `RateLimitError` operand in the sync-loop guard goes if `IsDeferred` covers it and a test shows so.

- [ ] **Step 1: Write the failing tests** (Go, table-driven where it fits):
  - `TestAGroupWhoseTryFailsBeforeAPostDoesNotStarveTheNextPrunedGroup`
  - `TestAWaitingGroupDoesNotFailTheInstallationsReadiness`
  - `TestARefusedWelcomeIsAcknowledgedAndItsChannelReportedForReAdd`
  - `TestARefusedWelcomeDoesNotStopTheRestOfThePass`
  - `TestAResyncYieldsToAWelcomeOnlyOnceTheHelperAcceptedIt`
  - `TestAServerWideFailureEndsThePassAtTheFirstGroup` (503, timeout, connection error), beside the existing deferral, 429 and cancel test
  - `TestAPassThatEndedEarlyStopsThePollAndLeavesTheEventsRun`
  - `TestASkippedPollSaysNothingAboutTheJournal`
  - `TestEveryIsolatedGroupFailureClassIsReportedOnce`
  - `TestMoreRequestsAnotherPass` and `TestABackOffsEndSchedulesAPass`
  - `TestAnUnknownDefinitiveRefusalBecomesFinalAfterThreeAnswers`
- [ ] **Step 2: Implement.** Keep one place that decides "isolated or pass-ending" for an error, used by the sync loop, the readiness path and the poller.
- [ ] **Step 3: Run** `go test ./internal/bot/... ./cmd/dillabot/... -count=1`, `go vet`, `gofmt -l` and `golangci-lint run ./internal/bot/... ./cmd/dillabot/...`. Then rebuild the Bot and the test host and run `clients/desktop/dilla-client/tests/releases.rs` (it includes `a_pruned_bot_resyncs_its_leaf_and_posts_again`). Expected: PASS.
- [ ] **Step 4: Commit**, one commit per numbered behaviour where they separate cleanly.

### Task 15: The protocol and the user guide say what the retention floor and the Bot's resync now do

**Context:** Tasks 10 and 11 changed behaviour the protocol documents describe, and their reviews left the documents and a few small points open (kept in the plan's SDD workspace: `task-10-r12-review.md` Minors 3 to 7, `task-11-review.md`, `task-11-s1-report.md` concern 2, `task-11-bot-report.md` concern 8).

**Files:**
- Modify: `protocol/07-versioning.md`, `protocol/10-community-bot.md`, `protocol/02-delivery-service.md` (only where it still states an earlier rule)
- Modify: the user guide page that describes the Bot in a channel and the Devices list (`docs/user/`; find the pages)
- Modify: `internal/ds/retention.go` and its test, `internal/gateway/` (the daily `last_seen` write) and its test, and the three comments the review names
- Not in this task: anything in `internal/bot/**` or `cmd/dillabot/**` (Task 14 is there)

**Behaviour and text:**
- `protocol/07-versioning.md` gets the rows its own change process asks for: the retention floor of `protocol/02` § Retention (a current member holds it while seen or acknowledging inside the window, at 0 with no cursor), and the Bot-channel rules of `protocol/10` (a Bot's own-leaf resync of a text group needs its leaf and a Bot channel it participates in; a heal cannot join a Bot to a text group; a Bot registers a text group only for its Bot channel). No wire version changes; say so in the rows as that document expects.
- `protocol/10-community-bot.md` § Bot channels states those three server rules and that a Bot whose text-group history was pruned rejoins by resyncing its own leaf, and otherwise is reported for a re-add.
- The user guide says, in one or two plain sentences where the Bot in a channel is described: if the Bot falls behind in a channel it catches up by itself, and when it cannot, the Bot page shows "Add the Bot again".
- The inactivity removal agrees with the floor by construction: a member that is stale and offline is still skipped when its cursor in that group moved inside the window (the review's check 5 gives the exact place).
- The daily `last_seen` write cannot hold up a connection's read loop: it has a deadline, and whether or not it lands the next try is a day later (review Minors 3 and 4).
- The three comments that still state round 1's rule are corrected (review Minor 6), and the two unpinned directions get their conformance cases (Minors 1 and 2) if they are one case each.

- [ ] **Step 1: Write the failing tests:** `a_stale_offline_member_with_a_fresh_cursor_is_not_proposed_out` (ds), `the_daily_last_seen_write_has_a_deadline_and_is_tried_again_a_day_later` (gateway, fake clock), and the conformance cases for Minors 1 and 2.
- [ ] **Step 2: Implement** the two small code changes.
- [ ] **Step 3: Write the documents.** Run `npm run check:docs` and `npm run check:private-refs`.
- [ ] **Step 4: Run** `go test ./internal/ds/ ./internal/store/... ./internal/gateway/... -count=1`, the store tests on Postgres, `golangci-lint`. Expected: PASS. Commit: code and documents apart.

## Order and models

- **Order:** T1, T2 and T6 touch disjoint files, so they can run in parallel. T3 runs alone (opus). T4, then T5, because both touch `check-log-privacy.mjs`. T7 runs after T1 and T4, because it touches the messages.rs and session.rs areas. T8, then T9 (added 2026-12-24 for Jonas's "Remove, Rust peer"): T9 deletes what T8 replaces. T10 and T11 (added 2026-12-24 for Jonas's "Count cursorless as 0" and "Ask to be re-added"): T10 runs at once, because it touches the store and ds; T11 runs after the Bot cursor fix round, in the same files. T12 (added 2026-12-24, found while pruning) touches only the ci-local file-system scripts and runs at once. T13 (added 2026-12-24, from a flake that was a product bug) touches the vendored LiveKit SDK and dilla-media. T14 (added 2026-12-24, from the reviews of T11 and PR #310) follows the merge of main, in the Bot's service and daemon. T15 (documents and the last review points of T10 and T11) touches the protocol documents, the delivery service's retention and the gateway.
- **Models:** sonnet for T1, T2, T4, T5, T6, T7, T9; opus for T3, T8 (E2EE test design), T10 and T11 (retention and MLS group state) and the final reviews.
