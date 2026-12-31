# Voice room Implementation Plan: Members beside the stage, Edit sound, call chat

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A person on a voice stage can see who is in the server beside the call and drop a line of text to the people in it, and a sound can be renamed or given a new icon without adding it again.

**Architecture:** Three parts, each a release of its own if need be.
Part 1 (desktop only) lets the shell's one aside open beside a stage and makes the grid and the call bar answer to the stage's width.
Part 2 adds one sealed, signed edit per sound, which the host keeps beside the sound's reference and orders. The signed record never changes.
Part 3 carries a line of text as a third kind of the existing call-state message (upload class 6) in the call's own MLS group. The app holds the lines in memory only and drops them with the call.

**Tech Stack:** Rust, GPUI (`clients/desktop/dilla-desktop`, `dilla-desktop-ui`, `dilla-client`), the MLS core (`core/dilla-core`), Go (`internal/`), SQLite and PostgreSQL migrations.

**Spec:** the design return, `docs/design/voice-room-handoff/return-2026-12-25/canvas/*.dc.html` (start with `Spec-Rationale`, `Spec-Copy`, `Spec-Keyboard`, `Spec-Names`); the brief it answers, `docs/design/voice-room-handoff/README.md` (C1 to C12, Appendix A); the rulings in the README beside the return.

**The order stands** as ruled: Part 1, 2, 3. The code gives no reason to change it. Part 3 needs Part 1's title bar and stage aside. Part 2 needs neither, and may be built beside Part 1.

Paths used below:

- `D` = `clients/desktop/dilla-desktop/src`, `DT` = `clients/desktop/dilla-desktop/tests`
- `U` = `clients/desktop/dilla-desktop-ui/src/components`
- `C` = `clients/desktop/dilla-client/src`, `CT` = `clients/desktop/dilla-client/tests`
- `K` = `core/dilla-core/src`, `KT` = `core/dilla-core/tests`
- `F` = `clients/desktop/parity/fixtures`

Line numbers are those of `6333d6b63`, except where "mute-fix" is said (branch at `18f765096` plus its uncommitted work). Find the named item, not the number.

## What the design assumed, settled from the code

**1. Can the call's own group carry a line of text without a wire change? Yes, as kind 3 of the call state (class 6).**

| Question | Answer | Where |
|---|---|---|
| What carries messages in a call group today | Class 3 play, class 4 stop, class 6 call state: kind 1 share quality, kind 2 watched shares | `K/assets/call_state.rs`, `K/client/calls.rs:259` |
| What an older client does with kind 3 | Decrypts it, `decode_call_state` refuses the kind, the row is dropped in silence and the group goes on | `K/assets/call_state.rs:103` (`_ => Ok(None)`), `K/client/calls.rs:286` |
| What the host sees | Class 6 and a size. It never sees the kind. No route, migration or wire bump | `internal/ds/message.go:53`, `internal/api/soundgate.go:253` |
| Why not a class of its own (7) | Older clients refuse the frame, older hosts refuse the upload, the store's CHECK stops at 6. That is a forced wire 11 | `C/gateway/frames.rs:377-448`, `C/sync/timeline.rs:100`, `internal/ds/message.go:47`, migration 00071 |
| Can a late joiner read earlier lines | No. They join by a commit and hold keys only from that epoch on | `protocol/04` § Call state payload |
| Who gets it | Every device in the call group, so a person's second device in the call too. The sender's own row is not echoed: the sender adds its line itself | `K/client/calls.rs:259` |
| A removed person | The host refuses uploads from a leaf that is gone, and holds uploads while the removal is pending. They cannot read past the commit | `internal/ds/message.go` |
| A server-muted or deafened person | Still reads and writes. Mute is about sound | `protocol/02` § Upload class, class 6 |
| A person under a text timeout | **Could write today**: class 6 is exempt from timeouts. Task 3.2 closes this | `protocol/02` § Upload class, class 6 |
| Size | 1024 bytes of ciphertext, padded to steps of 256. That leaves about 650 bytes of text; this plan pins **640 bytes of UTF-8** | `internal/ds/classes.go:22`, `K/mls/config.rs:13` |
| Rate | 4 class-6 uploads per 10 s per device, shared with share quality and watching | `internal/api/soundgate.go:49-50` |

**What is gone when the call ends.** The guarantee is the epoch keys, not deletion on the host.

- Device database: the core stores ratchet state for a call group, never its plaintext. `call_group_forget` deletes the keys at the end of the call.
- Archive, shared history, search, fingerprints: text groups only. A call group is never read into them.
- Host: keeps the ciphertext rows of the closed group until every cursor has passed or 30 days. Nobody holds the keys any more.
- Desktop memory: goes only if we clear it. `VoiceState` is cleared field by field at leave (`C/features/voice.rs:1067-1080`) and at removal (`:1686-1695`). Task 3.3 adds the lines to both, and to a join.
- Logs and crash reports: carry codes. But `Debug` is derived on every type between the core and the state (`C/sync/timeline.rs:175-196`, `C/state/voice.rs`), so one `{:?}` would print a line. Task 3.3 gives the text a type whose `Debug` prints nothing.
- Preferences: the app's composers save drafts (`D/screens/composer.rs:665`, `D/screens/threads/view.rs:535`). The call composer must reuse neither.
- Not promised: what someone copied, a screenshot, or a changed app.

**2. Who signs a sound's record, and can a manager change someone else's?** The uploader's device signs it (`K/assets/record.rs`). Receivers keep the first valid record of an asset. So nobody can change a record in place, the uploader included.

- Order: nothing orders two edits today. The assets group could, but its snapshots carry records only, so an edit sent there is lost to the next joiner.
- **The server has to change.** The host keeps one edit per reference, checks who may write it, and refuses an edit made on an old version (`409`). This is a migration and two routes, not a wire bump: older clients never ask and keep showing the old name.
- What survives an edit: the asset id, the blob id, the clip, its key and its cached copy. Stars survive because their key is `soundboard.fav.<community>.<asset_id>` (`C/features/soundboard/mod.rs:155`).

**3. May the people in a call be listed while the roster fails to load? Yes.** They come from the voice list (`C/state/voice.rs:306`), which the host sends only to those who may view the channel (`internal/api/calls.go:741, 967, 1102`), and the sidebar shows them already. Nothing of the roster is shown, so C14 holds. The failure itself has no state today: a failed read is forgotten and asked again on the next draw, without a pause (`D/screens/members/mod.rs:278, 323`). Beside a live stage, which draws often, that becomes a stream of requests. Task 1.3 fixes it.

**4. The tiles' arithmetic is right, but today's paddings do not match it.** Every board's numbers follow from `stage = window − 56 − 244 − aside`, `body = stage − 28`. The code pads the stage 14 px **and** the grid 2 px (`D/screens/voice/mod.rs:129, 132`) and takes its percent from the padded width, so today's two-person tile is 402 px where the board draws 417, and two tiles beside Members at 900 px would be 166 instead of 168. Task 1.1 drops the 2 px and takes the percent from the stage. I ran the rule over stages of 300 to 2599 px, four heights and 1 to 30 people: no layout overflows its width, and none overflows its height without scrolling.

**The shortcuts are free.** Neither Ctrl/Cmd+Shift+P, Ctrl/Cmd+Shift+T nor F2 is bound in the app (all `keys.rs`), the native menus (`D/native/menus.rs:113-130`) or gpui-component 0.9.1. One catch: a person may have chosen one of them for Mute, Deafen or push to talk (Task 1.6).

## Global Constraints

- No new colour, radius, shadow or motion value. The aside opens and closes at once. Reduced motion: the speaking ring has no pulse.
- No lock, shield, badge or "private" mark in the chat or the list. Encryption is not mentioned. No watcher names in the member list (C12). No voice state for a channel the viewer cannot see. Nothing new in full screen or in the overlay.
- Copy is exactly `Spec-Copy`'s, in sentence case, plus the two strings under Deviations. Strings go in `clients/desktop/strings/*.ts`, then `node scripts/gen-gpui-strings.mjs`; read them with `t` / `tf`. `npm run check:copy` passes.
- Every new control has a role, a name from `Spec-Names`, a visible focus ring and a target of 24 px or more.
- Nothing logged or shown in `Debug` names a person, device, channel, sound, or a line of text. Codes only.
- The whole roster is never shown while roles are not read (C14).
- Older clients and older hosts keep working in every part: alpha.48 and newer against the new server, the new app against server 0.5.0 and newer. No wire bump.
- Builds, from the clone's root: `CARGO_TARGET_DIR=<the target folder the dispatch names> CARGO_BUILD_JOBS=2 nice -n 19 cargo … --locked`. Written below as `cargo …`.
- An implementer runs only the tests their task names. CI runs the rest.
- Before each commit: `cargo fmt --all --check` and `cargo clippy -p <touched crate> --all-targets --locked -- -D warnings`; for Go, `go vet ./internal/...` and `gofmt -l internal`.
- Git: `git add <paths>`, then `git commit -s --only <paths> -F <message file>` with the attribution trailers of the implementer's own session. No `add -A`, stash, amend, rebase, `--no-verify`.
- A picture's golden is blessed (`DILLA_PARITY_BLESS=1`) only after it was looked at beside its board.

## Built on "mute at once"

That branch lands first. Rebase onto it, then use these; do not read `state.voice.self_mute` / `self_deaf` for the own person anywhere new.

| Spot | Use |
|---|---|
| `voice::own_switches(w, &state, cx) -> MicAsk {muted, deafened, ptt_held}` (`voice/mod.rs`) | the own tile's spoken name (1.2), the own row's marks (1.3), the own items of the one person menu (1.5) |
| `call_bar(&state, own: MicAsk, channel, wide: bool, share)` | Task 1.1 replaces `wide: bool` by `BarStep` and leaves the rest |
| `shell.rs` `mic_and_deaf`, `set_mic`, `set_deaf`; `VoiceUi.asks` | untouched; 1.4 and 1.6 edit the same file, so take its version first |
| `session.rs` `follow_mute`, `MuteSwitch`, `hold_next_share` | not touched by any task here |
| test `an_ask_alone_redraws_the_panels` (`shell_parts.rs`) | must stay green after 1.3: an ask also redraws an open member list with the own row |

## Review Focus

