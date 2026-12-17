# Share flow: one dialog — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One "Share your screen" dialog for both share buttons, with always-chosen sound pills, quality in the
dialog, a primary button that says what it does, a one-press stop on the call bar that turns red under the pointer, a
"Your share" popover for changes while live, and window thumbnails that show on KDE.

**Architecture:** The picker (`SharePicker`, ui crate; `Picker`, desktop crate) grows a sound-pill row, a quality
button with its popover and a stateful primary button. It also gains a no-grid form that replaces the portal
pre-step. The call bar's share control becomes two parts. The pre-share `share_menu` becomes the live-only "Your share"
popover. Capture and matching in `dilla-media::app_audio` stay as they are; only the defaults change. Thumbnails stream
in per tile and survive refreshes.

**Tech Stack:** Rust, GPUI, `dilla-desktop-ui` components, `dilla-media` (PipeWire/KWin on Linux).

**Spec:** `docs/superpowers/specs/2026-12-16-share-flow-design.md`, including "Answers". The references are
`docs/design/signal/share/{share,share-stop}.html` and `png/`. Recon: `.superpowers/sdd/2026-12-16-emoji-and-link-previews/share-flow-recon.md`.

## Global Constraints

- The spec wins over the references. Design and copy follow the spec. Exact values come from `share.html` and
  `share-stop.html`.
- Dialog 700 px wide (was 680). The quality popover is 300 px; "Your share" is 320 px. Pills are 30 px tall, fully
  rounded, 6 px apart and wrapping. The check is 18 px `color::ACCENT`. Tile glyphs are 13 px.
- The bar's label swap takes 120 ms (`tokens::motion::PRESS`) and keeps its width. Its accessible name and tooltip are
  always "Stop sharing {name}".
- Sound defaults:
  - nothing selected: "No sound";
  - a window: "{name}’s sound", where `{name}` is the tile name (Answers), with the late lookup kept;
  - a window where app sound does not exist (platform): "No sound" plus the `soundUnsupported` line;
  - a screen: "No sound". Then "All apps" (Linux only, `all_but_own_supported()`), then each playing app.
  - Changing the tile resets the sound to that tile's default.
- The primary button is disabled only when nothing is selected ("Choose what to share", and it stays in the
  accessibility tree). Otherwise it reads "Share {name}" (with an ellipsis past 24 characters), or "Continue" in the
  system-picks form. Enter presses it.
- Quality changes apply at once: there is no Apply button. Quality is remembered as `VoiceUi::share_options` is today.
- Dilla's own call audio is never shared. "All apps" means `AppSource::all_but_own()`.
- Strings, icons and tokens change at their sources (`strings.rs`, `IconName` + assets, `tokens`). Keep existing ids
  where the behaviour still exists: `voice-share`, `voice-share-quality` (now the arrow), `voice-dock-share`,
  `voice-share-menu` (now "Your share").
- **My calls** (ruled; Jonas can override):
  - `color::LINE` → `color::HAIRLINE_2`.
  - Add `IconName::SlidersHorizontal` and `IconName::CircleCheck` (Lucide).
  - Use the spec's copy: "About {mbps} Mb/s up", and "Source" instead of "Source ≤4K".
  - The stop toast uses `ToastKind::Success`.
  - In the system-picks form, `{name}` falls back to "your screen": "Sharing your screen" and "Stopped sharing your
    screen".
  - The tile caption's "Add sound" opens "Your share".
  - Remove `share_panel_after` and `panel_after_pick`.
- Never log titles, app names, ids or paths. Thumbnail stats are counts and milliseconds only.
- Builds: `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg --locked`, one cargo command at a time. Git rules as in the
  project (`git add <paths>`; `git commit -s --only`).

## Review Focus

1. **A share running when "Change" is pressed and then cancelled** must keep running, with its sound and quality
   unchanged.
2. **A selected window whose app is silent** (a game loading): the pill reads "{name}’s sound". The share starts
   silent and gains sound when the app plays. It never captures another app's sound in the meantime.
3. **Keyboard only, from the call bar to a live share and back to stop.** Tab order: tabs, grid, sound, quality,
   Cancel, primary. Focus returns to the opener when the popover or dialog closes. The red label also appears with
   focus.
4. **The tab switches while a tile is selected:** the selection and the sound reset, and the primary button goes back
   to "Choose what to share".
5. **The KDE picker with 15–20 windows:** tiles fill in as their frames arrive, and a refresh never blanks a tile that
   had a frame.

---

### Task 1: Thumbnails on KDE fill in and stay

