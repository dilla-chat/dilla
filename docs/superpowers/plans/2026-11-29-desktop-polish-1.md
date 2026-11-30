# Desktop Polish 1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Polish the GPUI desktop client in four groups (errors and jank, visual consistency, voice polish, keybindings #161/#162) on one branch and one PR, with no new features.

**Architecture:** Fixes go into the existing screens and `dilla-desktop-ui` components. Copy changes go through `packages/web/src/strings/*` and the generated `strings.rs`. A new `native/global_keys` module holds one backend per platform behind one trait. Every visual change re-blesses the native goldens it touches, and moves a web-referenced frame to `native/` (D1).

**Tech Stack:** Rust, GPUI (gpui-pre 0.3.12), dilla-client, dilla-media, ashpd 0.13 (GlobalShortcuts portal), windows-sys, x11rb, Carbon (`extern "C"`), the parity harness (`dilla_parity::screen`), Node ESM scripts.

**Spec:** `docs/superpowers/specs/2026-11-29-desktop-polish-1-design.md`

## Global Constraints

- Branch `feat/desktop-polish-1`, cut from `main` after #208 and #209 merged (2026-11-30). One PR.
- **Gate:** Jonas answers D1–D12 (AskUserQuestion, one prompt per decision) before T4, T6, T9 and T13–T15 start. A task whose decision differs from the recommendation follows the answer, and the controller edits the step before dispatch.
- Never log E2EE content, decrypted bodies, drafts, member names, window titles, key presses or chords, or screen pixels. New caches that hold decrypted text are cleared in `screens::messages::forget_memos` (on release).
- Flakes are bugs: no retries, no raised tolerance, no raised timeouts, no timing thresholds. Performance is proven by counting work.
- Tests prove behaviour: each task's test fails before its change and passes after it.
- Parity: a native golden changed on purpose is re-blessed with `DILLA_PARITY_BLESS=1 cargo test -p dilla-desktop --features automation --test <file> <test> -- --exact`, looked at by eye, and its `clients/desktop/parity/references/linux/README.md` native-table row is kept or updated (`node --test scripts/behaviour-gates.test.mjs`). A web-referenced frame that changes moves to `native/` (D1): the test moves to `assert_native_screen`, the frame is blessed, the row moves to the native table with "a GPUI reference since desktop polish 1 (Jonas 2026-11-29)", and the web PNG and its `.shot.json` are deleted. Every report lists each golden it blessed.
- Copy: changed wording goes in `packages/web/src/strings/desktopOverrides.ts`, new keys go in their area file under `packages/web/src/strings/`, then run `node scripts/gen-gpui-strings.mjs` (never hand-edit `strings.rs`). Use sentence case as the prototype does, with "send ↵" unchanged. Use curly apostrophes (’). Write "Dilla" in sentences (D12).
- Tasks marked **[strings]** edit the string tables. Two [strings] tasks never run at the same time.
- Build env: `CARGO_TARGET_DIR=$PWD/target CC=clang CXX=clang++ CARGO_BUILD_JOBS=4`. Delete `target/debug/incremental` after each build or test run. Never `cargo clean`.
- Git: plain, separate git commands (the worktree guard refuses chained ones). Each builder formats and stages only its own task's files. DCO sign-off.
- `npm run ci:local -- --changed` must be green before any push.
- Mac work (T15) builds and tests on dilla-MacBook as a headless build server: no prompts, unlocks or GUI steps there.

## Review Focus

1. **The dock and the stage.** You leave the stage for a text channel or a DM, or you are in a DM call: the dock must come back at once (T10, `the_dock_returns_when_the_stage_is_left`).
2. **Delete under failure.** You press Delete twice, the server refuses, or you switch channels while it waits. You expect one request, a toast that names the error code, and a dialog that closes only on success (T1, `delete_confirm_sends_once_and_toasts_a_refusal`).
3. **A memo that goes stale.** A row edited, deleted or re-decrypted, a resized window, or a renamed member in a mention must not keep its old body or height (T2, `an_edited_or_renamed_row_lays_out_again`).
4. **System-wide push to talk and focus.** With the switch on, losing window focus must not cut the microphone. With it off, focus loss still releases at once. In both cases a failed registration (permission needed or denied, portal refused, no portal) is visible on the row and is never silent (T14, `focus_loss_releases_only_when_not_system_wide`, `a_chord_matcher_reports_only_bound_chords`).
5. **Re-resolving share sound.** The lookup must stop once the person chooses a sound, when the share ends, and at the next share, and it never attaches an application from outside the window owner's process tree (T12, `re_resolve_stops_on_choice_end_or_next_share`).

## Lanes and models

| Task | Lane | Model | [strings] | Runs beside |
|---|---|---|---|---|
| T1 failures say so | other | sonnet | | T10 |
| T2 log per-frame cost | other | opus (decrypted-body caches) | | T11 |
| T3 picture cache | other | sonnet | | T12 |
| T4 privacy and trust alert | other | opus (trust UI) | yes | T7 |
| T5 dialog anatomy | other | sonnet | | T13 |
| T6 copy pass | other | sonnet | yes | T15 |
| T7 truncation and overflow | other | sonnet | | T4 |
| T8 checkboxes and settings rows | other | sonnet | | T14 |
| T9 shell and feed details | other | sonnet | yes | none (after T6) |
| T10 dock, chip and call bar | voice | opus | | T1 |
| T11 stage tiles | voice | opus | yes | T2 |
| T12 #37 share sound | voice | opus | yes | T3 |
| T13 rebinding and wider PTT | voice | opus | yes | T5 |
| T14 global keys: core and Linux | voice | opus | yes | T8 |
| T15 global keys: Windows and macOS | voice | opus | | T6 |
| T16 docs, review and PR | controller | haiku for docs, opus for review | | none |