1. **Someone who set Mute or push to talk to Ctrl+Shift+P opens Members instead, with their microphone still open.** Expected: their own choice wins. Task 1.6: `a_persons_own_chord_wins_over_members`.
2. **A call line outlives its call**: in a log, a preference, the next call's pane, or as a draft. Expected: gone everywhere on this device. Task 3.3: `the_lines_go_with_the_call`, `a_line_never_prints`; Task 3.4: `the_call_draft_is_never_saved`.
3. **Kick chosen from a tile with Members closed does nothing**, because the question is drawn only by the pane, and `members::choose` returns without a pane's context. Expected: the question opens. Task 1.5: `a_moderation_question_opens_from_a_tile_with_the_pane_closed`.
4. **A saved edit whose answer was lost is refused on "Try again" as changed by yourself.** Expected: it counts as saved. Task 2.4: `a_retry_of_an_edit_that_landed_is_saved`.
5. **Someone in a timeout who shares a screen**: after the host refuses their class 6, their app must not try again and again, and the share goes on. Task 3.2: `a_refusal_for_a_timeout_waits_for_its_end`.

## Order

| Task | Must follow | May run beside |
|---|---|---|
| 1.1 Grid and call bar by the stage's width | mute at once | 1.3, 2.x |
| 1.2 The tiles' keyboard route and names | 1.1 | 1.3, 2.x |
| 1.3 The member list: call section, marks, scroll, failure | mute at once | 1.1, 1.2, 2.x |
| 1.4 The aside beside the stage | 1.1, 1.2, 1.3 | 2.x |
| 1.5 One person menu, questions over the window | 1.4 | 2.x |
| 1.6 Ctrl+Shift+P | 1.4 | 1.5 |
| 1.7 Pictures, documents, release | 1.1 to 1.6 | 2.x |
| 2.1 Protocol text and the host | none | Part 1 |
| 2.2 Core: seal, check, lay over | 2.1's text | Part 1 |
| 2.3 Shared fields of the sound dialog | none | 2.1, 2.2, Part 1 |
| 2.4 Client | 2.1, 2.2 | 2.3 |
| 2.5 Edit sound dialog | 2.3, 2.4 | Part 1 |
| 2.6 Live tests, pictures, documents, release | 2.1 to 2.5 | none |
| 3.1 Protocol text and core kind 3 | none | Parts 1, 2 |
| 3.2 The host refuses class 6 under a timeout | none | 3.1 |
| 3.3 Client: lines, sending, forgetting | 3.1 | 3.2 |
| 3.4 The Chat pane | 1.4, 3.3 | none |
| 3.5 Ctrl+Shift+T and Mention | 1.5, 1.6, 3.4 | none |
| 3.6 Live tests, pictures, documents, release | 3.1 to 3.5, 3.7 | none |
| 3.7 The sidebar's number of people online | 1.3, 3.5; before 3.6's pictures | none |

1.1, 1.2, 1.4 all edit `voice/mod.rs` and take turns. Tasks 2.1, 2.2, 3.1, 3.2 and 3.3 change protocol, crypto or authorization: strongest model, and a key security review before the merge.

---

# Part 1: Members beside the stage (desktop only)

### Task 1.1: The grid and the call bar answer to the stage's width

**Why:** a pane beside the stage makes the window a poor measure. Today the grid has no height limit, so rows are cut off, and the call bar drops its words at a window of 1240 px whatever the stage has.

**Files:**
- Create: `D/screens/voice/grid.rs` (pure: no GPUI context)
- Modify: `D/screens/voice/mod.rs` (`STAGE_PAD` 129, `GRID_PAD` 132, `BAR_WORDS_MIN_W` 169, `VoiceUi` 342-496, `band` 4519, `stage` 4529-4884, focus layout 4697-4775, `tile` 5128, `call_bar` 7255, `bar_control`/`bar_button` 7149/7168)
- Modify: `D/screens/shell.rs` (`render_main` 1971, `log_width` 2016)
- Modify: `clients/desktop/strings/stage.ts`
- Test: unit tests in `grid.rs`; `DT/voice.rs`

**Interfaces:**

```rust
// D/screens/voice/grid.rs
pub struct GridFit { pub tile_w: f32, pub tile_h: f32, pub cols: usize, pub scrolls: bool }
/// `stage_w` is the stage's column; the body is `stage_w - 28` wide and `body_h` high.
pub fn fit_grid(stage_w: f32, body_h: f32, n: usize) -> GridFit;
/// The focused tile: min(body width, floor((body_h - 116) * 16 / 9)) wide. 116 is the strip (106) and its gap (10).
pub fn fit_focused(stage_w: f32, body_h: f32) -> (f32, f32);
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BarStep { Keycaps, Words, Glyphs }
pub fn bar_step(stage_w: f32) -> BarStep;      // >= 720, >= 600, below
pub fn bar_shows_place(stage_w: f32) -> bool;  // >= 440: the bar's left block
/// How many tiles lie wholly or partly under the body's lower edge.
pub fn below(fit: &GridFit, n: usize, scroll_y: f32, body_h: f32) -> usize;
// D/screens/voice/mod.rs
pub fn set_stage_width(w: WindowId, width: f32, cx: &mut App);   // called by render_main with log_width's value
```

- Produces for 1.2: `GridFit.cols` kept in `VoiceUi` as last drawn. For 1.4: `set_stage_width`.

**The rule of `fit_grid`** (the design's, not determined by a signature): percent and cap by count: up to 2 people 46 % and 560 px, up to 4 46 % and 420, more 31.5 % and 340; the percent is of `stage_w`. `t = min(cap, floor(stage_w * pct), body_w)`, `cols = clamp(floor((body_w + 10) / (t + 10)), 1, n)`, tile height = `t * 9 / 16` rounded half to even, 10 px gaps. If `t >= 160` and the rows fit `body_h`, done. Else try each column count `c` from 1 while `t_c = min(cap, floor((body_w - 10 (c - 1)) / c)) >= 160`, and keep the widest whose rows fit. If none fits, take the largest such `c` and scroll. A body narrower than 160 px has one column of its width.

- [ ] **Step 1: Write the failing unit tests in `grid.rs`**

`the_boards_sizes`: `fit_grid(stage_w, window_h - 180, n)` for each row:

| Board | stage_w | body_h | n | tile | cols | scrolls |
|---|---|---|---|---|---|---|
| Main | 907 | 720 | 2 | 417 × 235 | 2 | no |
| S-Eight | 907 | 720 | 8 | 285 × 160 | 3 | no |
| S-Paused | 799 | 720 | 5 | 251 × 141 | 2 | no |
| N-1239 | 939 | 620 | 5 | 295 × 166 | 3 | no |
| N-1240-Members | 707 | 620 | 5 | 222 × 125 | 2 | no |
| N-1240-Chat | 599 | 620 | 5 | 188 × 106 | 2 | no |
| N-1024 | 491 | 460 | 5 | 226 × 127 | 2 | no |
| N-900-Members | 375 | 420 | 8 | 168 × 94 | 2 | no |
| N-900-Closed | 600 | 420 | 8 | 184 × 104 | 3 | no |
| N-900-Twelve | 375 | 420 | 12 | 168 × 94 | 2 | yes |

`no_layout_overflows`: for `stage_w` 300 to 2600 in steps of 7, `body_h` in {200, 420, 640, 1000}, `n` 1 to 30: `cols * tile_w + (cols - 1) * 10 <= stage_w - 28`; and unless `scrolls`, the rows' height is at most `body_h`.
`the_focused_tile`: `fit_focused(799., 720.) == (771., 434.)`, `fit_focused(375., 420.) == (347., 195.)`.
`the_bar_s_steps`: 720 is `Keycaps`, 719 `Words`, 600 `Words`, 599 `Glyphs`; the place shows at 440 and not at 439.
`below_counts_the_hidden`: Twelve at `scroll_y` 0 gives 4, scrolled to the end gives 0.

- [ ] **Step 2: Run them**

Run: `cargo test -p dilla-desktop --lib voice::grid`
Expected: FAIL to compile, no module `grid`.

- [ ] **Step 3: Implement `grid.rs`; run Step 2's command again.** Expected: PASS.

- [ ] **Step 4: Write the failing window tests in `DT/voice.rs`**

- `the_grid_scrolls_when_160_px_tiles_do_not_fit`: twelve people, stage 375, window 600 high. The text "4 more below" is drawn and is not in the accessibility tree; after the last tile is selected by keyboard, its bounds lie inside the grid's bounds and the text is gone.
- `the_call_bar_follows_the_stage_not_the_window`: window 1239 wide, aside closed: "Mute" and its keycap are drawn. Window 1240 with a 341 px aside: no "Mute" text, the button still named "Mute"; "Leave" is drawn. Stage 375: the left block is gone, "Leave" is drawn.
- `the_topic_counts_people`: one person in the call on two devices: the stage's topic says "1 in voice" and the sidebar row says 1.

- [ ] **Step 5: Draw with it**

- Width: `render_main` hands over `log_width`'s value (window less rail, sidebar and aside, which is the stage's column) the way it calls `reactions::set_log_width`. Height: a `canvas` in the stage's body reports its laid-out height and asks for one more frame when it changed (pattern: `dm_grid_w`); the first frame uses window height − 180.
- Remove `GRID_PAD`, `band`, the test `the_grid_band_follows_the_tile_count` (8666) and `BAR_WORDS_MIN_W`.
- The grid is a scroll area with its own handle. `reveal_selected` (4912) serves it as it serves the strip. The "{n} more below" pill is hidden from the accessibility tree: every tile is already in it.
- Avatars: 64 px when the tile is 230 px wide or more, else 44; strip 40; focused 120, or 64 when the tile is under 260 px high. The corner statistic is left out under 150 px.
- `call_bar(…, wide: bool, …)` becomes `call_bar(…, step: BarStep, …)`; words show for `Keycaps` and `Words`, keycaps only for `Keycaps`. The share control grows while sharing (label 164 px or more): it follows the same step.
- The topic at 4808 counts devices. Use `voice::count` (2403), which counts people, as the sidebar does.

- [ ] **Step 6: Run**

Run: `cargo test -p dilla-desktop --lib voice` and `cargo test -p dilla-desktop --features automation --test voice -- the_grid_scrolls the_call_bar_follows the_topic_counts stage_tile_per_stream the_film_strip_scrolls add_sound_stays focus_never_fills`
Expected: PASS. Goldens with tiles fail until 1.7; list them in the report.

- [ ] **Step 7: Commit** `desktop: the stage's grid and call bar fit the stage, not the window, and a full grid scrolls`

---

### Task 1.2: The tiles are one tab stop with spoken names

**Why:** Tab cannot reach a tile, a person's tile has no role or name, and nothing shows the selection while a control has the focus (C1).

**Files:**
- Modify: `D/screens/voice/mod.rs` (`tile` 5128 and its share-only name 5562, `tile_tools` 5681, `stage_key` 4933, key handler 4829-4855, `strip_index` 4902, `toggle_tile_fullscreen` 803, `exit_tile_fullscreen` 833)
- Create: `D/screens/voice/tile_name.rs` (the spoken name, pure)
- Modify: `clients/desktop/strings/stage.ts`
- Test: `DT/voice.rs`, `DT/a11y.rs`, unit tests in `tile_name.rs`

