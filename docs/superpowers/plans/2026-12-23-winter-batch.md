# Winter Batch Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One batch PR (`fix/winter-batch`) that brings npm dependencies current, removes forbidden data from desktop logs, fixes the Windows dangling C++ exception message, closes four reliability gaps, and fixes three visible UI defects. It ships with #301 in the next desktop alpha.

**Architecture:** Independent tasks in one lane, in order. Each task is self-contained in its own files. Tasks 2 and 3 share the error-code helpers that Task 2 produces.

**Tech Stack:** Rust (GPUI desktop: `clients/desktop/*`, core: `core/*`, vendored C++ glue in `core/vendor/webrtc-sys`), Go (dillad, read only here), Node scripts (`scripts/*.mjs`, `node --test`), npm workspaces.

**Spec:** No design doc. The requirements are Jonas's choices of 2026-12-23 (memory `dilla-winter-batch.md`) plus the four scout reports, which hold the file:line evidence each task cites:
- `/home/thim/.cache/dg/winter-batch/scout-deps.md`
- `/home/thim/.cache/dg/winter-batch/scout-privacy-crash.md`
- `/home/thim/.cache/dg/winter-batch/scout-reliability.md`
- `/home/thim/.cache/dg/winter-batch/scout-ui.md`

Implementers read the section of the scout report named in their task. Line numbers there are from main `adc4dd837`.

## Global Constraints

- **Logging:** logs never contain E2EE content, keys, ids, device names, paths, URLs, titles, app names, heights, fps, or who watches or speaks. Log an `E_*` code or a kind instead.
- **Builds:** `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- <args> --locked`.
- **Tests:** run only the targeted tests named in the task. No full suites locally; CI tests.
- **Disk:** after builds run `npm run target:cap` and `bash /home/thim/.cache/dg/prune-dg.sh`. /tmp is capped at 4 GB; scratch goes in `/home/thim/.cache/dg`.
- **Git:**
  - Commit as `git add <paths>` then `git commit -s --only <paths> -F /home/thim/.cache/dg/<msg-file>`.
  - Never `add -A`, stash, amend, rebase, force-push or `--no-verify`. No chained git commands.
  - The commit message ends with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- **Strings:** new user-facing copy goes in `clients/desktop/dilla-desktop/src/strings.rs` via `t("key")`. Copy style is plain, short sentences, no exclamation marks.
- **Vendored code:** every change under `core/vendor/**` is marked `DILLA PATCH` and listed in `core/vendor/README.md`.
- **Unchanged:**
  - `@types/node` stays on `^24`, because `.nvmrc` is 24 and engines say `>=24`.
  - The Go pins stay: `livekit/server-sdk-go` (B13 comment in go.mod) and the `pion/webrtc` replace.
- **Workers:** implementers never dispatch subagents.

## Review Focus

1. **A log line that still passes a raw error** after Task 2, for example via a helper that returns `e.to_string()`. The Task 3 check must fail on it, so Task 3's test includes a case `log::warn!("x: {}", e.to_string())`.
2. **A Windows error message that is still garbled** because a throw site was missed. Task 4's guard test scans every file under `core/vendor/webrtc-sys/src` and `include`, not a list of files.
3. **Two refusals in a row** during an in-flight AFK read must cause exactly one extra read, not a loop. Task 5 asserts that `take_again` is false after it has been taken once.
4. **Retry storms:** a soundboard list that always fails must back off, not spin. Task 6 asserts at most the bounded number of tries (3) per reconcile.
5. **A cancelled share picker** must show no toast at all, while a real refusal still shows one. Task 8 tests both.

---

### Task 1: npm dependencies current; Dependabot can't propose a Node type mismatch

**Scout:** `scout-deps.md` "Goal 2" and "Suggested bump PR contents".