Within each pair the file sets are disjoint. The voice lane is sequential because of `voice/mod.rs`. T9 follows T6 and T10, because it shares `shell.rs` with T10 and both are [strings] with T6.

Paths below are relative to `clients/desktop/` unless they start with `packages/`, `docs/`, `scripts/` or `README.md`.

---

### Task 1: Failures say so

**Files:**
- Modify: `dilla-desktop/src/screens/messages/dialogs.rs` (`confirm_delete`, `unpin_from_pins`), `dilla-desktop/src/screens/messages/actions.rs` (pin action), `dilla-desktop/src/screens/messages/ui.rs` (a `deleting_busy` flag), `dilla-desktop/src/screens/user_settings/section.rs` (Profile and Appearance loads), `dilla-desktop/src/screens/ring/mod.rs` (Go AFK), `dilla-desktop/src/screens/server_settings/body.rs` (`load_access`)
- Test: `dilla-desktop/tests/integration.rs`, unit tests in the files above

**Interfaces:**
- Produces: `pub fn failure_code<E>(r: &Result<Result<(), dilla_client::ClientError>, E>) -> Option<String>` in `screens/messages/actions.rs`, using the same mapping as `shell.rs::load_earlier` (Sync code, else `E_NETWORK`, else `E_STOPPED`). Move `load_earlier`'s mapping into it and call it there. Also `pub fn report_failure(window: WindowId, code: Option<String>, cx: &mut App)`, which shows the `shell.banner.commandError` toast in that window. The other tasks do not use them.

- [ ] **Step 1: Failing tests.** Unit: `failure_code_maps_like_load_earlier`: `Ok(Ok(()))` gives `None`, `Ok(Err(Sync("E_FORBIDDEN")))` gives `Some("E_FORBIDDEN")`, another error gives `E_NETWORK`, `Err(Canceled)` gives `E_STOPPED`. Integration (`#[ignore]`, real dillad): `delete_confirm_sends_once_and_toasts_a_refusal`: Ada's own message is deleted from her other device first. Confirming twice sends one request, the dialog stays open with its confirm busy until the answer, then closes, and the window's toast reads `shell.banner.commandError` with the code. gpui unit tests: `report_failure_toasts_in_its_window` (Some(code) shows one toast in that window, None shows none). `profile_load_failure_sets_load_error`: the section's completion handler given `Ok(Err(..))` sets `load_error` as Devices does. `go_afk_failure_toasts`.
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3: Implement.** Each call awaits in `cx.spawn` and on failure calls `show_toast_in(Some(window), tf("shell.banner.commandError", &[("code", &code)]), cx)`. The delete dialog closes on success or on a toast, never before. A second confirm while busy is ignored. Profile and Appearance set `load_error` as Devices does. Go AFK toasts. `load_access` sets the section's existing `error`. Also check that a failed attachment send becomes a Failed row with Retry, as text sends do. If it does not, report it and stop (NEEDS_CONTEXT), with no fix in this task.
- [ ] **Step 4:** The tests pass, and `cargo test -p dilla-desktop --features automation --test messages` passes without blessing.
- [ ] **Step 5:** Commit.

### Task 2: The log's per-frame cost