**Interfaces:**
- Consumes: `GridFit.cols` (1.1), `voice::own_switches` (mute at once), `dilla_desktop_ui::roving::Roving`, `opens_context_menu`.
- Produces: `pub(super) fn tile_name(t: &TileSaid) -> String`, where `TileSaid` is `Person { name, marks: speaking/muted/deafened, playback_only, trust: Option<&str> }` or `Share { name, quality: Option<(u16, u8)>, watching: usize }`; `pub(super) fn step(from: usize, n: usize, cols: usize, key: &str) -> Option<usize>` (`cols == 0` is the strip); the tiles' `FocusHandle` in `VoiceUi.tiles_focus`, which 1.4 and 1.5 return focus to.

- [ ] **Step 1: Write the failing tests**

Unit: `a_tile_says_who_and_how`: "Mira, speaking", "Björn, muted", "Sam, muted, deafened" (both, as the board and the sidebar say it), "Glenn, playback only", and the trust word last. `a_share_tile_says_its_quality_and_watchers`: "Sam’s screen, 1080p 60 frames per second, 3 watching"; without a quality or watchers those parts are left out.
Unit: `arrows_go_by_column_and_row`: 8 tiles in 3 columns: right from 2 is 3; down from 1 is 4; down from 5 is 7 (the last row is short: its last tile); down from 7 is `None`; left from 0 is `None`; Home 0; End 7. The strip: up and down are `None`.
Window (`DT/voice.rs`):
- `tab_reaches_the_tiles_once`: from the stage's title bar, Tab lands on the selected tile, the next Tab on the call bar's Mute.
- `enter_focuses_a_tile_and_enter_again_returns`: the same tile keeps the keyboard focus in both places; after focusing, Tab goes Grid, full screen, then the strip.
- `escape_leaves_full_screen_then_the_focused_tile`: focus is on the same tile after each.
- `shift_f10_on_a_tile_opens_its_menu_under_it` and Escape returns to the tile.
`DT/a11y.rs`: `the_stage_s_groups_are_named`: a group "tiles", each tile a button; the strip is a group "other tiles".

- [ ] **Step 2: Run.** `cargo test -p dilla-desktop --lib voice::tile_name` and `cargo test -p dilla-desktop --features automation --test voice --test a11y -- tab_reaches enter_focuses escape_leaves shift_f10_on the_stage_s_groups`. Expected: FAIL.

- [ ] **Step 3: Implement.** The selected tile holds the one tab stop; the others are not stops. `stage_key`'s plus-one and minus-one walk goes. Keep a click's behaviour. The focus ring is drawn on the tile; the ring for speaking stays on the avatar or edge as today, so both can show. The own tile's muted and deafened come from `own_switches`.

- [ ] **Step 4: Run Step 2 again, with** `an_arrow_selection_reveals_its_strip_tile a_tile_s_full_screen_shows_only_it`. Expected: PASS.

- [ ] **Step 5: Commit** `desktop: the stage's tiles take the keyboard as one stop, and say who and how`

---

### Task 1.3: The member list knows the call, scrolls, and says when it failed

**Files:**
- Modify: `U/members/mod.rs` (`ListMember` 41, `ListGroup`, `GroupKind`, row 290ff, body 538)
- Modify: `U/voice/mod.rs` (the marks, moved here)
- Modify: `D/screens/voice/mod.rs` (`person_glyphs` 2235, `moderator_marker` 2222/2281, `state_glyph` 2268, `person_row` 3684, `live_tag` 3798: now callers)
- Modify: `D/screens/members/mod.rs` (`groups` 425, `header_count` 415, `ensure_loaded` 278, `read_failed` 323, `list_with_overlays` 545, `pane` 1713)
- Modify: `D/fixture/members.rs`, `D/automation.rs` (a "people read fails" switch for the pictures), `clients/desktop/strings/members.ts`
- Test: unit tests in both `members` modules, `DT/members.rs`

**Interfaces:**

```rust
// U/voice: one drawing of a person's voice marks, for the sidebar row, the tile and the member row
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct PersonMarks { pub muted: bool, pub deafened: bool, pub mute_by_moderator: bool,
                         pub deafen_by_moderator: bool, pub live: bool, pub speaking: bool }
pub fn person_marks(m: &PersonMarks) -> AnyElement;
// U/members
pub enum GroupKind { Voice, Role, Online, Offline, Bots }
// ListMember gains:  pub voice: Option<PersonMarks>, pub in_channel: Option<SharedString>
impl MemberList { pub fn trouble(self, retry: Option<ClickHandler>) -> Self }   // Some: the alert and its button
// D/screens/members
pub(super) fn groups_beside(state: &AppState, channel: &Channel, own: MicAsk) -> (Vec<ListGroup>, Roster);
pub(super) enum Roster { Read, Loading, Failed }
```

- [ ] **Step 1: Write the failing unit tests** in `D/screens/members/mod.rs`:

- `the_call_comes_first_and_nobody_twice`: Mira and Ada in Lounge: the first group is `Voice`, title `in Lounge`, members in the sidebar's order; neither is in any later group; an emptied group is not returned; Glenn (a Bot in the call) is in `Voice` and there is no `Bots` group.
- `an_empty_call_has_no_section`.
- `someone_in_another_channel_says_where`: Björn's `in_channel` is `Some("Upstairs")`; for a channel the viewer cannot see it is `None`.
- `the_roster_failing_keeps_the_call`: people read failed: exactly the `Voice` group, `Roster::Failed`. Roles not read yet: the `Voice` group, `Roster::Loading`, and no other name (C14).
- `an_unread_roster_gives_no_count`: `header_count` beside a stage is `None` until the channel's viewers are known; today it falls back to the whole roster.
- `a_failed_read_waits_before_the_next`: with the test clock, a failing read is asked at 0 s and then not again on 100 draws; again after 5, 10, 20, 40 and then every 60 s; "Try again" asks at once; a success clears it.

- [ ] **Step 2: Run** `cargo test -p dilla-desktop --lib members`. Expected: FAIL.

- [ ] **Step 3: Implement.**
- Names in the `Voice` group come from the people already known; for someone the roster does not name, use `voice::name_of` (2156) as the sidebar does.
- The failure is kept per community beside the read's `asked` mark. The timer asks again and redraws; drawing never asks after a failure. Pattern: `bans_error` and `retry_bans`.
- The body scrolls under a fixed head (today a long list is cut off at 538), keeps the keyboard's row in view, and stays one tab stop.
- Row: 44 px, name and status on one line each with "…", the full name in a tooltip. The spoken name is `Spec-Names`'s: "{name}, {status}", then ", in {channel}", ", speaking", ", muted" or ", muted by a moderator", ", deafened", ", sharing". The speaker glyph stands at the right for `in_channel`.
- Trouble: "Couldn’t load the rest of the server." "Dilla keeps trying." and the button "Try again", as an alert announced once per failure, not per retry.
- Duplication removed: the three drawings of the marks become `person_marks`.

- [ ] **Step 4: Window tests in `DT/members.rs`**: `a_long_list_scrolls_under_its_head` (60 members, the last row reached with End lies inside the body); `try_again_reads_at_once`. In `shell_parts.rs`: `a_talking_call_does_not_redraw_the_list`: 60 meter frames with no change of speaker leave `redraws::Panel::Members` where it was; a change of speaker adds one.

- [ ] **Step 5: Run** `cargo test -p dilla-desktop --lib members`, `cargo test -p dilla-desktop --lib shell_parts`, `cargo test -p dilla-desktop --features automation --test members -- a_long_list try_again`. Expected: PASS.

- [ ] **Step 6: Commit** `desktop: the member list shows the call first, scrolls, and says when the server's list did not load`

---

### Task 1.4: The aside beside the stage

**Files:**
- Modify: `D/screens/shell.rs` (`aside` 231, `aside_default` 1086, `panes` 1106, `toggle_aside` 1177, `render_main` 1971 with the voice branch 2001-2007, aside column 2261, splitter 2275, render 2405)
- Modify: `D/screens/header.rs` (`AsideKind`, the Threads and Members buttons), `D/slots.rs` (`aside`)
- Modify: `D/screens/voice/mod.rs` (`stage_title` 1018), `D/screens/members/mod.rs` (`MembersUi.open` 166-180, `toggle_pane` 1752, `open_pane` 1763, `is_open` 243)
- Modify: `U/shell/bar_button.rs` (nothing but a new use), strings
- Test: `DT/shell.rs`, `DT/a11y.rs`, unit tests in `shell.rs`

**Interfaces:**
- Consumes: `set_stage_width` (1.1), `VoiceUi.tiles_focus` (1.2), `groups_beside` (1.3).
- Produces:

```rust
// D/screens/header.rs: the title bar's right-hand buttons, one function for the text channel and the stage
pub fn aside_buttons(buttons: Vec<AsideButton>, …) -> AnyElement;
pub struct AsideButton { pub kind: AsideKind, pub label: Option<SharedString>, pub name: SharedString,
                         pub pressed: bool, pub focus: FocusHandle }
pub enum AsideKind { Threads, Members }          // 3.4 adds Chat
// D/screens/shell.rs: the stage's own state, per window; None is closed, the default
stage_aside: Option<AsideKind>,
fn close_stage_aside(&mut self, why: Closed, window, cx);   enum Closed { Button, Narrow, Left }
```

- [ ] **Step 1: Write the failing tests** (`DT/shell.rs`)

- `the_stage_starts_with_its_aside_closed`, even when the text channel's Members is open; going back to the text channel finds it open; each keeps its own state.
- `members_opens_beside_the_stage_and_gives_the_focus_back`: click Members: the list has the focus on its first row; choose row 3, close, open: row 3. Closing returns to the control that had the focus before; if that is gone, to the Members button.
- `under_1024_the_aside_closes_itself_once`: window 1240, Members open, resize to 1000: closed, "Members closed" announced politely once, the focus (which was in the list) is on the Members button. Open by hand at 1000: stays open while resizing to 950. Resize to 1100 and back to 1000: closes again (one close per crossing).
- `a_narrow_window_does_not_close_an_open_question`: with a moderation question open, the close waits until it is answered.
- `the_aside_stays_when_a_tile_takes_the_focus_and_goes_in_full_screen`: Escape from full screen brings the aside back as it was.
- `escape_in_the_stage_s_aside_moves_to_its_button` and leaves the pane open; a second Escape does nothing.
- `the_splitter_is_there_from_1024`.

`DT/a11y.rs`: `the_aside_is_named`: the complementary region is named "members" (today it has no name).