**Files:** `dilla-desktop/src/screens/share_picker/mod.rs` (`refresh_loop`, `first_names`); `dilla-media` KDE
snapshot (`desktop_kde::snapshot`, `snapshot_until`); tests under `dilla-desktop/tests/share.rs` and `dilla-media`.

- [ ] **Failing test: a refresh never blanks a tile.** With a fake lister whose second round returns `None` for a
  source that had a frame, the tile keeps its last frame (`a_refresh_keeps_a_tile_s_last_frame`).
- [ ] **Failing test: tiles fill in one at a time.** With a fake lister that yields frames one by one, the picker shows
  each frame before the listing ends (`tiles_fill_in_as_frames_arrive`).
- [ ] **Failing test: the open tab lists first.** The order puts the open tab's sources first
  (`the_open_tab_is_listed_first`).
- [ ] **Implement.**
  - `snapshot_until` takes a per-frame callback, or a channel, instead of returning at the end.
  - The picker merges frames as they arrive, keyed by source id, and keeps the old frame on `None`.
  - Refresh rounds after the first capture only the visible tab, and only sources whose frame is older than 2 s.
- [ ] **Log** one info line per listing: `share picker: N sources, M thumbnails, T ms`.
- [ ] **Live check on this KDE machine** with `capture-probe windows` and the KDE picker test. Record the counts in
  the report.
- [ ] **Commit:** "desktop: share thumbnails fill in and stay on KDE".

### Task 2: Sound pills, quality button and popover, stateful primary (ui crate)

**Files:**
- `dilla-desktop-ui/src/components/share_picker/mod.rs`;
- new `components/sound_pills.rs`;
- new `components/quality_popover.rs` (or within `share_picker`);
- `components/dialog.rs` (a footer-lead slot);
- `icons` (Sliders, CircleCheck);
- the unit tests.

**Interfaces (produced):**
- `SoundPills::new(id, choices: Vec<SoundChoice>, selected: usize).on_change(Fn(usize, &mut Window, &mut App))`,
  where `SoundChoice { label: SharedString, muted: bool }`. It's a `Role::RadioGroup` named "sound others hear", with
  one tab stop, arrows that move and select, and a line under the pills (`note`).
- `Dialog::footer_lead(impl IntoElement)`: left-aligned before the spacer.
- `QualityButton` showing "{res} · {fps} fps", plus `quality_popover(options, on_change)` with two `Segmented` and the
  estimate line.
- `PickerLabels` gains `windows_count`, `screens_count`, `primary: PrimaryLabel { Choose, Share(name), Continue }`,
  `sound: SoundPills`, `quality: QualityButton`.
- `SharePicker::WIDTH = 700`.
- The tile gets a 13 px glyph before its name and a `CircleCheck` 18 px at top right when selected.

- [ ] **Failing unit tests:**
  - `the_primary_names_what_it_will_do` (all three labels, the 24-char ellipsis, disabled only for Choose);
  - `three_tiles_fill_a_row_of_the_700px_dialog`;
  - `sound_pills_are_one_tab_stop_and_arrows_select`;
  - `a_disabled_primary_keeps_its_name`.
- [ ] **Implement,** reusing `choice_cards` and `Segmented` for roving focus. Pill styling: selected is
  `ACCENT_SOFT` + 1 px `ACCENT` + a filled dot; not selected is 1 px `HAIRLINE_2`, a `FG_STRONG` label and a hollow
  dot. Glyphs `Volume2` and `VolumeX`.
- [ ] **Commit:** "ui: share dialog pills, quality and a primary that says what it does".

### Task 3: One dialog, sound defaults, the system-picks form (desktop crate)