**Files:**
- Modify: `package.json` (root: `playwright` 1.66.1, `typescript` 7.1.2, `overrides.typescript` 7.1.2)
- Modify: `e2e/package.json` (`@playwright/test` 1.66.1)
- Modify: `experiments/gpui-pixel-proof/package.json` (`playwright` 1.66.1, and the "(1.64.1)" text in its description) plus its lockfile
- Modify: `packages/media/package.json` (`livekit-client` 2.26.3 exact, `typescript` `^7.1.2`)
- Modify: `packages/protocol-vectors/package.json` (`typescript` `^7.1.2`)
- Modify: `package-lock.json`, regenerated with `npm install --package-lock-only` (and in `experiments/gpui-pixel-proof`)
- Modify: `.github/dependabot.yml`: in both npm entries, ignore `@types/node` for `version-update:semver-major`, with a comment: "follows .nvmrc (Node 24); raise both together"

- [ ] **Step 1:** Make the version edits above. `@types/node` stays `^24`.
- [ ] **Step 2:** Regenerate both lockfiles. Run `npm ci`, then `npm run typecheck -w packages/media`. Expected: exit 0.
  - If TS 7 reports type errors in `packages/media`, fix the code; do not pin back.
  - If the TS 7 compiler is unusable for a config option, record it in the report and fix the tsconfig.
- [ ] **Step 3:** Run `npm test -w packages/media` and `node --test packages/protocol-vectors` if it has tests (see its package.json scripts). Expected: pass.
- [ ] **Step 4:** Commit: "deps: Playwright 1.66.1, livekit-client 2.26.3, TypeScript 7.1.2; @types/node follows .nvmrc".

### Task 2: Desktop logs carry codes, not error text

**Scout:** `scout-privacy-crash.md` §1.0–1.2 (HIGH and MEDIUM, plus LOW `app.rs:1211`).

**Files:**
- Modify: `clients/desktop/dilla-media/src/lib.rs`: `impl MediaError { pub fn code(&self) -> &'static str }`. It moves the body of `session.rs`'s `media_code`, with the same codes.
- Modify: `clients/desktop/dilla-media/src/room.rs`: `fn room_kind(e: &RoomError) -> String`. It returns `"engine"|"room"|"rtc"|"already-published"|"already-closed"|"request <reason:?>"|"other"`.
  - Use it at `:930, 1593, 2315, 2454, 2562, 2654, 2674`.
  - `:801` becomes the size-free line in the scout §1.2 H2.
  - `:1523` uses `e.code()`.
- Modify: `clients/desktop/dilla-media/src/app_audio/{mod.rs,linux.rs,windows.rs,macos.rs}`: `impl AppAudioError { pub fn kind(&self) -> &'static str }` (`"unsupported"|"server"|"gone"|"invalid"`, one per variant). Use it in every log line that prints the error.
- Modify: `clients/desktop/dilla-client/src/error.rs` (or wherever `ClientError` lives): `impl ClientError { pub fn code(&self) -> &str }`. It moves `session.rs`'s `refusal_code` body. Use it at `features/voice.rs:696, 754` and `features/trust.rs:618`.
- Modify: `clients/desktop/dilla-desktop/src/screens/voice/session.rs`:
  - the 10 lines in the scout's §1.1 table, exactly as given;
  - delete `media_code` and `refusal_code`, and call the methods instead.
- Modify: the MEDIUM device-error lines listed in scout §1.2 (capture.rs, playout.rs, devices.rs, mic_test.rs, sounds.rs, voice_settings/devices.rs, voice/mod.rs:1835, share_picker/apps.rs:113): use `e.code()` / `e.kind()`, or `{:?}` of `io::Error::kind()`.
- Modify: `clients/desktop/dilla-desktop/src/app.rs:1211`: drop `{e}`.
- Modify: `clients/desktop/dilla-desktop/src/logging.rs:33`: `DEFAULT_FILTER = "warn,dilla=info,libwebrtc=error,livekit=off,livekit_api=off,pulseaudio=off"`.

- [ ] **Step 1: Write the failing tests.**
  - In `logging.rs` tests: `default_filter_silences_livekit`. It asserts that `DEFAULT_FILTER` contains `livekit=off` and `livekit_api=off`, and that a `livekit` warn record is not enabled under the parsed filter. Follow `default_filter_keeps_libwebrtc_to_errors`.
  - In dilla-media `lib.rs` tests: `every_media_error_has_a_code`. It asserts each variant's `code()` starts with `E_`, and `MediaError::Room("secret track name".into()).code() == "E_ROOM"`.