- [ ] **Step 2: Run** `cargo test -p dilla-desktop --features automation --test shell --test a11y -- the_stage_starts members_opens_beside under_1024 a_narrow_window the_aside_stays escape_in_the_stage the_splitter_is the_aside_is_named`. Expected: FAIL.

- [ ] **Step 3: Implement.**
- The voice branch at 2001 stops answering `None` and answers `stage_aside`. The two panes share the one stored width per kind, as today (Members 232, 224 to 448).
- The Members button shows the people glyph and the count, named "Members, {n}". While `header_count` is `None` it shows the glyph alone, named "Members".
- The preview of a call one has not joined is a stage: it has the button, and the "in {channel}" section when people are there.
- The AFK page keeps its bare title bar. No board draws it.
- `Left` (the person leaves the call) keeps the aside as it is; focus goes to "join voice" as today.

- [ ] **Step 4: Run Step 2 again, then** `cargo test -p dilla-desktop --features automation --test shell --test threads`. Expected: PASS.

- [ ] **Step 5: Commit** `desktop: Members opens beside a voice stage`

---

### Task 1.5: One person menu, and its questions over the window

**Why:** two builders make two menus for the same person (`voice/menu.rs:422`, `members/mod.rs:1239`), with two `choose` functions. A tile's menu has no Warn, Text timeout, Kick, Ban or Edit roles. Their questions are drawn only by the members pane (`members/mod.rs:614-619`) or by Server settings (`members/pages.rs:127-130`), and `members::choose` returns when no pane has set its context.

**Files:**
- Create: `D/screens/person_menu.rs` (the items and what they do)
- Modify: `D/screens/voice/menu.rs` (318-820: keeps the volume head and the overlay), `D/screens/members/mod.rs` (`person_menu` 1239, `person_menu_select` 1309, `menu_overlay` 1337, `choose` 983, `dialog_overlay` 1546), `D/screens/members/pages.rs`, `D/screens/messages/mod.rs` (`overlays` 136)
- Test: unit tests in `person_menu.rs`, `DT/voice.rs`, `DT/members.rs`

**Interfaces:**

```rust
pub enum From { Stage, Sidebar, Members, Settings }
pub struct PersonAt { pub user: UserId, pub from: From, pub in_call: Option<(ChannelId, DeviceId)>, pub mention: bool }
pub fn items(ctx: &SlotCx, community: CommunityId, at: &PersonAt, own: MicAsk) -> Option<Vec<MenuItem>>;
pub fn choose(w: WindowId, ctx: &SlotCx, community: CommunityId, at: &PersonAt, id: &str, window: &mut Window, cx: &mut App);
// members: the questions, once per window, like floating_card
pub fn floating_question(window: &mut Window, cx: &mut App) -> Option<AnyElement>;
```

- [ ] **Step 1: Write the failing tests**

Unit `the_menu_by_who_asks` (labels in order; `—` is a rule):
- Member, someone in the call: User volume (head), Profile, Message, Mute for me, Copy username, Block.
- Moderator: the same, then — Server mute, Server deafen, Move to, Disconnect, Warn member, Text timeout, Kick.
- Owner: Edit roles after Copy username, and Ban last.
- Someone not in a call: Profile, Message, Copy username, Block (and the moderation items the viewer holds).
- Oneself: Mute, Deafen, Profile, — MOVE TO with the rooms, Leave voice.
- `the_same_person_has_the_same_items_from_every_place`: Stage, Sidebar and Members give equal lists.
- `mention_is_left_out_beside_a_stage`: until Part 3 there is no composer there.
- `items_follow_permission_and_rank`: port `menu_offers_moderation_only_with_the_permission_and_rank` (`DT/voice.rs:1977`) for all three places.

Window: `a_moderation_question_opens_from_a_tile_with_the_pane_closed`: a new window that never drew Members: Kick from a tile opens the question, its first control has the focus, Escape returns to the tile. `a_row_beside_the_stage_moves_a_person`: Move to from a member row moves them. `the_question_is_drawn_once`: with Members open and a question open there is one dialog in the tree; the same in Server settings.

- [ ] **Step 2: Run** `cargo test -p dilla-desktop --lib person_menu` and `cargo test -p dilla-desktop --features automation --test voice --test members -- a_moderation_question a_row_beside the_question_is`. Expected: FAIL.

- [ ] **Step 3: Implement.** The head reads "@name · in {channel}". A moderator's lock stands in place of the state's word, as `States-Menus` draws it. The volume slider shows for anyone in the viewer's own call who is not the viewer. The card's buttons go through the same `choose`. Remove both old builders; Server settings keeps its short labels (`settingsRedesign.members.menu.*`).

- [ ] **Step 4: Run Step 2 again with** `menu_offers the_owner_fixture a_moderator_fixture`. Expected: PASS.

- [ ] **Step 5: Commit** `desktop: one person menu for the tile, the sidebar and the member list`

---

### Task 1.6: Ctrl+Shift+P

**Files:**
- Modify: `D/screens/shell/keys.rs` (60-90), `D/screens/shell.rs`, `D/screens/user_settings/keys.rs` (`SHORTCUTS`), `D/screens/voice/keys.rs` (a read of the bound chords), strings
- Test: `DT/shell.rs`, `DT/user_settings.rs` (`keyboard_table_follows_the_registered_bindings` 446)

**Interfaces:** Produces `fn chord_is_taken(w: WindowId, chord: &str, cx: &App) -> bool` in `voice/keys.rs`, which 3.5 uses for Ctrl+Shift+T.

- [ ] **Step 1: Write the failing tests**

- `ctrl_shift_p_opens_and_closes_members`: in a text channel and on a stage, with the focus rules of 1.4. Also from inside a composer. Nothing outside a server. Nothing while a dialog is open. One press held down toggles once.
- `a_persons_own_chord_wins_over_members`: Mute bound to Ctrl+Shift+P: the press mutes and Members stays closed. The same for Deafen. Push to talk on Ctrl+Shift+P: the hold opens the microphone, the release closes it, Members stays closed.
- `the_settings_page_refuses_ctrl_shift_p_for_mute`: `check_chord` names Members as the user.
- In `keyboard_table_follows_the_registered_bindings`: the new row names `dilla_shell::ToggleMembers`.

- [ ] **Step 2: Run** `cargo test -p dilla-desktop --features automation,test-hooks --lib -- ctrl_shift_p a_persons_own_chord a_key_they_have a_shortcut_that`. Expected: FAIL.

- [ ] **Step 3: Implement.** Bind `ctrl-shift-p` and `cmd-shift-p` in the `Shell` context, as `ctrl-shift-enter` has both; macOS prints ⌘. The shell's context is deeper than Mute's (bound with no context, `voice/keys.rs:176`), so it would win: when `chord_is_taken`, the action does nothing and calls `cx.propagate()`. Use `RepeatLatch` for a held key. The row in Settings reads "Show or hide members".

- [ ] **Step 4: Run Step 2 again.** Expected: PASS. **Step 5: Commit** `desktop: Ctrl+Shift+P shows or hides the members`

---

### Task 1.7: Pictures, documents and the release of Part 1

**Files:**
- The return already lies in `docs/design/voice-room-handoff/return-2026-12-25/`; its README gets a line for what shipped where
- Create: `F/voice/stage-members.json`, `stage-eight-members.json`, `stage-paused-eight.json`, `stage-900.json`, `stage-900-twelve.json`, `stage-members-states.json`
- Modify: goldens under `clients/desktop/parity/references/linux/native/`; tests in `DT/voice.rs`, `DT/members.rs`
- Modify: `README.md` (89 Members, 92 Voice), `docs/user/voice.md` (§ The stage, keyboard), the keyboard list, `docs/user/screenshots/manifest.json` and its pictures; `docs/releases/drafts/desktop/voice-members.md`

- [ ] **Step 0, before any picture is replaced:** In `share-badge-strip` the tile's name stands one device pixel lower than in the stored picture, and seven more pictures differ in the same way. Prove where that comes from: draw `native_share_badge_strip` at the commit before 1.2 and at 1.2, and compare the two. If it is not 1.2's caption, it is a fault to mend, not a picture to accept.
- [ ] **Step 1:** Add the picture tests of the table under Pictures marked 1.7. Shoot, compare each with its board, bless. Look again at every golden 1.1 changed (`native_voice_stage_wrap`, `native_voice_stage_paused`, `native_voice_tile_states`, `parity_music_stage_bar`, the group stages).
- [ ] **Step 2:** `docs/user/voice.md`: Members beside the stage, what the first section is, the list's marks, the narrow window, the scrolling grid, the keyboard on tiles (a table), Ctrl+Shift+P, the full person menu. Re-shoot with `npm run docs:shots:desktop voice-stage-group.png voice-dock.png members-profile-card-native.png` and add `voice-stage-members.png`.
- [ ] **Step 3:** Release note, one bullet each: Members beside a call; the grid and the call bar fit the room they have; tiles by keyboard; one person menu; the member list scrolls and says when it could not load. "Works with server v0.5.0 and newer. No wire change."
- [ ] **Step 4:** Run `npm run check:copy`, `npm run check:docs-shots`, `npm run check:release-notes`. Expected: no findings.
- [ ] **Step 5: Commit** `docs: members beside the stage`

---

# Part 2: Edit sound

### Task 2.1: The protocol's text and the host

**Files:**
- Modify: `protocol/04-envelope-and-franking.md` (§ Asset envelope 293-540: a new "Asset edit" section), `protocol/09-*.md` (§ Server assets), `protocol/07-versioning.md` (one row: "Additive (asset edits, migration 00072; no version bump)"), `protocol/socket-routes.json`; `protocol/02` § Errors (`E_CONFLICT` also answers an edit), `protocol/08` § Residual trust
- Create: `internal/store/{sqlite,postgres}/migrations/00072_asset_edits.sql`, `internal/store/{sqlite,postgres}/schema/065_asset_edits.sql`
- Create: `internal/api/assetedits.go`; modify `internal/api/assets.go` (`Register` 92), `internal/store/store.go` (151ff), both stores and their queries (`internal/store/postgres/pgdb` is generated by sqlc), `internal/store/dump.go`
- Test: `internal/api/assetedits_test.go`, `internal/store/asset_edits_migration_test.go`, `internal/store/community_blob_refs_test.go`

**Interfaces:**

Table `community_asset_edits`: `community_id`, `blob_id`, `rev` (1 or more), `editor_user`, `editor_device`, `edited_at` (ms), `sealed` (1 to 512 bytes); primary key `(community_id, blob_id)` (take the next free migration number if 00072 is gone by then), a foreign key to `community_blob_refs` with `ON DELETE CASCADE`. No foreign key on the editor, as the reference has none on its uploader.