**Files:**
- `screens/share_picker/{mod.rs,view.rs,apps.rs}`;
- `screens/voice/mod.rs` (`toggle_share`, the call bar's not-sharing press, `share_source`, `share_portal`);
- `strings.rs`;
- `automation.rs` (`share-sim` states);
- `tests/share.rs`.

**Interfaces:**
- *Consumes:* Task 2's components.
- *Produces:*
  - `share_picker::open(options)` for both buttons. In the portal case it opens `Form::SystemPicks`: no tabs and no
    grid, and Continue calls `share_portal(w, options, chosen)`.
  - `Picker::sound: SoundState` with the defaults above. It maps to `share_source(.., chosen)`:
    - the window default → `None` (lookup and late retry);
    - "No sound" → `Some(None)`;
    - an app → `Some(Some(app))`;
    - "All apps" → `Some(Some(AppSource::all_but_own()))`.

- [ ] **Failing tests in `tests/share.rs`:**
  - `both_entry_points_open_the_same_dialog` (neither opens `voice-share-menu`);
  - `the_primary_label_for_each_state` (nothing / window / screen / system picks);
  - `each_tile_s_sound_default_and_a_tab_change_resets_it`;
  - `a_screen_is_shared_without_sound_untouched`, which replaces
    `a_screen_share_brings_every_app_s_sound_without_asking`;
  - `all_apps_is_offered_for_a_screen_only_where_supported`;
  - `a_silent_window_shares_and_gains_its_sound_later` (keep or extend the late-retry test);
  - `quality_chosen_in_the_dialog_reaches_the_share_and_is_remembered`;
  - `the_system_picks_form_sets_sound_then_continues`.
- [ ] **Implement.**
  - The playing-app list for a screen comes from `apps::lister` off the UI thread.
  - Remove the pre-step (`open_before_share`, `pre_step_overlay`, `PreStep`, `choose_before_share`,
    `continue_pre_step`), `share_panel_after` and `panel_after_pick`, with their tests.
  - Initial focus goes to the first tile of the open tab.
  - Add the macOS "Open System Settings" button on `denied`.
  - Strings: add the spec's list, plus "All apps", "{name}’s sound", "Stop sharing {name}" and "Stopped sharing
    {name}". Remove `callStage.share.go`, `soundStepTitle`, `soundStepNote`, `soundChoose`, `apply` and `applied`,
    and any other key nothing uses afterwards. Comments that describe the reversed screen default are updated.
- [ ] **Commit:** "desktop: one share dialog with its sound and quality".

### Task 4: Call bar stop, "Your share" popover, panel button

**Files:** `screens/voice/mod.rs` (`call_bar` share control, `share_menu` → `your_share`); `screens/voice/panel.rs`
(`voice-dock-share` while sharing); `strings.rs`; `tests/voice.rs`, `tests/share.rs`.

- [ ] **Failing tests:**
  - `the_bar_label_reads_stop_under_the_pointer_and_with_focus_and_keeps_its_width`;
  - `one_press_on_the_bar_label_stops_and_toasts`;
  - `the_arrow_opens_your_share_and_is_pressed_while_open`;
  - `your_share_stop_sharing_stops`;
  - `change_then_cancel_keeps_the_share_running`;
  - `the_panel_share_button_opens_your_share_and_does_not_stop`;
  - `quality_and_sound_changes_apply_at_once_while_live`;
  - `your_share_returns_focus_to_its_opener`.
- [ ] **Implement.**
  - The bar control has a label part, with a hover and focus swap to DANGER + `X` + "Stop sharing" at a fixed
    width, and an arrow part. The swap uses the motion helper (120 ms).
  - The stop toast reads "Stopped sharing {name}". VoiceUi keeps `share_name: Option<SharedString>`, set by
    `share_source`, falling back to "your screen".
  - "Your share" is a `Role::Dialog` 320 px wide, anchored above the control or above the panel button. It holds:
    - a LIVE thumbnail from the own screen stream;
    - the name with "Change", which calls `share_picker::open`;
    - the pills, which call `set_share_app` at once;
    - the `Segmented` controls, which call `session.quality` at once;
    - "Changes apply at once.";
    - "Stop sharing" in DANGER on `DANGER_SOFT`.
  - The tile caption's "Add sound" opens "Your share".
- [ ] **Rewrite** `the_quality_menu_draws_the_share_options` and
  `the_share_panel_opens_at_its_button_without_a_sound_question_first` for the new flow.
- [ ] **Commit:** "desktop: stop a share in one press; change it in Your share".

### Task 5: Goldens, screenshots, docs

- [ ] **`share-sim` states:**
  - `nothing`, `window`, `screen`, `screen-all-apps`;
  - `system-picks`, `quality-open`;
  - `live-popover`, `bar-hover`, `bar-rest`.
- [ ] **Re-point** `focus-ring-sound-toggle` at a sound pill. It currently fails on the removed `screen-app` state.
- [ ] **Regenerate only the share goldens** and list each one in the report:
  - `share-sound-*` (the portal ones are replaced by `share-system-picks`);
  - `voice-share-*`;
  - `focus-ring-sound-toggle`;
  - `focus-ring-call-bar` if it changed.
- [ ] **Screenshot pairs for Jonas:**
  - the dialog with nothing selected, a window and a screen, next to `share.png` frames 1–3;
  - the bar at rest and under the pointer while sharing, next to `share-stop.png` frames 1–2.
- [ ] **Update docs:** `docs/user` screen-share page, and README "what works".
- [ ] **Commit:** "desktop: share flow goldens and docs".

Verification for the whole plan: the new and existing `tests/share.rs` and `tests/voice.rs`, the desktop `--lib`,
the `dilla-desktop-ui` unit tests, the parity `screen` tests, clippy `--all-targets -D warnings`, then the full
`npm run ci:local` before the PR.