- [ ] **Step 2:** Run both tests. Expected: they FAIL to compile or assert.
- [ ] **Step 3:** Make all the edits above.
- [ ] **Step 4:** Run `npm run cargo -- test -p dilla-media --lib` and `npm run cargo -- test -p dilla-desktop --lib logging`, then `npm run cargo -- clippy -p dilla-media -p dilla-client -p dilla-desktop --all-targets -- -D warnings`. Expected: pass and clean.
- [ ] **Step 5:** Commit: "Desktop logs name error codes, never error text; LiveKit's own log lines are off".

### Task 3: CI check that fails on raw errors in log lines

**Scout:** `scout-privacy-crash.md` §1.3–1.4.

**Interfaces:** consumes the helper names from Task 2: `.code()`, `.kind()`, `room_kind(`, `open_kind(`.

**Files:**
- Create: `scripts/check-log-privacy.mjs`, which exports `findLeaks(source: string, file: string) -> Array<{file, line, reason}>` and has a CLI that walks `clients/desktop/**/src/**/*.rs`.
  - Skip `tests/`, `vendor/`, `target/`, and everything after a `#[cfg(test)]` module start.
  - Exit 1 on any leak not in the allowlist.
- Create: `scripts/check-log-privacy.allow`, with one `path:needle # reason` per line. Start empty or with the reviewed exceptions, each with a reason.
- Create: `scripts/check-log-privacy.test.mjs`.
- Modify: `package.json` scripts: `"check:log-privacy": "node scripts/check-log-privacy.mjs"`, and add it wherever `check:ui-copy` is run in CI. Find that with `grep -rn "check:ui-copy" .github package.json`, and put it in the same step.

What counts as a leak, inside a `log::`/`tracing::` `warn|error|info|debug|trace!(…)` call, including across several lines:
- a named error interpolation: `{e}`, `{err}`, `{error}`, `{why}`, or the same with `:?` or `:#`;
- a positional `{}`/`{:?}` whose argument is a bare `e|err|error|why`, or `<that>.to_string()`;
- `{w}x{h}`, or arguments containing `width`, `height`, `fps`, `.name()`, `title`.

These arguments are allowed: anything through `.code()`, `.kind()`, `room_kind(`, `open_kind(`, or `api_code(`.

- [ ] **Step 1: Write the tests.** Each one calls `findLeaks` on an inline snippet:
  - `flags a bare {e}`: `log::warn!("x: {e}")` gives 1 leak.
  - `flags a positional to_string`: `log::warn!("x: {}", e.to_string())` gives 1 leak.
  - `flags a size`: `log::info!("a {w}x{h} frame")` gives 1 leak.
  - `flags across lines`: a `warn!(` call spanning 3 lines with `{err:?}` gives 1 leak.
  - `allows a code`: `log::warn!("x ({})", e.code())` gives 0 leaks.
  - `ignores test modules`: a leak after `#[cfg(test)]\nmod tests {` gives 0 leaks.
- [ ] **Step 2:** Run `node --test scripts/check-log-privacy.test.mjs`. Expected: FAIL (module missing).
- [ ] **Step 3:** Implement it.
- [ ] **Step 4:** Run the test (PASS), then `npm run check:log-privacy` on the tree (exit 0).
  - If anything Task 2 missed is flagged, fix it in the source, or allowlist it with a reason only if it can't leak, for example an integer.
- [ ] **Step 5:** Commit: "CI: a log line that prints raw error text, a size or a name fails the build".

### Task 4: Windows: the C++ error text stays alive until Rust reads it

**Scout:** `scout-privacy-crash.md` Part 2, fix option **A**.

**Model:** opus.