```
PUT /v1/communities/{id}/assets/{blob_id}/edit   (HTTP, like confirm and delete)
  body [base_rev(uint), sealed(bstr)]            base_rev 0: no edit yet
  200 [rev]                                      rev = base_rev + 1
  403 E_FORBIDDEN     not the uploader and no Manage sounds; under a timeout
  404 E_NOT_FOUND     no such community for this person, a Bot, no such confirmed reference (judged before 403)
  409 E_CONFLICT      base_rev is not the stored one
  400 E_INVALID_REQUEST  a reference of kind 1 or 3    413 E_TOO_LARGE  sealed over 512 bytes
  429 E_RATE_LIMITED  past 20 a minute per user
GET /v1/communities/{id}/asset-edits?kind=0      (socket route)
  200 [[blob_id, rev, editor_user, editor_device, edited_ts, sealed], …]   in blob_id order; edited_ts in seconds, as created_ts
```

```go
type AssetEdit struct { Community id.ID; Blob [32]byte; Rev uint64; EditorUser, EditorDevice id.ID; EditedAt int64; Sealed []byte }
// PutAssetEdit writes rev base+1 if the stored rev is base, else ErrConflict.
PutAssetEdit(ctx context.Context, e AssetEdit, base uint64) (rev uint64, err error)
ListAssetEdits(ctx context.Context, community id.ID, kind uint8) ([]AssetEdit, error)
```

- [ ] **Step 1: Write the protocol text.** It fixes:
  - `sealed = nonce(12) ‖ AES-256-GCM(k, nonce, plaintext, aad)`, `k = HKDF-SHA256(ikm = the record's key, info = "dilla asset edit v1" ‖ asset_id, 32)`, `aad = "dilla asset edit v1" ‖ community_id ‖ asset_id ‖ rev as 8 bytes big-endian`. A derived key, because the record's own key has already sealed the clip.
  - `plaintext = [name, icon, sig]` as deterministic CBOR, padded with zeros after its own length to 256 bytes, so the length does not tell the name's.
  - `sig` = Ed25519 by the editor's device over `["dilla asset edit v1", community_id, asset_id, rev, name, icon, editor_device]`.
  - A receiver takes an edit only if: it decrypts; the name and icon pass the record's own rules (24 characters, 32 bytes); `sig` verifies under a key of `editor_device` that was listed at `edited_ts` and not revoked (the record's rule, `key_verdict`); `rev` is 1 to 2^63 - 1; `sealed` is 284 bytes and the padding is zeros. `editor_device` is looked up in the validated list of `editor_user`, which the signature does not name.
  - **The host's list is the current state.** A list read whole replaces what the device held, whatever the `rev` was before, so that a restored host and its members agree: a sound without an edit in it shows its record's name, and an edit that does not open or verify leaves the last one that did, else the record's name. `rev` orders edits at the host and is bound into the bytes; it is no high-water mark at the receiver.
  - The edit replaces the name and icon **shown**. The record, its signature and every snapshot stay as they were.
  - Who may edit is the host's rule, as for an add. What the host can still do: withhold an edit, show an older one again, or show two members different ones. With its help a former member who kept the sound's key, or a member without Manage sounds, can also set a name. It can make none by itself. `08` § Residual trust says the same.