**Files:**
- Modify: `dilla-desktop/src/screens/timeline.rs` (`log_members`, the prep loop at 1605–1680), `dilla-desktop/src/screens/messages/mod.rs` (`forget_memos`), `dilla-desktop/src/screens/messages/ui.rs` (the memo's home)
- Test: unit tests in `timeline.rs`, `dilla-desktop/tests/messages.rs`

**Interfaces:**
- Produces: `struct RowMemo` (per window, in `MessageUi`), keyed by `(item.key, body_fingerprint: u64, names: u64, width_bits: u32)`, where `body_fingerprint` hashes `item.body`, the `item.state` discriminant and `item.mention`, and `names` hashes the conversation's member ids and display names once per frame. Its value is `(Arc<Vec<Body>>, f32)`. Also `fn author_book(state: &AppState, channel: &Channel) -> Arc<[Member]>`, cached per `Arc<AppState>` pointer so it is rebuilt only when `set_state` brings a new state. `#[cfg(any(test, feature = "test-hooks"))] pub fn parse_count() -> usize` in `messages/markdown.rs`.

- [ ] **Step 1: Failing tests.** `a_second_draw_parses_nothing`: a 2000-row log is drawn twice at the same width, and `parse_count()` does not change on the second draw. `an_edited_or_renamed_row_lays_out_again`: after one row's body changes, one member's display name changes, or the width changes, only the affected rows parse again and their heights match a fresh layout. `the_dm_book_is_built_once_per_state`: two draws of the same state build the book once, and the book keeps each person's first row, as `log_members` did. `a_release_forgets_the_row_memo`: `forget_memos()` empties it.
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3: Implement.** The memo covers only the plain markdown path of `body_parts`. Polls, the music announcement, webhooks, CannotRead and Deleted rows are built each frame as now, because they read other state. Entries are capped at twice the loaded rows and are dropped when the channel changes. No key or value is ever logged.
- [ ] **Step 4:** The tests pass, and the whole parity suite (`cargo test -p dilla-desktop --features automation`) passes without blessing. The output must be pixel-identical.
- [ ] **Step 5:** Commit.

### Task 3: Picture cache

**Files:**
- Modify: `dilla-desktop/src/screens/attachments/ui.rs` (`images.retain` at 1329, `picture()` at 354, `ensure_image_from` at 794)
- Test: unit tests in `attachments/ui.rs`

**Interfaces:**
- Produces: `const THUMBS_KEPT: usize = 512;`. Thumbnails are kept least recently used first. `forget_owner` still drops everything a client owned.

- [ ] **Step 1: Failing tests.** `thumbnails_are_bounded`: after 600 thumbnails are inserted, 512 remain, the most recently used are kept, and a full-size picture is never evicted while it is open. `forget_owner_still_clears_all`.
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3: Implement.** The LRU is enforced on insert. `fits_decode_budget` and the byte copy move into the `background_spawn` before the continuation, so the UI thread receives a ready `Arc<Image>`.
- [ ] **Step 4:** The tests pass, and `cargo test -p dilla-desktop --features automation --test attachments` passes without blessing.
- [ ] **Step 5:** Commit.

### Task 4: Settings → Privacy rows and the trust alert [strings]

**Files:**
- Modify: `dilla-desktop/src/screens/dms/privacy.rs`, `dilla-desktop-ui/src/components/dms/privacy.rs`, `dilla-desktop-ui/src/components/dms/trust_alert.rs`, `dilla-desktop/src/screens/dms/compare.rs` (the first-seen paragraph and D11's button label), `dilla-desktop/src/screens/dms/conversation.rs` (banner copy), `packages/web/src/strings/desktopOverrides.ts`, `packages/web/src/strings/privacy.ts`, `dilla-desktop/src/strings.rs` (generated)
- Test: `dilla-desktop/tests/dms.rs`, unit tests in `dms/privacy.rs`
- Goldens: `native/privacy-section`, `native/privacy-changed`, `native/privacy-compare`, `native/dms-identity-changed`

**Interfaces:**
- Consumes: `state::trust::privacy_row` (unchanged: the semantics stay the same).
- Produces: `pub enum TrustLine { Verified, NotCompared, Changed, Unlisted }` and `fn trust_line(row: &PrivacyRow) -> TrustLine` in `screens/dms/privacy.rs`.

- [ ] **Step 1: Failing tests.** `each_contact_is_one_row_with_one_state` covers each `privacy_row` state: the row draws the avatar, the name, one state line in the tone (Verified as label, NotCompared as `--fg-3`, Changed as danger, Unlisted as warn), and Compare as a Ghost `Button` in the row's control slot on the right. The hex key appears nowhere on the page. `the_trust_alert_uses_the_shield`: `TrustAlert` draws `IconName::Shield` and puts a separator between the name and the copy. The existing focus and automation ids (`trust-<i>`, `privacy-compare-<i>`) keep working.
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3: Implement (per D10 and D11).** Use one bordered group (`GroupPosition::of`) with hairlines, no gaps between rows, the text column capped at the settings column's max 720px, and a page sub-line under the title. New and changed copy: `privacy.state.verified` "Verified", `privacy.state.notCompared` "Not compared yet", `privacy.state.changed` "Identity changed", `privacy.changed` → "{name}’s safety number changed. Compare before sending." (with `TrustAlert` dropping its separate bold name when the copy carries it), `privacy.verify` → "Mark as verified". `privacy.firstSeen`'s paragraph now appears only in the compare dialog. The composer's paused line for trust keeps its key.
- [ ] **Step 4:** Bless the four goldens, look at each one, and update the README rows. Move any web frame that changes (D1). The tests pass.
- [ ] **Step 5:** Commit.

### Task 5: One dialog anatomy

**Files:**
- Modify: `dilla-desktop-ui/src/components/dialog.rs` (drop the `in_settings_section` top offset so every dialog sits at `top_offset` 12 %; give the body a scroll area between a fixed head and footer), `dilla-desktop-ui/src/components/confirm_dialog.rs` (the confirm label comes from the caller), `dilla-desktop/src/screens/commands/announcement_form.rs` and `role_panel_form.rs` (`show_default_close(false)`; Cancel plus one accent primary), `dilla-desktop/src/screens/commands/confirm.rs` (`builtin_overlay`: the question's verb and tone), `dilla-desktop/src/screens/commands/modlog_dialog.rs` (no body heading that repeats the title; 8px between the load buttons), `dilla-desktop/src/screens/user_settings/section.rs` (the sign-out dialog: spacing over the Recovery key label, one length helper), `dilla-desktop/src/screens/server_settings/body/draw.rs` (Edit channel: scrolling body, fixed Save footer, both toggle rows in the row layout), `dilla-desktop/src/screens/boot.rs` (the reset confirmation uses `Tone::Danger`)
- Test: `dilla-desktop-ui` unit tests in `dialog.rs`; `dilla-desktop/tests/bot.rs`, `server_settings.rs`, `user_settings.rs`
- Goldens: `native/announcement-editor`, `native/rolepanel-editor`, `native/commands-confirm-delete`, `native/commands-modlog-dialog`, `native/user-settings-devices-sign-out-named`, `native/server-settings-bot-channel`, plus every web user-settings and server-settings frame with an open dialog (D1)

**Interfaces:**
- Produces: `ConfirmDialog::new(id, title, body, confirm: SharedString, working, cancel)` keeps its signature. The builtin question gains `ask.verb: Option<String>` and `ask.danger: bool` in dilla-client's builtin ask struct (find it with `grep -n "struct .*Ask" dilla-client/src`). `/delete` sets `verb = "Delete"` and `danger = true`. Without a verb, the button reads "Continue".

- [ ] **Step 1: Failing tests.** `every_dialog_sits_at_twelve_percent`: an in-settings dialog's panel top equals `top_offset(h)`. `a_tall_dialog_scrolls_its_body_and_keeps_its_footer`: at 1280×800, Edit channel's Save is inside the window. `editors_have_one_close_path`: neither editor's footer has a Close button next to Cancel. `delete_command_confirms_with_delete`: the confirm button reads "Delete" in the danger tone.
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement as listed in Files.
- [ ] **Step 4:** Bless the goldens, look at each one, update the rows, and move the web frames (D1). The tests pass.
- [ ] **Step 5:** Commit.

### Task 6: Copy pass [strings]

**Files:**
- Modify: `packages/web/src/strings/desktopOverrides.ts` (widen the header comment to "the desktop's own copy"), `dilla-desktop/src/strings.rs` (generated), `dilla-desktop/src/native/quit.rs` (`copy` and the `InUse` body per reason), `dilla-desktop/src/screens/dms/compare.rs` (show QR as a ghost button, not "[ ] show qr")
- Test: `dilla-desktop/src/native/quit.rs` unit tests, `scripts/gen-gpui-strings.test.mjs`
- Goldens: every native golden whose text changes (expect `row-menu`, `messages-pins`, `create-rail-menu`, `privacy-compare`, `shell-removed`, `voice-*` with "Compare safety numbers", `thread-earlier`, `server-settings-self-roles*`, `bot-admin-installed`, `quit-*`, `commands-reminders`, `user-settings-devices-named`) and the web frames that change (`messages/log-earlier*` and others, D1)

- [ ] **Step 1: Failing test.** `quit_names_its_reason`: `InUse` with a call only gives "Quitting leaves your call.", with a draft only gives "Quitting discards text you haven’t sent.", and with both gives the current sentence with a curly apostrophe. `Dilla` is used in every title.
- [ ] **Step 2: Overrides.** Sentence case for: `shell.log.earlier` "Load earlier", `shell.pins.jump` "Go to message", the pins "Unpin", the shell-removed "Dismiss", the create menu's "Add a server"/"Join a server"/"New server", the row menu's "Pinned messages"/"Edit channel"/"Copy link", the bot-channel dialog's "Private channel"/"No category"/"Off". One term, "Compare safety numbers", for `members.menu.compare`, `voice.pausedAction` and `privacy.compare`'s verb (keep its `{name}`). `workspace.selfRoles` "Self-service roles", to match the page. `admin.bot.selfRoles.empty` "No roles are self-service yet. Choose them below." `privacy.showQr`/`hideQr` "Show QR code"/"Hide QR code". Remove one of the two "/remind" mentions in the reminders popover and one of the two "this device" mentions on Devices. Sentence-case starts for the Bot feature descriptions. Every key you change keeps its `{placeholders}`.
- [ ] **Step 3:** Run `node scripts/gen-gpui-strings.mjs`, then `node --test scripts/gen-gpui-strings.test.mjs`, and the web strings tests (`npm test -w @dilla/web -- strings`) unchanged. Apply the quit copy.
- [ ] **Step 4:** Bless the goldens, look at each one, update the rows, and move the web frames (D1). Report the list. The tests pass.
- [ ] **Step 5:** Commit.

### Task 7: Truncation, overflow and keys in groups

**Files:**
- Modify: `dilla-desktop-ui/src/components/choice_cards.rs` (title and hint `.ellipsis()` inside `min_w_0`, the radio in a fixed 20px slot), `dilla-desktop/src/screens/commands/picker.rs` and the thread command list it serves (row text ellipsis; no "built-in" badge column below 320px of list width; the list's height is a whole number of rows; the overlay covers the feed from the log's left edge, gutter included), `dilla-desktop/src/screens/factor/setup.rs` (the setup key in mono groups of four that wrap at group boundaries), `dilla-desktop/src/screens/sign_in.rs` (a read-back of the recovery key under its field: mono groups of four, wrapping, `--fg-3`; never logged), `dilla-desktop/src/screens/factor/frame.rs` ("Forget this device" 24px under the card, not pinned to the window's bottom)
- Test: `dilla-desktop-ui` unit tests in `choice_cards.rs`; `dilla-desktop/tests/factors.rs`, `bot.rs`, `threads.rs`, `sign_in.rs`
- Goldens: `native/factor-choose`, `native/factor-app`, `native/threads-command-list-b`, `native/commands-picker-{open,filtered,empty,unavailable,chip}`, `native/sign-in-key`

**Interfaces:**
- Produces: `pub fn groups_of_four(key: &str) -> Vec<String>` in `dilla-desktop-ui/src/text.rs` (spaces and dashes are dropped first). T4 does not use it.

- [ ] **Step 1: Failing tests.** `a_long_hint_ends_before_the_radio`: the hint's right edge is at most the radio slot's left edge minus 12px. `groups_of_four_splits_and_ignores_separators`: "ABCD-EFGH IJ" gives `["ABCD","EFGH","IJ"]`. `the_command_list_shows_whole_rows`: the list height modulo the row height is 0. `the_picker_covers_the_gutter`: the overlay's left edge is at most the log's left edge.
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement as listed in Files.
- [ ] **Step 4:** Bless the goldens, look at each one, update the rows, and move the web frames (D1). The tests pass.
- [ ] **Step 5:** Commit.

### Task 8: Checkboxes and settings rows

**Files:**
- Modify: `dilla-desktop-ui/src/components/check_list.rs` (`box_look`: unchecked is a 1px `--edge` outline on `--surface`, checked is an `--accent` fill with an `--accent-ink` tick, radius 4px, 18px box; drop `FIELD`/`EDGE`), `dilla-desktop/src/screens/factor/settings.rs` (Sign-in: one bordered group with hairlines, 32px icon tiles, the mono sub-line directly under the title; "Add passkey" as a normal-width button on the row's right), `dilla-desktop/src/screens/bot_admin/bot_page.rs` ("Create webhook" the same way), `dilla-desktop/src/screens/server_settings/welcome.rs` (no section heading that repeats the title; the textarea at full column width; Reload inside the card; "Unsaved changes" only after an edit; the placeholder hint lists `{member}`, `{server}`, `{channel}` with braces), `dilla-desktop/src/screens/members/self_roles.rs` (the setup caveats as one note line under the form, not above it)
- Test: `dilla-desktop-ui` unit test `box_look_uses_tokens`; `dilla-desktop/tests/server_settings.rs` (`welcome_is_clean_after_load`), `user_settings.rs`
- Goldens: `native/server-settings-self-roles{,-b}`, `native/rolepanel-editor`, `native/privacy-compare`, `native/user-settings-sign-in`, `native/server-settings-welcome-loaded`, `native/bot-admin-installed`, plus the web frames with checkboxes (`create/channel-private` and others, D1)

- [ ] **Step 1: Failing tests.** `box_look_uses_tokens`: unchecked is `{fill: SURFACE, edge: EDGE, tick: None}` and checked is `{fill: ACCENT, edge: ACCENT, tick: Some(ACCENT_INK)}`. `welcome_is_clean_after_load`: right after the load, `dirty` is false and "Unsaved changes" is absent. Typing makes it appear.
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement as listed in Files. Keep `BOX_EDGE` callers compiling, and rename it if its value changes.
- [ ] **Step 4:** Bless the goldens, look at each one, update the rows, and move the web frames (D1). The tests pass.
- [ ] **Step 5:** Commit.

### Task 9: Shell and feed details [strings]

**Files:**
- Modify: `dilla-desktop/src/screens/channel_list.rs` (the server name with `.ellipsis()` instead of `.clip()`; the stat line's dot in `--fg-4` when online is 0; `"{} in voice"` through a new key `layout.sidebar.inVoice`), `dilla-desktop/src/screens/dms/home.rs` and `dilla-desktop-ui/src/components/dms/dm_list.rs` (the same dot rule; no section label that repeats the header), `dilla-desktop/src/screens/shell.rs` (the DM home's empty main column uses `EmptyState` with "Pick a conversation or start one" and the new-DM button; the channel row menu is grouped: Mark as read, Mute | the four notify modes | Pinned messages, Edit channel, Copy link), `dilla-desktop-ui/src/components/action_menu.rs` (`MenuItem::separator()`), `dilla-desktop/src/screens/bot_admin/player.rs` (an ended card is one line, "Played {title} in {room}", with no controls, bar or queue), `dilla-desktop/src/screens/messages/dialogs.rs` (the pins preview keeps line breaks, up to 3 lines with an ellipsis), the user panel per D9 (`dilla-desktop/src/screens/user_panel.rs`), `packages/web/src/strings/layout.ts`, `home.ts`, `strings.rs` (generated)
- Test: unit tests in `channel_list.rs`, `dms/home.rs`, `user_panel.rs`, `action_menu.rs`; `dilla-desktop/tests/shell.rs`, `dms.rs`, `bot_admin.rs`
- Goldens: `native/dms-home{,-b}`, `native/dms-identity-changed`, `native/unread-badge-b`, `native/row-menu`, `native/music-card-ended`, `native/messages-pins`, and the web `shell/*` and `dms/*` frames that change (D1)

- [ ] **Step 1: Failing tests.** `the_live_dot_is_grey_at_zero`. `in_voice_is_translated` (the key is used, and no `format!` with English remains). `the_row_menu_has_three_groups`: separators sit after index 1 and after the modes. `an_ended_card_has_no_controls`. `the_dm_home_says_what_to_do`. Per D9, `the_panel_follows_auto_idle`: choice Online plus a server presence of Idle for yourself makes the panel show idle, and the Members row and the panel agree.
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement as listed in Files, then run `node scripts/gen-gpui-strings.mjs`.
- [ ] **Step 4:** Bless the goldens, look at each one, update the rows, and move the web frames (D1). The tests pass.
- [ ] **Step 5:** Commit.

### Task 10: The dock, the top-bar chip and the call bar

**Files:**
- Modify: `dilla-desktop/src/screens/voice/mod.rs` (`dock`, `dock_line`, `link_text`, `ping_text`, `call_bar`), `dilla-desktop/src/slots.rs` (`dock`: now playing inside the dock card), `dilla-desktop/src/screens/bot_admin/player.rs` (a `compact_in_dock` variant of `now_playing`), `dilla-desktop/src/screens/titlebar.rs` (`TitlebarModel.voice: Option<VoiceChip>`), `dilla-desktop/src/screens/shell.rs` (one line: build the chip with `voice::call_chip`)
- Test: unit tests in `voice/mod.rs` and `titlebar.rs`; `dilla-desktop/tests/voice.rs`
- Goldens: `native/voice-speaking`, `voice-tile-states`, `voice-stage-paused`, `voice-camera-tile`, `voice-screen-tile`, `voice-stage-wrap`, `music-stage-bar`, and the web `voice/*` frames (D1)

**Interfaces:**
- Produces: `pub struct VoiceChip { pub room: String, pub ping: Option<String>, pub paused: bool }` and `pub fn call_chip(state: &AppState) -> Option<VoiceChip>` in `voice/mod.rs`. `pub fn dock_shown(state: &AppState, route: &Route) -> bool`: the call is not idle and the route is not the call's own channel or DM stage.

- [ ] **Step 1: Failing tests.** `dock_shown_hides_on_its_own_stage`. `the_dock_returns_when_the_stage_is_left`: a text channel, another voice channel, or a DM while in a DM call each show it. `no_ping_draws_no_ping`: `link_text(None, None) == ""` and `link_text(None, Some((38,71)))` is the rate alone. Remove the `voice.dock.pingNone` use and change the existing `ping_text(None)` test. `a_paused_call_says_paused`: `dock_line` gives `voice.dock.paused` with the place, and the chip has `paused: true`. `the_chip_shows_bars_and_ping`.
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3: Implement (§5.2, §5.4, prototype line 176–178).** Chip: three 2×12px `--live` bars (the existing `motion` bar helper; still under reduced motion), "{room} · {ms} ms" in `OK_TEXT`. Paused uses `WARN` text and border with still bars. Dock line while paused is in `--warn`. Now playing goes inside the card after a 1px `rgba(124,255,142,.15)` top rule with 8px above it. The call bar uses `link_text` as the dock does.
- [ ] **Step 4:** Bless the goldens, look at each one, update the rows, and move the web frames (D1). The tests pass.
- [ ] **Step 5:** Commit.

### Task 11: Stage tiles [strings]

**Files:**
- Modify: `dilla-desktop/src/screens/voice/mod.rs` (the tile caption for screen tiles; `focused` auto-set; the tile edge at 3572 and 3735), `packages/web/src/strings/stage.ts` (`callStage.screenOf` "{name} · screen"), `strings.rs` (generated)
- Test: unit tests in `voice/mod.rs`; `dilla-desktop/tests/voice.rs`
- Goldens: `native/voice-screen-tile`, `voice-camera-tile`, `voice-speaking`, `voice-stage-wrap`, `voice-tile-states`, and the web `voice/stage-group*` frames (D1)

**Interfaces:**
- Produces: `VoiceUi.user_focused: bool` (set by a click or keyboard focus on a tile, cleared when the call ends). `fn auto_focus(prev: &AppState, next: &AppState, ui: &VoiceUi) -> Option<TileKey>`.

- [ ] **Step 1: Failing tests.** `a_new_remote_share_takes_focus`. `your_own_share_does_not`. `a_tile_you_focused_keeps_focus`. `a_share_tile_says_screen_and_live`: the caption is `tf("callStage.screenOf", name)` with the LIVE tag. `the_speaking_edge_is_one_px_soft`: the edge is 1px, `OK` at alpha 0.6.
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement. Also check `native/voice-camera-tile`: if its video frame's top-left corner is still square while `a_video_follows_its_tile_s_rounded_corners` passes, find the path that skips the rounding and add a test for that path.
- [ ] **Step 4:** Bless the goldens, look at each one, update the rows, and move the web frames (D1). The tests pass.
- [ ] **Step 5:** Commit.

### Task 12: #37, the streamer's share sound [strings]

**Files:**
- Modify: `dilla-desktop/src/screens/voice/mod.rs` (`sound_row`, the own share tile's caption, the window lookup after `share_screen` at 2238–2270), `dilla-desktop/src/screens/share_picker/apps.rs` (`window_sound` reused for the retries), `packages/web/src/strings/stage.ts`, `strings.rs` (generated)
- Create: `parity/fixtures/voice/share-no-sound.json` (own window share live, no app sound) and `native/voice-share-no-sound-2x.png` with its README native row
- Test: unit tests in `voice/mod.rs`; `dilla-desktop/tests/voice.rs::native_voice_share_no_sound`

**Interfaces:**
- Produces: `const SOUND_RETRY: Duration = 2 s; const SOUND_RETRY_FOR: Duration = 20 s;` and `fn sound_hint(supported: bool, sharing: bool, app: Option<&AppSource>) -> Option<SoundHint>` with `enum SoundHint { AddSound, Unsupported }`. New keys: `callStage.share.noSound` "Sharing without sound", `callStage.share.addSound` "Add sound", `callStage.share.soundUnsupported` "This system can’t share an app’s sound".

- [ ] **Step 1: Failing tests.** `sound_hint_states`: supported, sharing and no app gives AddSound; unsupported and sharing gives Unsupported; an app or not sharing gives None. `a_late_window_sound_is_found`: a fake `window_sound` returns None twice, then an app, and the share gets it on the third try (gpui test executor time, not wall clock). `re_resolve_stops_on_choice_end_or_next_share`: no lookup runs after `ShareSound::Person`, after the share ends, or after `share_seq` moves on. `no_lookup_for_a_screen_share`.
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3: Implement.** The hint goes on the own share tile's caption and in the sound row, and Add sound opens `share_picker::apps::open`. Retries use `cx.background_executor().timer` inside the existing spawn and the same `seq` and `Unset` guards. No name-based matching. Log nothing but `app audio: window sound found after retry` with no label.
- [ ] **Step 4:** Bless the new golden, look at it, and add its README row. The tests pass.
- [ ] **Step 5:** Commit.

### Task 13: Rebinding and a wider push-to-talk key [strings]

**Files:**
- Modify: `dilla-client/src/features/voice_prefs/ptt.rs` (`capture`, `stored_chord`: any non-text key, alone or with modifiers; `PUSH_TO_TALK_KEYS` stays as the "suggested" list), `dilla-client/src/features/voice_prefs/values.rs` and `dilla-client/src/prefs.rs` (`keys.mute`, `keys.deafen`), `dilla-desktop/src/screens/voice/keys.rs` (`bind` binds keys only; new `register_actions`; `ptt_key` takes a full chord), `dilla-desktop/src/keys.rs` (`rebind_all(cx)` = `cx.clear_key_bindings()` + `bind_all`, with app init calling `register_actions` once; move any other `cx.on_action` in an area's `bind` into a register function), `dilla-desktop/src/screens/voice/mod.rs` (the PTT listener matches modifiers), `dilla-desktop/src/screens/user_settings/keyboard.rs` and `keys.rs` (Change and Reset on the three voice rows), `dilla-desktop/src/screens/voice_settings/section.rs` (the same capture), `packages/web/src/strings/signalSettings.ts`, `strings.rs` (generated)
- Test: unit tests in `ptt.rs`, `voice/keys.rs`, `keyboard.rs`; `dilla-desktop/tests/user_settings.rs` (`keyboard_table_follows_the_registered_bindings` keeps passing with rebound chords), `voice_settings.rs`

**Interfaces:**
- Produces: `pub struct VoiceKeys { pub mute: String, pub deafen: String, pub ptt: Option<String> }` (GPUI keystroke strings) and `VoiceKeys::read(&Prefs)`, `VoiceKeys::DEFAULT_MUTE = "ctrl-shift-m"`, `DEFAULT_DEAFEN = "ctrl-shift-d"`. `pub enum Refusal { TypesText, UsedBy(&'static str /* strings key */) }`. `pub fn check_chord(chord: &str, keys: &VoiceKeys, for_action: VoiceAction) -> Result<(), Refusal>`. `pub enum VoiceAction { Mute, Deafen, PushToTalk }`. T14 consumes `VoiceKeys` and `VoiceAction`.

- [ ] **Step 1: Failing tests.** `ptt_takes_any_non_text_key_and_chords`: `f5`, `ctrl-space`, `alt-1`, `backquote` and `mouse`-free keys pass; `a`, `1`, `space`, `enter`, `tab` and `escape` alone are refused (TypesText). `a_chord_used_elsewhere_is_refused`: `ctrl-k` gives `UsedBy("signalSettings.keyboard.search")`, and mute's chord used for deafen is refused. `rebinding_twice_keeps_one_handler`: after `rebind_all` twice, dispatching `ToggleMute` toggles once. `a_stored_old_chord_still_works` ("Insert", "F13" from earlier prefs). `the_cmd_twin_follows_a_rebind` (on macOS the ⌘ twin is bound, as now).
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3: Implement (D5, D6).** The capture's prompt and refusal reasons reuse the PTT capture's UI. Reset restores the default. Settings → Keyboard prints the current chord through `platform_keys`.
- [ ] **Step 4:** Bless and move the Keyboard and Voice settings frames that change (D1). The tests pass.
- [ ] **Step 5:** Commit.

### Task 14: System-wide shortcuts, core and Linux [strings]

**Files:**
- Create: `dilla-desktop/src/native/global_keys/mod.rs`, `portal.rs`, `x11.rs`
- Modify: `dilla-desktop/src/native/mod.rs`, `dilla-desktop/Cargo.toml` (`ashpd` gains `global_shortcuts`; `x11rb = { version = "0.13", features = ["xkb"] }` under linux, already in the lockfile), `dilla-desktop/src/screens/voice/mod.rs` (PTT: `release()` on focus loss only when the switch is off), `dilla-desktop/src/screens/user_settings/keyboard.rs` (the switch row; the per-row registration state), `dilla-client/src/prefs.rs` (`keys.global`, per device), `packages/web/src/strings/signalSettings.ts`, `strings.rs` (generated)
- Test: unit tests in `global_keys/mod.rs`; `dilla-desktop/tests/user_settings.rs`, `voice.rs`

**Interfaces:**
- Consumes: `VoiceKeys`, `VoiceAction` (T13).
- Produces:
  ```rust
  pub enum Edge { Pressed, Released }
  pub enum Registration { Active, NeedsPermission, Assigned { trigger: String }, Unsupported(Unsupported) }
  pub enum Unsupported { NoPortal, PortalRefused, NoBackend, PermissionDenied }
  pub trait Backend { fn register(&mut self, keys: &VoiceKeys) -> Vec<(VoiceAction, Registration)>; fn clear(&mut self); }
  pub fn backend_for_this_session() -> Box<dyn Backend>; // X11, Wayland portal, or none
  pub fn start(cx: &mut App, keys: &VoiceKeys) -> Vec<(VoiceAction, Registration)>; // events reach the UI thread over a channel
  ```
  The events go to every window whose call is not idle: Mute and Deafen toggle on Pressed, and PushToTalk calls `PttHold::press` and `let_go`.

- [ ] **Step 1: Failing tests (backend-free, using a `FakeBackend`).** `focus_loss_releases_only_when_not_system_wide`. `a_chord_matcher_reports_only_bound_chords`: a pure matcher fed key-down/up events with modifier state yields `(action, Edge)` for the three bound chords only, ignores everything else, ignores auto-repeat, and releases PTT when its key or a required modifier goes up. `turning_the_switch_off_clears_the_backend`. `events_reach_only_windows_in_a_call`. `no_backend_disables_the_switch_with_a_reason`. `portal_trigger_maps_from_gpui_chord`: "ctrl-shift-m" maps to "CTRL+SHIFT+m" (XDG shortcuts spec), and to KDE's form where the portal is KDE's (read the KDE portal's accepted format, cite it). `the_portal_binds_again_only_when_bindings_change`: the bound set is kept per device; an unchanged set at start binds without a new dialog.
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3: Implement.** Session choice follows gpui-pre-linux's own platform choice (read it there, do not invent another rule). X11 (D4 observe): a dedicated `x11rb` connection on its own thread selecting XInput2 `XI_RawKeyPress`/`XI_RawKeyRelease` on the root window, keycodes mapped through xkb, fed to the matcher; no grab. Wayland: `ashpd::registry` registers `crate::window_app_id()`, then GlobalShortcuts `create_session` and `bind_shortcuts` with the ids `mute`, `deafen` and `push-to-talk`, the preferred triggers, and the window identifier. `Activated` and `Deactivated` map to Edge. The row shows `trigger_description` and "Change it in your system settings". Logs carry outcome codes only (Global Constraints).
- [ ] **Step 4: Manual check on Jonas's machine (CachyOS).** Record the session type and result in the report, with no key names: an X11 session where another window has focus and mute toggles; a Wayland (KDE) session with the portal dialog shown, and PTT held in another window sends.
- [ ] **Step 5:** The tests pass. Bless and move the Keyboard frame (D1). Commit.

### Task 15: System-wide shortcuts, Windows and macOS

**Files:**
- Create: `dilla-desktop/src/native/global_keys/windows.rs`, `macos.rs`
- Modify: `dilla-desktop/src/native/global_keys/mod.rs` (`backend_for_this_session`), `dilla-desktop/Cargo.toml` (`windows-sys` gains `Win32_UI_WindowsAndMessaging` and `Win32_UI_Input_KeyboardAndMouse`; macOS links CoreGraphics/ApplicationServices for `CGEventTapCreate`, `CGPreflightListenEventAccess`, `CGRequestListenEventAccess`)
- Test: unit tests in `windows.rs` and `macos.rs` (the pure chord mapping), built and run on the Windows CI job and on dilla-MacBook

**Interfaces:**
- Consumes: `Backend`, `Registration`, `Edge` (T14).
- Produces: `fn vk_of(chord: &str) -> Option<(u32 /*MOD_*/, u32 /*VK*/)>` on Windows and `fn carbon_of(chord: &str) -> Option<(u32 /*modifiers*/, u32 /*kVK*/)>` on macOS.

- [ ] **Step 1: Failing tests.** `vk_of_maps_chords`: "ctrl-shift-m" gives `(MOD_CONTROL|MOD_SHIFT|MOD_NOREPEAT, 0x4D)`, "f13" gives `(MOD_NOREPEAT, VK_F13)`, and an unknown key gives None. `carbon_of_maps_chords`: "cmd-shift-m" gives `(cmdKey|shiftKey, kVK_ANSI_M)`.
- [ ] **Step 2:** Run them and see them fail (Windows in CI, macOS on dilla-MacBook).
- [ ] **Step 3: Implement (D4 observe).** Windows: `SetWindowsHookExW(WH_KEYBOARD_LL)` on its own thread with a message loop; the hook proc only feeds the T14 matcher (vk + modifier state, injected events ignored) and always returns `CallNextHookEx` at once — no work, allocation or logging in the hook, so Windows' hook timeout is never hit. macOS: a listen-only `CGEventTapCreate(kCGHIDEventTap, …, kCGEventTapOptionListenOnly, keyDown|keyUp|flagsChanged)` on its own run-loop thread feeding the matcher; turning the switch on calls `CGPreflightListenEventAccess` and, when false, `CGRequestListenEventAccess` once (NeedsPermission on the row, with "Allow Dilla in System Settings → Privacy & Security → Input Monitoring"); denied gives Unsupported(PermissionDenied). A tap disabled by timeout (`kCGEventTapDisabledByTimeout`) is re-enabled. Rename the Step 1 mappers' outputs accordingly (vk on Windows, kVK on macOS, both without hotkey modifier flags).
- [ ] **Step 4: Manual check by Jonas on Windows (the #161 reporter's platform).** Mute toggles and PTT sends while a game or browser has focus. The macOS check is a headless build and tests only; a GUI check needs Jonas.
- [ ] **Step 5:** Commit.

### Task 16: Docs, review and PR (controller)

- [ ] **Step 1 (haiku):** `README.md`: the "Voice, rings and AFK" row (system-wide shortcuts with the switch; push to talk with any non-text key; the dock and chip behaviour) and the "Voice settings" row. Remove "Push to talk while another window has focus" from "not there yet". Add, if any remain: Wayland desktops without the GlobalShortcuts portal; a whole-screen share has sound only from a chosen app. `docs/user/voice.md` (§ Mute, deafen and push to talk: rebinding, the switch, Wayland's system dialog, "Sharing without sound" and Add sound), `docs/user/desktop.md` (Keyboard shortcuts §236, "Push to talk outside the window" §318). Leave issues untouched (no posts). The PR body says "Fixes #37, #161, #162" only if Jonas agrees.
- [ ] **Step 2:** `npm run docs:shots:desktop`, then `git status docs/user/screenshots`. Re-shot screenshots go into the commit. `npm run check:docs-shots` and `npm run check:docs` pass.
- [ ] **Step 3:** Whole-branch review (opus) against this plan and the spec, with the Review Focus list in hand. One fix wave.
- [ ] **Step 4:** `npm run ci:local -- --changed` is green. Delete `target/debug/incremental`. Push, open the PR (base `chore/open-source-ready` until it merges), and act on the first failing CI job at once.

### Task 17: GIF label and rounded corners (Jonas 2026-11-30)

Reported by Jonas: posted GIFs miss their "GIF" label top left, and bleed outside their rounded corners. Root cause (read-only diagnosis, both since #203): the badge is hidden while the GIF plays (`screens/attachments/mod.rs:286` `gif && moving.is_none()`); `RoundedPicture::prepaint` (`dilla-desktop-ui/src/picture.rs:170-181`) lays the `img` out taller than its box because GPUI's Img sets the picture's own aspect ratio, which taffy uses as a minimum height, so the rounded bottom corners fall below the card and the card's rectangular overflow cuts them square.

**Files:**
- Modify: `dilla-desktop/src/screens/attachments/mod.rs` (badge on every GIF card, playing or still, as the Signal prototype: 6/6 px inset, 9px/700, dark scrim), `dilla-desktop-ui/src/picture.rs` (pin `.aspect_ratio(box w / box h)` on the img in `RoundedPicture::prepaint`), `dilla-desktop-ui/src/components/attachments/card.rs` (a `debug_selector` on the badge; tests), `dilla-desktop-ui/src/components/attachments/video.rs:~361` and `lightbox.rs:~47` (the same pin where a bare `img().size_full()` can overflow), `docs/design/flows/04-conversation.md` (the badge rule)
- Test: `dilla-desktop-ui` unit tests in `card.rs`/`picture.rs`; `dilla-desktop/tests/attachments.rs`; new parity fixture `attachments/gif-tall` with a native golden and README row

- [ ] **Step 1: Failing tests.** `every_sprite_stays_inside_its_rounded_mask`: for a tall (portrait, e.g. 240×320) GIF playing and still, a tall PNG through `exact_cover`, and the fallback path, every painted sprite's bounds lie inside its content mask / the card box. `a_playing_gif_still_shows_its_label`: the badge's debug selector is present while the GIF animates. A parity check `gif_tall_corners_are_round`: pixels just outside the radius at the card's bottom corners are background.
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement as listed in Files. Keep `Cover` crops centred.
- [ ] **Step 4:** Bless the new golden and any rounded-picture golden that changes, look at each, update README rows. The tests pass.
- [ ] **Step 5:** Commit.