**Files:**
- Modify: `core/vendor/webrtc-sys/include/livekit/rtc_error.h`: add `OwnedError` and `[[noreturn]] inline void throw_error(std::string)`, as in scout §2.5A, with the comment given there.
- Modify: all 18 `throw std::runtime_error(` sites under `core/vendor/webrtc-sys/src`, replaced with `throw_error(`. Re-grep rather than trusting the list.
- Modify: `core/vendor/README.md`: a DILLA PATCH entry saying why.
- Modify: `clients/desktop/dilla-media/tests/hook_enforced.rs:60-69`: remove the Windows skip, so the `E_DILLA_NO_FRAME_HOOK` assertion runs on every OS.
- Modify: `clients/desktop/dilla-desktop/tests/vendored_patches.rs`: test `webrtc_sys_throws_only_owned_errors`. It walks every file under `core/vendor/webrtc-sys/src` and `core/vendor/webrtc-sys/include` and asserts that none contains `throw std::runtime_error(`.
- Modify: `.github/workflows/desktop-gpui.yml`: `RUST_BACKTRACE: 1` on the Windows `cargo test` step's env.

- [ ] **Step 1:** Add the guard test. Run `npm run cargo -- test -p dilla-desktop --test vendored_patches webrtc_sys_throws_only_owned_errors`. Expected: FAIL, listing the sites.
- [ ] **Step 2:** Add the header and replace the throws.
- [ ] **Step 3:** Run the guard test (PASS), then `npm run cargo -- test -p dilla-media --test hook_enforced` on Linux (PASS). Windows is proven in CI: `hook_enforced` must pass on `gpui-win-x64` with the skip removed.
- [ ] **Step 4:** Commit: "Windows: libwebrtc error text is owned by the exception, not freed before it is read".

### Task 5: AFK: a refresh during a read is read again

**Scout:** `scout-reliability.md` §2, and §1's residual Ready kick.

**Files:**
- Modify: `clients/desktop/dilla-client/src/features/ring.rs`:
  - `AfkBook` gets `again: HashSet<CommunityId>`, with `pub(crate) fn want_again(&mut self, c: CommunityId)` and `pub(crate) fn take_again(&mut self, c: CommunityId) -> bool`;
  - `read_afk` takes `force: bool`. When `begin` refuses and `force` is set, it calls `want_again`;
  - the spawned task, after `land`, calls `take_again`. On true it reads again at once; after `fail`, it reads again after `AFK_RETRY`.
- Modify: `clients/desktop/dilla-client/src/client.rs`:
  - the op 54 path (`:445-453`) calls `read_afk(.., true)`; every other caller passes `false`;
  - the Ready arm (after `:3174`) calls `read_afk(.., false)` for each community in `afk_stale`.

- [ ] **Step 1:** Write the tests in `ring.rs` `afk_tests`:
  - `an_op_54_during_a_read_reads_again_after_it_lands`: `begin(c)` is `Some`; `want_again(c)`; `land(..)`; `take_again(c)` is true; `take_again(c)` is false the second time; `begin(c)` is `Some` again.
  - `two_op_54s_during_one_read_read_again_once`: `want_again` twice, then `take_again` is true once and false after.
  - In `client/tests.rs`: `a_ready_reads_every_held_afk_list_again`. Use the existing fake-socket pattern near `:1836`, with two held communities: after Ready there are exactly 2 GetAfk calls.
- [ ] **Step 2:** Run them. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `npm run cargo -- test -p dilla-client afk`. Expected: PASS.
- [ ] **Step 5:** Commit: "AFK: a timeout change during a read is read again; a reconnect reads every held AFK list".

### Task 6: Soundboard: a failed list read is retried until the catalog is complete

**Scout:** `scout-reliability.md` §3.

**Files:**
- Modify: `clients/desktop/dilla-client/src/features/soundboard/mod.rs`:
  - `refresh_list` returns `bool`: true only if all three lists were read and ingested. Failures log at `warn` with a code (Task 2 helpers);
  - `reconcile`, on false, retries up to 3 tries per reconcile, with the same backoff as `next_join_retry` (`:1306-1316`);
  - after 3 tries it removes `reconciled[community]`, so the next ready or op 54 tries again.
- Modify: the callers in `avatars/runtime.rs` and `emoji/runtime.rs` that call `refresh_list`. They ignore the bool explicitly (`let _ =`), with no behaviour change.
- Modify: `clients/desktop/dilla-client/tests/soundboard.rs:97-106`: the test waits for `catalogs[c].complete` before it adds.