- [ ] **Step 2: Write the failing Go tests**: `TestAssetEditByUploader`, `TestAssetEditByManageSoundsHolder`, `TestAssetEditRefusedForOthers` (403, nothing stored), `TestAssetEditRefusedTimedOut`, `TestAssetEditRefusedFromBot` (404, the rule of all asset routes), `TestAssetEditConflict` (two editors at base 0: one 200 `[1]`, one 409; the stored bytes are the first's), `TestAssetEditUnderConcurrency` (16 at once: one 200), `TestAssetEditOnlyConfirmedSounds`, `TestAssetEditTooLarge`, `TestAssetEditGoesWithItsReference`, `TestAssetEditSurvivesItsEditor` (account deleted), `TestAssetEditsListNonMember404`, `TestAssetEditTellsTheCommunity` (op 54 once), `TestAssetEditAudit` (`sound.edit`, like `sound.delete` naming the actor and the uploader and no id; the audit log is the host's, the app's Moderation log does not show it), `TestAssetEditRoutesLogNoIds`. Store: the migration runs up on a 00071 database with references in it, on both engines, and a dump and restore keeps the edits.
- [ ] **Step 3: Run** `go test ./internal/api -run AssetEdit` and `go test ./internal/store -run 'AssetEdit|MigrationSequence|Dump'`. Expected: FAIL.
- [ ] **Step 4: Implement.** Permission as `delete` decides it (`assets.go:590`), except that a timed-out person is refused as in `addGate` (173). The community's lock is taken as in `putRef`, so the rev check and the write are one.
- [ ] **Step 5: Run Step 3 again, then** `npm run check:docs`, `npm run check:socket-routes`, `npm run check:log-privacy`. Expected: PASS.
- [ ] **Step 6: Commit** `server: a sound's name and icon can be edited, one version at a time`

---

### Task 2.2: The core seals, checks and lays an edit over the record

**Files:**
- Create: `K/assets/edit.rs` (codec, seal, open, signature)
- Modify: `K/client/assets.rs` (`ASSETS_SCHEMA` 78, `key_verdict` 247, `asset_prepare_sound` 1288, `assets_catalog` 1550), `packages/protocol-vectors/src/assets.ts` (writes `protocol/vectors/assets.json`)
- Modify: `C/features/soundboard/mod.rs` (`catalog_rows`: 11 elements become 13; keeps the crates compiling)
- Test: unit tests in `edit.rs`, `KT/client_assets_edits.rs` (new), the assets vector suite

**Interfaces:**

```rust
/// `[rev, sealed]`: the body's parts for base_rev + 1. E_ASSET_META for a bad name or icon, E_ASSET_NAME_TAKEN when
/// another sound shows that name, E_CORE_NOT_FOUND without the record.
pub fn asset_prepare_edit(&mut self, community: &[u8; 16], asset_id: &[u8; 16], base_rev: u64, name: &str, icon: &str)
    -> Result<Vec<u8>, ClientError>;
/// Takes the raw answer of GET asset-edits: `[changed(0|1), needs_history_users]`.
pub fn asset_edits_ingest(&mut self, community: &[u8; 16], list: &[u8], now_ms: u64) -> Result<Vec<u8>, ClientError>;
// assets_catalog rows gain: 11 edit_rev(uint, 0 for none), 12 editor_user(bstr16 | null)
```

- [ ] **Step 1: Write the failing tests**
- `an_edit_round_trips` and `an_edit_is_bound_to_its_place`: opening with another community, asset, rev or key fails; one changed byte of the signature fails.
- `an_edit_changes_what_is_shown_and_nothing_else`: the catalog row has the new name and icon; asset id, blob id, key, nonce, size, duration, uploader and order are the same; **a snapshot sent after it carries the original record byte for byte**, and a joiner accepts it.
- `an_edit_before_its_record_waits`: the list is ingested first, the record arrives later, the name is the edited one.
- `a_parked_forgery_does_not_use_up_the_row`: the list is ingested, then a forged record for the same blob is parked, then the real record is accepted: the edited name shows, with no new list.
- `a_row_out_of_range_is_not_stored`: a `sealed` of 285 bytes and one of 1 MiB for a sound without a record, a `rev` of 0 and an `edited_ts` of 0 and of 2^63: the answer is taken, its other rows are judged, and the store holds nothing of those bytes; when the record arrives, its own name shows.
- `the_list_read_last_is_what_is_shown`: rev 5, then a list with rev 3 (a restored host): 3's name shows; then a list without the sound: the record's name. `a_bad_edit_leaves_the_last_good_one`: rev 1 good, rev 2 with a wrong signature: 1's name stays; on a device that never had 1, the record's. The same after the store is closed and opened again.
- `a_restored_list_forgets_the_taken_edit`: rev 1 is taken, then a list without the sound (a restored host), then in one case an edit that is refused and in the other one that waits for its editor's history: both show the record's name, not rev 1's.
- `an_edit_by_an_unlisted_or_revoked_device_is_not_taken`; an editor whose history is missing is in `needs_history_users`, and the edit shows once `asset_history_ingest` ran.
- `the_name_check_sees_edited_names`: a sound renamed from "airhorn" frees "airhorn" and takes "rimshot", for a new sound and for an edit; an edit may keep its own name (a new icon alone).
- `two_sounds_edited_to_one_name_get_a_suffix`: " (2)" as today.
- `a_removed_reference_drops_its_edit`, and its kept row: the same bytes added again show the record's name until a list is read.
- [ ] **Step 2: Run** `cargo test -p dilla-core --test client_assets_edits` and `cargo test -p dilla-core --lib assets::edit`. Expected: FAIL.
- [ ] **Step 3: Implement.** An additive table beside `ASSETS_SCHEMA`'s. The edit is laid over in the read paths only (`assets_catalog`, the name check), never in `catalog_entries`, which feeds snapshots. Split the signature check out of `key_verdict` so that a record and an edit share the listing rule. Regenerate vectors with `npm run vectors`: one accept, and rejects for a wrong rev, a wrong signer and a 25-character name.
- [ ] **Step 4: Run Step 2 again and** `cargo test -p dilla-core --test vectors_native`. Expected: PASS.
- [ ] **Step 5: Commit** `core: a sound's edit is sealed, signed and shown over its record`

---

### Task 2.3: The add dialog's fields become one shared part

**Files:**
- Create: `D/screens/soundboard/fields.rs`
- Modify: `D/screens/soundboard/add.rs` (`taken` 176, `icon_next` 573, `set_icon_open` 587, `trim_step` 845, `icon_popover` 1135)
- Test: `DT/soundboard.rs` (existing tests stay as they are)

**Interfaces:**

```rust
pub(super) struct SoundFields { /* the name's InputState, the icon, the popover, their focus handles */ }
impl SoundFields {
    pub fn new(name: &str, icon: &str, window: &mut Window, cx: &mut App) -> Self;
    pub fn name(&self, cx: &App) -> String;             // trimmed, NFC
    pub fn icon(&self) -> &str;
    pub fn problem(&self, catalog: &Catalog, except: Option<AssetId>, cx: &App) -> Option<NameProblem>;
    pub fn set_enabled(&mut self, on: bool, cx: &mut App);
    pub fn draw(&mut self, w: WindowId, window: &mut Window, cx: &mut App) -> AnyElement;
}
pub(super) enum NameProblem { Empty, TooLong, Taken }
```

- [ ] **Step 1:** Unit test `a_name_is_not_taken_by_itself`: with `except` the sound itself is skipped, case and NFC folded; without it, `Taken`. And `the_counter_warns_at_24`: 24 of 24 is `warn`, 25 is `danger`. Run `cargo test -p dilla-desktop --lib soundboard::fields`. Expected: FAIL.
- [ ] **Step 2:** Move the code; the add dialog calls it. Run Step 1's command and `cargo test -p dilla-desktop --features automation --test soundboard`. Expected: PASS, with no change to the add tests except the counter's colour at 24.
- [ ] **Step 3: Commit** `desktop: the sound dialog's name and icon are one part`

---

### Task 2.4: The client saves an edit

**Files:**
- Modify: `C/sync/api.rs` (796-890), `C/features/soundboard/mod.rs` (`Soundboard` 1065-1090, `refresh_list` 1638, `reconcile_catalog` 1809), `C/state/soundboard.rs`, `K/client/assets.rs` (the remove hint 858 also names its asset and sender) with `C/sync` (`AssetsApply`)
- Test: unit tests in the module, `CT/soundboard.rs`

**Interfaces:**

```rust
impl Soundboard {
    /// Refreshes the lists, prepares, PUTs, lays the edit in and publishes. Never queued.
    pub async fn edit(&self, community: CommunityId, asset: AssetId, base_rev: u64, name: String, icon: String) -> Result<(), EditError>;
}
pub enum EditError { NameTaken, Offline, Forbidden, Removed { by: Option<UserId> }, Changed { by: Option<UserId> }, Other }
// SoundEntry gains: edit_rev: u64, editor: Option<UserId>      Catalog gains: editable: bool (the host has the route)
```

- [ ] **Step 1: Write the failing tests** (`CT/soundboard.rs`, a real host, `#[ignore]`d live tests as the others there)
- `an_edit_reaches_the_other_client_and_keeps_its_star_and_clip`: Ada adds, Mira stars; Ada edits; Mira sees the new name, still starred, still cached, with no second download.
- `a_manager_edits_someone_elses_sound`, and `a_member_without_the_right_is_refused` → `Forbidden`.
- `a_joiner_after_an_edit_sees_the_new_name`.
- `two_edits_at_once_leave_one_and_tell_the_other`: both at rev 0: one `Ok`, one `Changed { by: Some(first) }`, and the second's catalog already holds the first's version.
- `a_retry_of_an_edit_that_landed_is_saved`: the answer is dropped after the host stored it; the second call gets 409, reads the list, finds its own device's edit with the same name and icon, and answers `Ok`.
- `an_edit_offline_is_not_queued`: `Offline`; after reconnecting nothing is sent.
- `an_edit_of_a_removed_sound_says_who`: the reference is gone and the remove hint came: `by: Some(remover)`; without the hint `by: None`. A hint for a reference that is still there names nobody.
Unit: `an_older_host_has_no_edits`: 404 with no body on the list route gives `editable == false`, one log line, and the sounds load as before.
- [ ] **Step 2: Run** `cargo test -p dilla-client --test soundboard -- --ignored an_edit a_manager two_edits a_retry a_joiner_after a_member_without`. Expected: FAIL.
- [ ] **Step 3: Implement.** `refresh_list` reads the edits after the kind-0 list was ingested, one read at a time: an answer asked for earlier never replaces a later one. `base_rev` is the listed one, also when that edit did not open. It never fails the sounds: an unread edit list leaves the old names. `edit` refreshes first, so a name taken a moment ago is found here (`NameTaken`): the host cannot see names.
- [ ] **Step 4: Run Step 2 again. Expected: PASS. Step 5: Commit** `dilla-client: a sound can be renamed and given a new icon`

---

### Task 2.5: Edit sound

**Files:**
- Create: `D/screens/soundboard/edit.rs`
- Modify: `D/screens/soundboard/{mod,picker,add}.rs` (`can_remove` 267, `TileMenu` 50, `on_grid_key` 412, `tile_menu` 1071, `overlay` 1243, `Op` and `TestSounds` 275-325), `clients/desktop/strings/soundboard.ts`
- Test: `DT/soundboard.rs`

**Interfaces:**
- Consumes: `SoundFields` (2.3), `Soundboard::edit` and `EditError` (2.4).
- Produces: `pub fn open(w, community, asset, window, cx)`; `pub(super) fn can_change(state, community, entry) -> bool`, the one rule for Edit and Remove.

- [ ] **Step 1: Write the failing tests** with `TestSounds`:

- `the_menu_offers_edit_to_the_uploader_and_manage_sounds`: Favourite (F), Preview, Edit sound (F2), a rule, Remove sound. For anyone else: Favourite and Preview, and F2 does nothing. On an older host (`editable == false`) neither the item nor F2.
- `f2_opens_the_dialog_with_the_name_selected`: the title "Edit sound", "Everyone in Harbour sees the new name and icon.", "2.1 s · added by Sam", "The clip stays as it is. To change the clip, add the sound again."
- `save_is_off_until_something_differs`; an empty name says "Give the sound a name."; a taken one "There is already a sound called airhorn."
- `saving_holds_still`: while the answer is open the fields are off, the button says "Saving…", Escape and Cancel wait.
- `saved_closes_toasts_and_returns_to_the_tile`: "Saved rimshot", and the focus is on the tile in its new place.
- `every_refusal_keeps_the_dialog_and_the_text`, as a table over `EditError`:

| Error | Text | Buttons | Fields | Focus |
|---|---|---|---|---|
| `NameTaken` | the taken sentence | Cancel, Save (off) | on, name selected | name |
| `Offline` | "You’re offline. Nothing was changed." | Cancel, Try again | on, as typed | Try again |
| `Forbidden` | "You can no longer edit sounds in Harbour." | Close | off | Close |
| `Removed{Some}` | "Mira removed this sound." | Close | off | Close |
| `Removed{None}` | "This sound was removed." | Close | off | Close |
| `Changed{Some}` | "Mira just changed this sound. The fields now show that change." | Cancel, Save (off until changed) | on, the newer version | name |
| `Other` | "The sound couldn’t be saved. Try again." | Cancel, Try again | on, as typed | Try again |

- `a_removal_while_open_says_so` and `a_lost_right_while_open_says_so`: told from the state, before Save is pressed.
- `closing_after_a_removal_goes_to_the_tile_that_took_its_place`, else the search field.
- `leaving_the_call_closes_the_dialog`, as Add and Remove do.

- [ ] **Step 2: Run** `cargo test -p dilla-desktop --features automation --test soundboard -- edit f2 save saving saved refusal removal lost_right closing leaving`. Expected: FAIL.
- [ ] **Step 3: Implement.** The dialog is 400 px, the tile menu 200 px. The clip's row has a "preview" button that plays here only. Refusals are alerts. A newer version from someone else is told at Save, not while typing: typed text is never replaced under the hands. "Changed" with `by: None` uses the "couldn’t be saved" sentence and shows the newer version.
- [ ] **Step 4: Run Step 2 again. Expected: PASS. Step 5: Commit** `desktop: Edit sound, from a sound's menu or F2`

---

### Task 2.6: Live tests, pictures, documents and the release of Part 2

- [ ] **Step 1:** `DT/soundboard_e2e.rs`: `a_rename_shows_in_the_other_window` (`world`, `room`, `join`, `sees`): two people in a call, one edits with F2, the other's tile has the new name and plays the same clip. CI runs the whole file already (`desktop-gpui.yml:606`).
- [ ] **Step 2:** The pictures marked 2.6 in the table below.
- [ ] **Step 3:** `README.md`: remove "Renaming a sound or giving it a new icon: remove it and add it again." (126) and its lead "For the soundboard:" if nothing else stands under it; name editing in "what works". `docs/user/voice.md` § Soundboard: "Editing a sound", "Who may do what", F2; re-shoot `soundboard.png`, add `edit-sound.png`.
- [ ] **Step 4:** Notes for server and desktop. Server: "New: a sound's name and icon can be edited. Migration 00072." Desktop: "Needs server v0.7.0; with an older one Edit sound does not show. Older apps keep showing the old name." Ship them together: the desktop draft signed first, then publish the server, then CT 144.
- [ ] **Step 5:** `npm run check:copy`, `npm run check:docs-shots`, `npm run check:release-notes`. **Commit** `docs: editing a sound`

---

# Part 3: call chat

### Task 3.1: Kind 3 of the call state

**Files:**
- Modify: `protocol/04-envelope-and-franking.md` (§ Call state payload 624-702), `protocol/02-delivery-service.md` (class 6), `protocol/07-versioning.md` (a row: "Behaviour change (client, no version bump)")
- Modify: `K/assets/call_state.rs`, `K/client/calls.rs` (618-665), `K/client/wire.rs` (703-735), `packages/protocol-vectors/src/assets.ts` (the reject "a call state of kind 3", `protocol/vectors/assets.json:434`)
- Test: units in `call_state.rs` (`a_bad_watched_set_is_refused` has a kind-3 case to move to kind 4), `KT/client_calls_state.rs`

**Interfaces:**

```rust
pub const CALL_STATE_CHAT: u64 = 3;
pub const MAX_CHAT_BYTES: usize = 640;
/// Kind 3, `[v = 1, 3, line, text, seq]`.
#[derive(Clone, PartialEq, Eq)]           // Debug by hand: the length only
pub struct ChatLine { pub line: [u8; 16], pub text: String, pub seq: u64 }
pub fn call_chat_send(&mut self, group_id: &[u8; 16], line: &[u8; 16], text: &str, seq: u64) -> Result<Vec<u8>, ClientError>;
// apply result, element 8: [sender_user, sender_device, 3, line, text, seq, recv_ts]
```

- [ ] **Step 1: Write the text.** `line` is random, chosen once per line, and stays the same when the line is sent again, so a receiver shows it once. `text` is 1 to 640 bytes of UTF-8 with no control character but the line feed, not only white space. Order is the group log's; the time shown is `recv_ts`; `seq` decides nothing for kind 3; it is there because every call state ends in it, and one reader serves all kinds. Kinds are told apart under `v` 1: correct the sentence "A later version adds a kind, or fields, under a new `v`", since a `v` 2 would be refused in the same way and gain nothing. Say that a client from before drops the kind, and that lines exist only in community voice channels: a DM call has its own conversation.
- [ ] **Step 2: Write the failing tests**
- `a_line_round_trips`; `a_bad_line_is_refused` (empty, blank, 641 bytes, a NUL, bad UTF-8, a 15-byte id, six elements, kind 4).
- `a_full_line_fits_the_ceiling`: 640 bytes with the largest `seq` seal to at most 1024 bytes. If this fails, lower the constant here, in 3.4's counter and in the text; do not raise the host's ceiling.
- `a_line_is_read_from_its_sender`, `a_bot_sends_and_is_heard_no_line`, `a_line_from_an_unlisted_leaf_is_dropped`, `a_line_uploaded_by_another_device_is_dropped`.
- `a_joiner_reads_no_earlier_line`: a line at epoch n, a join, a line at n + 1: the joiner has the second only.
- `a_paused_call_sends_no_line`: the call gate refuses, as for a play.
- `a_line_leaves_no_plaintext_in_the_store`: after sending, receiving and `call_group_forget`, the database file and its WAL do not contain the text's bytes; nor before the forget.
- `an_unknown_kind_is_dropped_and_the_next_row_is_read`: kind 4, then a quality: the quality arrives. This is what alpha.48 does with kind 3.
- [ ] **Step 3: Run** `cargo test -p dilla-core --lib assets::call_state` and `cargo test -p dilla-core --test client_calls_state`. Expected: FAIL. **Step 4: Implement**; regenerate the vectors (an accept for kind 3; the reject "of kind 3" has six elements, so it stays a reject under the name "of kind 3 in six elements"; a new reject for kind 4). Run again with `--test vectors_native`. Expected: PASS.
- [ ] **Step 5: Commit** `core: a call state can carry a line of text`

---

### Task 3.2: The host refuses a call state from someone in a timeout

**Files:** Modify `internal/api/soundgate.go` (`CheckCallState` 253), `protocol/02-delivery-service.md` (class 6: "Mute, deafen and timeout do not apply"), `protocol/07-versioning.md` (a row), `C/features/share_quality.rs` (`Pacer`). Test: `internal/api/callstate_test.go`, units in `share_quality.rs`.

- [ ] **Step 1: Write the failing tests**
- Go: `TestCallStateRefusedTimedOutInACommunityCall` (403, nothing stored, no token spent), `TestCallStateTimedOutPersonInADMCall` (200), `TestCallStateAllowedMutedAndDeafened` (200), `TestCallStateModerationReadErrorFailsClosed`.
- Rust: `a_refusal_for_a_timeout_waits_for_its_end`: after a 403, 60 s of test clock ask for no send; once the timeout is over or lifted, the current quality and watched set go out once.
- [ ] **Step 2: Run** `go test ./internal/api -run CallState` and `cargo test -p dilla-client --lib share_quality`. Expected: FAIL.
- [ ] **Step 3: Implement** with the check that class 3 uses (`TestPlayRefusedTimedOut`). The cost, to be said in the text: while in a timeout, a person's share shows no quality badge and their watching is not counted. The share itself goes on.
- [ ] **Step 4: Run again. Expected: PASS. Step 5: Commit** `server: someone in a timeout sends nothing into a call's chat`

---

### Task 3.3: The client keeps the lines, sends them, and forgets them

**Files:**
- Create: `C/features/call_chat.rs`
- Modify: `C/sync/timeline.rs` (`CallStateBody` 187, `CallStateRow::read` 199), `C/state/voice.rs` (`VoiceState`), `C/features/share_quality.rs` (`receive` 52, `take` 83, `What`, `Pacer`), `C/features/voice.rs` (leave 1067-1080, `ended_removed` 1686-1695, the join)
- Test: units; `CT/calls.rs` or `CT/voice.rs` (live)

**Interfaces:**

```rust
/// Text of a call. Its Debug and Display print nothing of it.
#[derive(Clone, PartialEq, Eq)] pub struct ChatText(Arc<str>);   impl ChatText { pub fn as_str(&self) -> &str }
pub struct CallLine { pub id: [u8; 16], pub user: UserId, pub device: DeviceId, pub text: ChatText, pub ts_ms: u64, pub state: LineState }
pub enum LineState { Pending, Sent, Failed }
pub struct CallChat { pub lines: Vec<CallLine>, pub joined_late: bool }      // VoiceState.chat, of the own call only
pub fn send(client: &Client, text: &str) -> Result<[u8; 16], ChatRefused>;    pub fn send_again(client: &Client, line: [u8; 16]);
pub enum ChatRefused { NotInCall, Paused, TimedOut, Empty, TooLong, Busy }
pub const MAX_LINES: usize = 500;   pub const MAX_QUEUED: usize = 8;
```

- [ ] **Step 1: Write the failing unit tests**
- `the_lines_go_with_the_call`: lines and a pending one; then each of leave, removal, a lost call, a takeover and a move: `chat` is empty, and nothing queued is sent into the next call.
- `a_line_never_prints`: `format!("{:?}")` of the row, the body, `VoiceState`, `AppState`'s voice part, `What::Chat` and `CallLine` does not contain the text.
- `a_line_sent_twice_shows_once`: the same device and id; the same id from another device is another line.
- `lines_keep_the_group_s_order`: the own pending line stands last, and takes its place when it is sent.
- `quality_and_watching_go_before_lines`: with one token left the quality goes. 6 lines at once: 4 leave within the window, the rest as tokens return, never more than 4 in 10 s.
- `a_refused_line_fails_and_can_be_sent_again` with the same id; 429 waits `retry_after_ms` and is not a failure; no answer in 15 s is `Failed`; a ninth queued line is `Busy`.
- `only_the_own_call_s_group_is_heard`: a line of another group, or of a DM call, is dropped; one that came while joining is taken once in.
- `joined_late_is_true_only_for_a_running_call`: someone else was in when the join began.
- `the_five_hundred_and_first_line_drops_the_first`.
- [ ] **Step 2: Run** `cargo test -p dilla-client --lib -- call_chat share_quality`. Expected: FAIL.
- [ ] **Step 3: Implement.** Replace the two field-by-field clears in `voice.rs` (1067-1080, 1686-1695) by one `VoiceState::end_call(&mut self, call: OwnCall)`, so that the next field cannot be forgotten in one of them. `TimedOut` needs the voice channel's community: `composing::timed_out` (`D/screens/messages/composing.rs:65`) answers `None` for voice channels, so move the community part of it to `C/features/members.rs` and call it from both. Nothing here notifies, counts unread outside the call, or writes a preference.
- [ ] **Step 4: Live test** `a_line_reaches_the_others_and_no_joiner` (`CT/voice.rs`, ignored like its neighbours): Ada and Mira in Lounge; Ada's line reaches Mira and Ada's second device in the call; Sam joins, sees nothing, then sees the next line; Sam is disconnected and gets no more; Ada in a timeout is refused by the host.
- [ ] **Step 5: Run** Step 2 and `cargo test -p dilla-client --test voice -- --ignored a_line_reaches`. Expected: PASS. **Commit** `dilla-client: the people in a call can write to each other`

---

### Task 3.4: The Chat pane

**Files:**
- Create: `D/screens/voice/chat.rs`
- Modify: `D/screens/header.rs` (`AsideKind::Chat`), `D/screens/shell.rs` (`stage_aside`), `D/slots.rs` (`aside`), `U/threads/pane.rs` (`PaneParts` 53: a `note` under the head; the composer box as its own function), `D/screens/threads/view.rs` (1960-2060 calls that function), strings
- Test: `DT/voice.rs`, `DT/a11y.rs`

**Interfaces:**
- Consumes: `call_chat::{send, send_again, CallChat}` (3.3), `aside_buttons`, `stage_aside` (1.4).
- Produces: `pub fn pane(…) -> AnyElement`; `pub fn mention(w, user, window, cx)` (3.5); the draft in `VoiceUi.chat_draft`.

- [ ] **Step 1: Write the failing tests** (`DT/voice.rs`)
- `chat_opens_beside_the_stage_with_the_composer_focused`; one pane at a time: opening Members closes Chat; the button is left of Members. Under a stage of 430 px the button is the glyph alone, still named "Chat". Width 340, 224 to 448.
- `the_note_is_always_there`: "Only people in this call, and the Bot, see this. It is gone when the call ends."
- `each_state_of_the_pane`: empty "No messages in this call yet."; joined late "Messages sent before you joined are not shown."; not joined "Join the call to use its chat." and "Only people in the call see it.", no composer, the focus stays on the button; paused: the composer off with "Paused. Nothing is sent.", the lines stay; under a timeout: the composer off with today's `shell.composer.timedOut`.
- `another_channel_s_stage_shows_no_line_of_the_call`: in Lounge, looking at Upstairs: the not-joined text.
- `enter_sends_and_shift_enter_is_a_new_line`; the line shows at once, dimmed until sent.
- `a_failed_line_says_so_and_sends_again`: "Not sent." "Send again", an alert; if the host may have it (`CallLine::may_have_gone`) "This may not have been sent." instead; the button's press makes it pending.
- `a_long_line_is_not_sent_and_not_cut`: 641 bytes: send is off, "That is too long for the call’s chat." stands under the field, the text stays.
- `the_call_draft_is_never_saved`: type, switch channel and return: the draft is there; leave the call: gone; the preference store has no key holding the text at any time.
- `the_dot_is_the_only_unread_mark`: two lines while closed: a dot on Chat, named "Chat, 2 new"; "2 new in chat" is announced once for the burst (2 s after its last line, at most every 10 s); no notification, no badge on the voice row or the server; opening clears it.
- `a_blocked_person_s_lines_are_collapsed_and_not_counted`: as in a text channel, one collapsed row that can be opened (`call_chat::from_blocked`). They make no dot, are not in "{n} new" and are not announced.
- `a_link_opens_and_breaks_anywhere`: a 200-character link at 224 px: no horizontal scroll. No preview is fetched.
- `full_screen_shows_no_dot`.

`DT/a11y.rs`: `the_chat_s_names`: region "call chat", "close chat", a polite log whose lines read "{name}: {text}" (only lines that arrive while the pane is open, never old ones or a blocked person's; nothing of it is stored), the field "Message the call", "send". The log is no tab stop.

- [ ] **Step 2: Run** `cargo test -p dilla-desktop --features automation --test voice --test a11y -- chat the_note each_state another_channel enter_sends a_failed_line a_long_line the_call_draft the_dot a_blocked a_link_opens full_screen_shows`. Expected: FAIL.
- [ ] **Step 3: Implement.** The shell asks which aside is open in two places that only know Members today: `toggle_aside` gives the keyboard to the member list, and `render_main` draws it. Both get a `match` on `AsideKind`. Closing is `close_stage_aside` for Chat too (the keyboard goes back to what had it before the press); only the button it falls back to is Members' today. Reuse `U/threads`' `pane`, the row look and the link drawing. Do **not** use `D/screens/composer.rs` or the thread's `PaneView`: both save drafts. The field is a `TextareaState` with `submit_on_enter`. The log stays at the end unless the person scrolled up. The narrow-window rule of 1.4 closes Chat too and says "Chat closed".
- [ ] **Step 4: Run Step 2 again with** `--test threads`. Expected: PASS. **Step 5: Commit** `desktop: a call has a chat, for the people in it and as long as it lasts`

---

### Task 3.5: Ctrl+Shift+T, and Mention

**Files:** Modify `D/screens/shell/keys.rs`, `D/screens/shell.rs`, `D/screens/user_settings/keys.rs`, `D/screens/person_menu.rs`, strings. Test: `DT/shell.rs`, `DT/user_settings.rs`, units in `person_menu.rs`.

- [ ] **Step 1: Write the failing tests**: `ctrl_shift_t_opens_the_left_button_s_pane` (a stage: Chat; a text channel: Threads; a second press closes and returns the focus); `a_persons_own_chord_wins_over_chat` (as 1.6); the Settings row "Show or hide threads, or a call’s chat"; `mention_opens_the_chat_with_the_name_in_it`: from a tile and from a row, "@mira " stands at the end of the draft, the caret after it, nothing is sent; `mention_needs_the_own_call`: left out for a person when the viewer is not in this stage's call, in a timeout, or the call is paused.
- [ ] **Step 2: Run** `cargo test -p dilla-desktop --features automation --test shell --test user_settings -- ctrl_shift_t a_persons_own_chord keyboard_table` and `cargo test -p dilla-desktop --lib person_menu`. Expected: FAIL. **Step 3: Implement** with `chord_is_taken` (1.6). A mention here is text: it notifies nobody, since only people in the call can read it. **Step 4: Run again. Expected: PASS.**
- [ ] **Step 5: Commit** `desktop: Ctrl+Shift+T opens the call's chat or the threads, and Mention writes into the chat`

---

### Task 3.6: Live tests, pictures, documents and the release of Part 3

- [ ] **Step 1:** `DT/voice.rs` (live, `#[ignore]`d; CI runs it by `desktop-gpui.yml:353`): `two_windows_chat_in_a_call`: a line from one window is read in the other; both leave and join again: the pane is empty; the two data directories contain the text nowhere (search the files' bytes, logs included).
- [ ] **Step 2:** The pictures marked 3.6 below.
- [ ] **Step 3:** `docs/user/voice.md` § Call chat: who sees it, that it is gone when the call ends, that a joiner sees nothing earlier, 640 bytes, what a timeout and a mute do, that the lines also go when the app loses the call and joins it again by itself, that people on an older app **do not see the lines and get no hint of them**, and what is not promised (a copy, a screenshot). README "what works". Shot `call-chat.png`; re-shoot `voice-stage-members.png`. 
- [ ] **Step 4:** Notes. Desktop: "Call chat. Everyone in the call needs this version to see it. No wire change." Server: "Someone in a timeout can no longer send call states." Ship server and desktop together.
- [ ] **Step 5:** The three checks of 2.6. **Commit** `docs: call chat`

### Task 3.7: The sidebar says how many are online

Added 2026-12-29. "{n} online" under the server's name is 1 while this device is connected and 0 while it is not
(`render_sidebar`), beside a list that shows the true number. Built after 3.5 and before 3.6, so that every picture it
moves is drawn anew once.

**Files:** Modify `C/features/members.rs`, `D/screens/shell.rs`, `D/screens/shell_parts.rs`. Test: units in `C/features/members.rs`, `DT/shell.rs`, `DT/voice.rs`.

**Interfaces:** Produces `members::online_count(&AppState, CommunityId) -> Option<usize>`; the list and the count ask the same function whether somebody is online.

**The rule, one for both:**
- Online are the people the list does not draw as offline: `shown_presence` is not `Offline`. Idle and do not disturb count; somebody invisible is offline to others, and this account too when it chose invisible.
- The Bot is not counted: S-Eight lists eight people and a Bot as online and says "8 online". (S-NotJoined says 6 over seven people: a slip of the board.)
- Somebody in the call whose presence is offline stays in the call's section, and is not counted.
- A server whose presence is not read has no number: "{n} online" is left out, not 0 and not 1. The count reads nothing by itself. While the connection is gone the last number is not shown either.

- [ ] **Step 1: Write the failing tests**: `online_is_what_the_list_says`: for one state with someone online, idle, do not disturb, offline, without a row, a Bot, and this account invisible, the count equals the people in every section but Bots and Offline, and falls when one goes offline by op 48; `a_server_not_read_has_no_number`; `the_sidebar_and_the_list_agree` (`DT/voice.rs`, `voice/stage-members.json`: seven, and one fewer after a presence frame); `no_number_while_offline`. The second server of a two-server fixture shows none until its presence is read.
- [ ] **Step 2: Run** them. Expected: FAIL. **Step 3: Implement.** **Step 4: Run again** with `--test shell`. Expected: PASS but for the pictures.
- [ ] **Step 5: Commit** `desktop: the sidebar says how many are online, as the member list does`. The pictures are drawn anew in 3.6, looked at beside what else moves them.

---

## Pictures

Each is a fixture shot by `assert_native_screen` and looked at beside its board. "Design, not pixels": rendering differences are accepted, wrong sizes, order or words are not.

| Board | Picture | Task | Reachable from an empty instance |
|---|---|---|---|
| Main | `stage-members` 1440 × 900 | 1.7 | yes |
| S-Eight | `stage-eight-members` | 1.7 | yes, with eight people |
| S-Full | today's full-screen golden, aside open before | 1.7 | yes |
| S-NotJoined | `stage-preview-members` | 1.7 | yes |
| S-Music | `parity_music_stage_bar`; the dot in 3.6 | 1.7, 3.6 | yes, with a music Bot |
| N-900-Closed, N-900-Members, N-900-Twelve | `stage-900*` | 1.7 | yes |
| N-1024, N-1239, N-1240-Members | `stage-1024`, `stage-1239`, `stage-1240` | 1.7 | yes |
| States-Members | one picture per state, 232 px wide | 1.7 | all but two, below |
| States-Menus | the menu for a member, a moderator, the owner, someone not in a call, oneself | 1.7 (Mention: 3.6) | yes |
| Sound-Edit | menu for the three viewers, dialog, icons, saving, 24 of 24 | 2.6 | yes |
| Sound-Refusals | one picture per row of 2.5's table | 2.6 | all but one, below |
| S-Focus, S-Paused, N-1240-Chat, N-900-Focus | the stage with Chat open | 3.6 | yes; S-Paused below |
| States-Chat | one picture per state | 3.6 | all but one, below |

**Not reachable by hand in the running app.** They are drawn through the test driver, and the state behind each has a test of its own:

- "Could not load" (Members): needs the host to fail one read while the socket is up. "Loading members…" is reachable but lasts a moment.
- "The sound couldn’t be saved" and a line "Not sent.": need a host fault or a lost answer.
- "Paused": needs a person whose identity changed. Reachable with a second device and a reset account, as today; the picture uses the existing fixture.

**What no picture can show** is in the window tests: focus, announcements, spoken names, reduced motion. The two prototypes and the four specs are read, not shot.

## The design's choices and their tasks

| Choice | Task |
|---|---|
| Chat, then Members in the stage's title bar | 1.4, 3.4 |
| One pane at a time, no tabs, no split (Q5) | 1.4, 3.4 |
| The aside stays when a tile takes the focus, goes in full screen (Q1 c) | 1.4 |
| Closes itself once under 1024 px (Q2 b) | 1.4 |
| The stage keeps its own state, closed first (Q6 b) | 1.4 |
| The list starts with the call; nobody twice (Q7 b) | 1.3 |
| The list's marks, "in {channel}", long names, failure, scroll | 1.3 |
| Text that lives with the call (Q3, Q4: D) | 3.1 to 3.4 |
| Grid and call bar by the stage's width; 720, 600, 440, 430 (Q11) | 1.1, 3.4 |
| 160 px least tile, scroll, "{n} more below" | 1.1 |
| Tiles as one stop, spoken names, Enter, Escape, Shift+F10 | 1.2 |
| One person menu in three places (Q8) | 1.5, 3.5 |
| Ctrl+Shift+P, Ctrl+Shift+T | 1.6, 3.5 |
| Edit sound from the menu and F2, the add dialog's fields (Q9 A) | 2.3, 2.5 |
| Name and icon only; uploader or Manage sounds (Q10) | 2.1, 2.5 |
| Every refusal keeps the dialog and the text | 2.4, 2.5 |
| The README line goes | 2.6 |

## Duplication removed

- Two person menus, two `choose` functions → `person_menu.rs` (1.5).
- Three drawings of a person's marks → `person_marks` (1.3).
- The title bar's buttons for the channel and the stage → `aside_buttons` (1.4).
- The moderation questions drawn by two owners → `floating_question` (1.5).
- The sound's name and icon fields → `SoundFields` (2.3).
- The composer's box of the thread pane → one function in `U/threads` (3.4).
- Two field-by-field clears of the call's state → `VoiceState::end_call` (3.3).

## Deviations from the design

| What | Reason |
|---|---|
| "The name is taken, says the host" is found by the app, which reads the lists again just before it saves | Names are sealed; the host cannot compare them. Two people who take one name in the same second both succeed, and the later one shows " (2)", as with two adds today |
| New string "This sound was removed." | The remover's name comes from a hint inside the assets group, which may be late or missing |
| New string "That is too long for the call’s chat." | No board draws a line over the limit. Cutting a link in silence would be worse |
| "Someone else changed it" is told at Save, not while typing | Else the typed text is replaced under the hands |
| Mention is missing from the person menu everywhere until Task 3.5 | There is no composer to put the name in |
| Escape in a text channel's thread pane still closes it; beside a stage it moves to the button | The design speaks of the stage. Changing Threads would undo a shipped habit |
| The stage's topic counts people, not devices | It counts devices by an earlier ruling (Z, copied from the web client: comment at `voice/mod.rs:4806`). With the list beside it the title would say 3 and the list 2 |
| The Members button shows no number until the channel's viewers are known | The fallback of today is the whole server's number, wrong for a private channel |
| The AFK page keeps its bare title bar | No board draws it |
| The chat's note is "Only people in this call, and the Bot, see this. It is gone when the call ends." | The Bot holds the call's keys |
| Someone in a timeout sees the lines but cannot write | The design is silent; a timeout is about text |

## Decisions, all ruled as recommended (2026-12-25)

1. **Where an edit lives.** Recommended: a sealed edit kept by the host beside the reference (Part 2 as written). The other way, a new operation in the assets group, needs no server change, but nothing orders two edits, joiners served by an older app never get them, and snapshots must change. Cost of the recommendation: a migration, two routes, and a former member who still has the sound's key and the host's help could read a later name.
2. **A timeout and class 6.** Recommended: the host refuses it (Task 3.2). Cost: while in a timeout a person's share loses its quality badge and their watching is not counted. Without it only our own app stops them; a changed app could write on.
3. **640 bytes a line and four lines in ten seconds, shared with the share badges.** Recommended: accept. A longer line means a higher ceiling on the host, which older servers refuse.
4. **One server release or two.** Parts 2 and 3 each change the server. Recommended: if Part 3 is ready within about a week of Part 2, one server release (0.7.0) for both; else Part 2 ships first.