- [ ] **Step 1:** Write the tests in `features/soundboard/tests.rs`:
  - `a_failed_icon_list_read_is_retried_until_the_catalog_completes`: `list_icons` fails once. The first `refresh_list` returns false, the catalog becomes complete after the retry, and the fake counts `list_icons` calls == 2.
  - `a_list_that_always_fails_stops_after_three_tries`: `list_icons` always errors. The count is 3 and `reconciled` no longer holds the community.
- [ ] **Step 2:** Run them. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `npm run cargo -- test -p dilla-client soundboard`. Expected: PASS.
- [ ] **Step 5:** Commit: "Soundboard: a list read that fails is retried, so the catalog completes".

### Task 7: History share: a request parked after its claim replays without claiming again

**Scout:** `scout-reliability.md` §4.

**Model:** opus (history-share E2EE path).

**Files:**
- Modify: `clients/desktop/dilla-client/src/features/history/share.rs`:
  - `Sharer` gets `claimed: Mutex<HashMap<[u8; 16], u64>>` (request id to claim expiry, in seconds);
  - it is set after a successful claim, and removed in `answer` for every outcome except `RemovalsUnread`;
  - `fn live_claim(&self, request: [u8; 16], now: u64) -> Option<u64>` returns `Some` only when expiry > `now + STORE_WAIT_FLOOR`;
  - `share` uses `live_claim` before POSTing a claim.
  - A foreign-claim 409 is handled as it is today.

- [ ] **Step 1:** Write the tests next to `a_parked_request_reads_the_policy_again`:
  - `a_request_parked_after_its_claim_replays_without_claiming_again`: the first run's `still_readable` gives RemovalsUnread; `on_released` with the group readable gives claim POST count == 1, the request is shared, and `claimed` is empty.
  - `a_claim_near_its_expiry_is_claimed_again`: the expiry is within `STORE_WAIT_FLOOR`, so the replay claims again (count == 2).
- [ ] **Step 2:** Run them. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `npm run cargo -- test -p dilla-client history`. Expected: PASS.
- [ ] **Step 5:** Commit: "History share: a parked request keeps its own claim and is shared on release".

### Task 8: Voice and Bot notices say what happened

**Scout:** `scout-ui.md` §4 and `scout-reliability.md` §8.

**Files:**
- Modify: `clients/desktop/dilla-client/src/state/voice.rs:77`: add a `VoiceNotice::ShareSlotsFull` variant after `ShareCancelled`.
- Modify: `clients/desktop/dilla-desktop/src/screens/voice/session.rs`:
  - add `fn refused_notice(code: &str) -> VoiceNotice`, which returns `ShareSlotsFull` for `"E_CALL_SHARERS_FULL"` and `ShareCancelled` for anything else;
  - use it at `:3074-3079` and `:3226`;
  - `OpenError::Cancelled` (the user dismissed the picker) sets no notice, at `:3055-3058` and `:3203-3205`;
  - the test mock `Steps::slot` returns `"E_CALL_SHARERS_FULL"` (`:5097`).
- Modify: `clients/desktop/dilla-desktop/src/screens/voice/mod.rs`:
  - `notice_text`: `ShareSlotsFull => t("voice.sharersFull")`;
  - `join_failure_key`: `"E_HTTP_404" | "E_NOT_FOUND" => Some("voice.gone")`.
- Modify: `clients/desktop/dilla-client/src/features/music.rs`: add `MusicError::NotFound` for HTTP 404.
  - Also map the Bot status for "not found" if `docs/bot-v2-spec*` or the protocol defines one. If neither defines one, map only HTTP 404 and say so in the report. Don't invent a status number.
  - Its toast key is `music.error.not-found`.
- Modify: `clients/desktop/dilla-desktop/src/strings.rs`:
  - `voice.gone` = "That voice channel is gone, or you can no longer see it."
  - `music.error.not-found` = "{bot} isn't playing music here."
- Modify: `docs/user/voice.md`: if it describes the picker-cancel toast, remove that.

- [ ] **Step 1:** Write the tests:
  - `refused_notice_names_a_full_call` (`E_CALL_SHARERS_FULL` gives `ShareSlotsFull`, `E_FORBIDDEN` gives `ShareCancelled`);
  - update `a_refused_slot_stops_the_preview_and_says_sharers_full` to assert `Ev::Notice(VoiceNotice::ShareSlotsFull)`;
  - `a_cancelled_picker_says_nothing` (no `Ev::Notice` after `OpenError::Cancelled`);
  - in `voice/mod.rs`: `notice_text(ShareSlotsFull) == t("voice.sharersFull")` and `join_failure_key("E_HTTP_404") == Some("voice.gone")`;
  - in music: `a_missing_player_is_not_found_not_try_again`.
- [ ] **Step 2:** Run them. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `npm run cargo -- test -p dilla-desktop --lib voice` and `-p dilla-client music`, then `npm run check:ui-copy` if it exists. Expected: PASS.
- [ ] **Step 5:** Commit: "Voice: a full call says so, a cancelled picker says nothing; a gone channel and a missing player say why".

### Task 9: Thread mention list fits its pane; pins forget a closed dialog

**Scout:** `scout-ui.md` §1 and `scout-reliability.md` §5.

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/composer.rs`:
  - add `pub(crate) fn mention_list_width(host: f32) -> f32 { host.min(340.0).max(1.0) }`;
  - `mention_list` takes `max_w: f32` and uses `.w(len(mention_list_width(max_w)))`;
  - the channel call passes `width - 2.0 * AREA_PAD_X`.
- Modify: `clients/desktop/dilla-desktop/src/screens/threads/view.rs:2049-2063`: pass `paused_width`, and use `.left(px(thread_row::SIDE - 2.0))` instead of `.left_0()`.
- Modify: `clients/desktop/dilla-client/src/features/messages.rs`: `pub fn close_pins(&self, channel: ChannelId)` removes `pins_waiting[channel]` and the published `messages.pins[channel]`.
- Modify: call `close_pins` from `dilla-desktop/src/screens/messages/ui.rs:1167`, `:677` and `timeline.rs:2366`.

- [ ] **Step 1:** Write the tests:
  - `mention_list_width_fits_the_host`, in the composer tests: `mention_list_width(200.0) == 200.0`, `(800.0) == 340.0`, `(0.0) == 1.0`;
  - `the_thread_mention_list_fits_a_narrow_pane` in `dilla-desktop/tests/threads.rs`, only if a pane-resize helper exists in `tests/support`. Otherwise skip it and say so in the report;
  - `closing_the_pins_dialog_forgets_the_waiting_read` in `features/messages.rs`, next to `pins_asked_while_waiting_are_read_on_release`.
- [ ] **Step 2:** Run them. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run the targeted tests. Expected: PASS.
- [ ] **Step 5:** Commit: "Threads: the mention list fits a narrow pane; Pins: a closed dialog is not read again".

### Task 10: Window-control and connection-stats labels come from the strings table

**Scout:** `scout-ui.md` sweep items 4–5. Command copy (item 6) stays as it is.

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/titlebar.rs:303-323` and `screens/voice/stats/model.rs:670-691`: replace the English literals with `t("titlebar.*")` / `t("voice.stats.*")` keys.
- Modify: `clients/desktop/dilla-desktop/src/strings.rs`: add the keys with the same English text, byte for byte.

- [ ] **Step 1:** Make the moves.
- [ ] **Step 2:** Run `npm run cargo -- test -p dilla-desktop --lib strings` (and the titlebar/stats tests that assert the labels, if any). Expected: PASS, with the text unchanged.
- [ ] **Step 3:** Commit: "Window controls and connection stats labels live in the strings table".

---

## Not in this batch (already fixed on main, per the scouts)

- AFK `afk_stale` (read in `afk_to_read`).
- Outbox order (#244 `queue_seq`; `rowid` would be invalid: `WITHOUT ROWID`).
- I3(b) share withdrawal (`fail_queued_shares`).
- Emoji/CJK selection drift (shaped offsets since #246).
- Upward autoscroll.
