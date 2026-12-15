# Voice overlay Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A watch-only, click-through, always-on-top panel that lists who is speaking in your call, over other apps and games.

**Architecture:**
- A per-device setting (on/off and a corner) lives beside the system-wide shortcut switch in `Prefs::app`.
- The call loop also publishes a coarse per-device level next to the speaking set it already publishes.
- An overlay controller in dilla-desktop watches the call state and the main window's focus. It opens one overlay window when it should show and closes it when it shouldn't.
- The overlay window is a layer-shell surface on Wayland, and a PopUp window made click-through after creation on Windows and macOS (raw handle calls). It is unavailable on X11 and on compositors without layer-shell.
- The overlay window is never a "window" for the quit/fallback gate.

**Tech Stack:** Rust, GPUI (vendored gpui-pre 0.3.12), windows-sys, objc2-app-kit, raw-window-handle.

**Spec:** `docs/superpowers/specs/2026-12-15-voice-overlay-design.md`

## Global Constraints

- Watch-only. The overlay has no clickable content. It never takes focus or keyboard (Wayland `KeyboardInteractivity::None`), and all input passes through.
- No injection into other processes, of any kind.
- Nothing is drawn when nobody speaks: no background, border or shadow on the window itself. Only rows have a background.
- Off by default. The setting is per device (`Prefs::app`), not per server instance.
- Corner choices: `top-left` (default), `top-right`, `bottom-left`, `bottom-right`.
- It shows only while `state.voice.call.phase == CallPhase::In` and the main window is not active, and only when the setting is on and the platform is supported.
- A row stays 500 ms after its device leaves the speaking set, fading out over that time.
- Rows include this device's own speaking (already in `state.voice.speaking`).
- No px literals under `dilla-desktop/src/screens/**`: guard test `no_window_coordinates_in_screens`, baseline `clients/desktop/parity/screens-px-baseline.txt`. Sizes come from `dilla-desktop-ui` tokens (`tokens.rs` is generated from `clients/desktop/design/tokens.ts` by `scripts/gen-gpui-tokens.mjs`; add tokens there and regenerate).
- Strings are added to `clients/desktop/strings/signalSettings.ts` and `strings.rs` regenerated with `scripts/gen-gpui-strings.mjs`. Never hand-edit generated files.
- Never log who spoke, names, device ids or levels.
- Build env: `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg`, one cargo command at a time, never `cargo clean`, `bash ~/.cache/dg/prune-dg.sh` after builds.
- Commits: `git add <paths>` then `git commit -s --only <paths> -F <msg in /home/thim/.cache/dg>`; no `add -A`, no stash; trailers `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and `Claude-Session: https://claude.ai/code/session_012Nny5K2B969mk49QX3XSXG`.

## Review Focus

1. The overlay window keeps the app alive or swaps it to the manager window when the last real window closes. `cx.windows().is_empty()` is the quit gate (`windows.rs:761` `install_close_hook`), so the overlay must be closed first or excluded. Task 4 test.
2. Leaving the call, or the call being paused, while someone is mid-row must clear the overlay at once, not after the fade. Task 3 test.
3. Turning the setting off while the overlay is open closes it immediately. Turning it on during a call while the app is unfocused opens it at once. Task 4 test.
4. A compositor without layer-shell, or X11: no crash and no error loop. The setting shows unavailable with the reason, and the controller does not retry opening on every state change. Task 4 test.
5. Long display names truncate with an ellipsis inside a fixed row width. Many simultaneous speakers cap at a visible maximum (8 rows), with "+N" on the last. Task 3 goldens.

---

### Task 1: Overlay setting and Settings › Voice rows

**Files:**
- Modify: `clients/desktop/dilla-client/src/prefs.rs` (new `OverlayPrefs` beside `GlobalKeysPrefs`, `:239`)
- Modify: `clients/desktop/dilla-desktop/src/screens/voice_settings/section.rs` (rows after the processing group, `:~871`)
- Modify: `clients/desktop/strings/signalSettings.ts`, then regenerate `clients/desktop/dilla-desktop/src/strings.rs`
- Test: `prefs.rs` `#[cfg(test)] mod tests`; `dilla-desktop/tests/voice_settings*.rs` (the existing parity test for the section)

**Interfaces:**
- Produces, in `dilla_client::prefs`:
  - `pub enum OverlayCorner { TopLeft, TopRight, BottomLeft, BottomRight }`, with `as_str()` and `parse(&str) -> Option<Self>` for `"top-left" | "top-right" | "bottom-left" | "bottom-right"`, and `Default = TopLeft`.
  - `pub struct OverlayPrefs;` with `ON = "overlay.speaking"`, `CORNER = "overlay.corner"`, and `fn on(&Prefs) -> bool` (default false).
  - `fn set_on(&Prefs, bool) -> Result<(), PrefsError>` (off removes the key).
  - `fn corner(&Prefs) -> OverlayCorner` (invalid reads as default).
  - `fn set_corner(&Prefs, OverlayCorner) -> Result<(), PrefsError>`.
- Produces, in dilla-desktop: `pub enum OverlaySupport { Available, Unavailable(&'static str /* strings key */) }` as a GPUI `Global` in `dilla-desktop/src/screens/overlay/mod.rs` (create the module with this type only). Default `Available`. Task 4 sets it.

- [ ] **Step 1: Write failing tests** in `prefs.rs`:
  - `overlay_is_off_by_default_and_off_removes_the_key`: new `Prefs::app(dir)` → `!OverlayPrefs::on`; `set_on(true)` → on; `set_on(false)` → `prefs.get::<bool>("overlay.speaking") == None`.
  - `overlay_corner_round_trips_and_bad_values_read_top_left`: each of the four corners round-trips; `prefs.set("overlay.corner", &"middle")` → `corner() == TopLeft`.
  - Add `OverlayPrefs::ON` and `OverlayPrefs::CORNER` to the `names_a_secret` negative list (`:375`).
- [ ] **Step 2:** Run `cargo test -p dilla-client --lib prefs`. Expected: FAIL (unresolved `OverlayPrefs`).
- [ ] **Step 3:** Implement `OverlayPrefs` and `OverlayCorner` as above, following `GlobalKeysPrefs`.
- [ ] **Step 4:** Run the same command. Expected: PASS.
- [ ] **Step 5: Settings rows.** In `section.rs`, add a group titled `signalSettings.voice.overlay` ("Overlay"):
  - A `Toggle` with id `voice-overlay-switch`, label `signalSettings.voice.overlayShow` ("Show who's speaking over other apps"), and help line `signalSettings.voice.overlayHelp` ("Shows over games and other apps while you're in a call and Dilla isn't in front. Anyone who sees your whole screen, in a stream or a screen share, sees it too.").
  - A `Segmented` with id `voice-overlay-corner` and labels `signalSettings.voice.overlayCorner.topLeft|topRight|bottomLeft|bottomRight` ("Top left", "Top right", "Bottom left", "Bottom right"), width from `layout::segmented_width`. It shows only when on.
  - Both write through `OverlayPrefs` on the app prefs the section already reaches for the global-keys switch (find how `GlobalKeysPrefs::set_on` is called from settings and use the same path).
  - When `cx.global::<OverlaySupport>()` is `Unavailable(key)`, the toggle is disabled, off, and the help line is `t(key)`.
  - Unavailable strings:
    - `signalSettings.voice.overlayNoLayerShell`: "Not available on this desktop: it doesn't let apps draw over other windows (GNOME doesn't). KDE Plasma, Hyprland and Sway do."
    - `signalSettings.voice.overlayNoX11`: "Not available in an X11 session. Log in to a Wayland session to use it."
- [ ] **Step 6:** Re-bless the voice settings section golden (`DILLA_PARITY_BLESS=1` on its parity test) and look at the new PNG.
- [ ] **Step 7:** Run `cargo test -p dilla-desktop --features automation --test voice_settings` (or the file holding `parity_voice_settings_section`). Expected: PASS. Run `cargo clippy -p dilla-client -p dilla-desktop --tests --locked -- -D warnings`. Expected: clean.
- [ ] **Step 8:** Commit as "overlay: setting and Settings › Voice rows".

### Task 2: Publish a coarse per-device level

**Files:**
- Modify: `clients/desktop/dilla-client/src/features/voice.rs:1320` (`set_speaking`) and the AppState voice struct holding `speaking`
- Modify: `clients/desktop/dilla-desktop/src/screens/voice/session.rs` (call sites `:1892`, `:1899`, `:1946`; levels from `RemoteLevels` at `:1938` and `local_speaking_level()` at `:1822`)
- Test: the `#[cfg(test)]` module of `session.rs`, and `voice.rs` tests

**Interfaces:**
- Produces: `state.voice.levels: BTreeMap<DeviceId, u8>`, a level step 1..=3 for each device in `state.voice.speaking`, and no others.
- Produces: `pub fn level_step(rms: f32) -> u8` in `session.rs`, with steps at `rms < 0.05 → 1`, `< 0.15 → 2`, `else 3`, comparing against the same RMS scale `SPEAK_RMS` uses.
- `set_speaking(set, levels)` publishes only when the set or any step changed. Paused clears both.

- [ ] **Step 1: Failing tests.**
  - `level_step_bands`: `level_step(0.0) == 1`, `level_step(0.049) == 1`, `level_step(0.05) == 2`, `level_step(0.149) == 2`, `level_step(0.15) == 3`, `level_step(1.0) == 3`.
  - `levels_cover_exactly_the_speaking_set`: build a speaking set {a, own} with remote levels {a: 0.2, b: 0.3} and own level 0.01 → levels == {a: 3, own: 1} (b is not speaking, so it is absent).
  - `set_speaking_skips_unchanged_steps`: two publishes with equal set and steps → one state change (use the existing change counter or notification test pattern in `voice.rs` tests).
- [ ] **Step 2:** Run `cargo test -p dilla-desktop --lib screens::voice::session` and `cargo test -p dilla-client --lib features::voice`. Expected: FAIL.
- [ ] **Step 3:** Implement `level_step`, a `speaking_levels(set, remote_levels, own, own_level) -> BTreeMap<DeviceId, u8>` beside `speaking_set`, and the widened `set_speaking`. Update all three call sites.
- [ ] **Step 4:** Run the same commands. Expected: PASS. Run the whole `dilla-desktop` voice test file once (`cargo test -p dilla-desktop --features automation --test voice`) to catch a changed `set_speaking` signature in sims (`voice/mod.rs:511-513`). Expected: PASS.
- [ ] **Step 5:** Commit as "overlay: publish a coarse level for each speaking device".

### Task 3: Overlay rows (model and view) with goldens

**Files:**
- Create: `clients/desktop/dilla-desktop/src/screens/overlay/rows.rs` (pure model)
- Create: `clients/desktop/dilla-desktop/src/screens/overlay/view.rs` (`OverlayView`)
- Modify: `clients/desktop/dilla-desktop/src/screens/overlay/mod.rs`, `clients/desktop/design/tokens.ts` (+ regenerate), `clients/desktop/dilla-desktop/src/automation.rs` (an `overlay-sim` command under `test-hooks`)
- Create: parity fixture `clients/desktop/parity/fixtures/voice/overlay.json`
- Test: `rows.rs` tests; `dilla-desktop/tests/voice.rs` native goldens

**Interfaces:**
- Consumes: `state.voice.speaking`, `state.voice.levels` (Task 2), and `name_of(state, Some(channel), user)` (`voice/mod.rs:1802`). Device→user mapping is the same as the panel's `Person` build (`voice/mod.rs:~1990-2030`). Extract a shared `fn person_of(state, device) -> Option<(UserId, SharedString)>` there if one doesn't exist, rather than copying.
- Produces:
  - `pub struct OverlayRow { device: DeviceId, user: UserId, name: SharedString, level: u8, fading: Option<f32> /* 0..1 elapsed fraction */ }`.
  - `pub struct Rows { … }` with `fn update(&mut self, speaking: &BTreeSet<DeviceId>, levels: &BTreeMap<DeviceId,u8>, now: Instant)` and `fn rows(&self, now: Instant) -> Vec<OverlayRow>` (resolved names supplied by the caller through a closure `impl Fn(DeviceId) -> Option<(UserId, SharedString)>`).
  - `fn clear(&mut self)`.
  - `fn next_wake(&self, now: Instant) -> Option<Instant>` (when the earliest fade ends).
  - `pub const FADE: Duration = Duration::from_millis(500); pub const MAX_ROWS: usize = 8;`.
  - `OverlayView::new(window_id_of_main, cx)` renders from the main window's voice UI state (`screens::voice::ui_of(main, cx)`).

- [ ] **Step 1: Failing tests in `rows.rs`:**
  - `a_device_that_stops_fades_for_500ms_then_goes`: speaking {a} at t0; {} at t1 → `rows(t1+250ms)` has a with `fading ≈ 0.5`; `rows(t1+500ms)` is empty.
  - `a_device_that_resumes_mid_fade_is_solid_again`: {a}, {} at t1, {a} at t1+200ms → `fading == None`.
  - `clear_drops_fading_rows_at_once`: {a}, {} at t1, `clear()` → `rows(t1)` empty.
  - `order_is_stable_by_first_spoke`: a then b start speaking → order [a, b]; a stops and restarts within the fade → still [a, b].
  - `more_than_eight_caps_with_overflow`: 10 speakers → `rows(now).len() == 7` and `overflow(now) == 3`. The view draws 7 people plus one "+3" row, which is 8 rows in all. With exactly 8 speakers → 8 rows and `overflow == 0`.
  - `unknown_device_is_skipped`: the resolver returns None → no row.
- [ ] **Step 2:** Run `cargo test -p dilla-desktop --lib screens::overlay`. Expected: FAIL.
- [ ] **Step 3:** Implement `Rows` (a `Vec` keyed by device in first-spoke order, with `gone_at: Option<Instant>`).
- [ ] **Step 4:** Run the same command. Expected: PASS.
- [ ] **Step 5: View.** `OverlayView` renders a column of rows anchored to the chosen corner (rows grow away from the corner). Each row has:
  - `Avatar::new(user, name).size(AvatarSize::Voice).speaking(true)`;
  - the name, truncated with an ellipsis in a fixed row width;
  - three level ticks, lit up to `level`.

  The row background is the voice panel's surface colour at the panel's own opacity token. Fading rows multiply opacity by `1 - fading`. The root has no background. When `rows` is empty, render an empty root. Re-render on state change, and on `next_wake` via a timer (`cx.spawn` + `Timer::after`), never by polling. Add tokens to `tokens.ts` for the overlay row width, gap, padding and corner margin: `layout.overlayRowW`, `layout.overlayGap`, `layout.overlayPad`, `layout.overlayMargin`. Pick values that match the voice panel's row metrics, and note the choice in the commit message.
- [ ] **Step 6: Sim + goldens.** Add `overlay-sim <what>` under `#[cfg(feature = "test-hooks")]`, which opens the overlay view in a plain test window (not the platform overlay window) with scripted rows. `what` is one of:
  - `two` (two speakers, levels 3 and 1);
  - `long` (a 60-character name);
  - `ten` (10 speakers);
  - `fade` (one row at fading 0.5);
  - `empty`.

  Add `native_overlay_two`, `native_overlay_long_name`, `native_overlay_overflow`, `native_overlay_fade` and `native_overlay_empty` beside `native_soundboard_long_name` (`tests/voice.rs:5359`). Use the new fixture. Bless with `DILLA_PARITY_BLESS=1` and look at every PNG. The empty one must be fully transparent apart from the test window's own background.
- [ ] **Step 7:** Run `cargo test -p dilla-desktop --features automation --test voice native_overlay` and the px guard `cargo test -p dilla-parity --test screen no_window_coordinates_in_screens`. Expected: PASS. Run clippy as in Task 1. Expected: clean.
- [ ] **Step 8:** Commit as "overlay: rows with fade and overflow, view and goldens".

### Task 4: Overlay controller and the Linux window

**Files:**
- Create: `clients/desktop/dilla-desktop/src/screens/overlay/controller.rs`
- Create: `clients/desktop/dilla-desktop/src/screens/overlay/platform.rs` (`open_overlay` per platform; Linux here)
- Modify: `clients/desktop/dilla-desktop/src/app.rs:275` (activation observer also notifies the controller), `clients/desktop/dilla-desktop/src/windows.rs:761` (`install_close_hook`: overlay excluded)
- Test: `controller.rs` tests (pure decision), `dilla-desktop/tests/voice.rs` integration

**Interfaces:**
- Consumes: `OverlayPrefs`, `OverlayCorner`, `OverlaySupport` (Task 1), `OverlayView` (Task 3), `screens::voice::ui_of(w, cx)`.active and `.state.voice.call.phase`.
- Produces:
  - `pub fn should_show(enabled: bool, support: &OverlaySupport, in_call: bool, main_active: bool) -> bool`.
  - `pub struct OverlayController` (Global) with `fn sync(cx: &mut App)`, called on: activation change, call phase change, speaking change while shown, and setting change (Task 1's toggle and corner call `OverlayController::sync` after writing).
  - `pub fn is_overlay(id: WindowId, cx: &App) -> bool`.
  - `platform::open_overlay(corner, cx) -> Result<WindowHandle<OverlayView>, OverlayOpenError>`, where `enum OverlayOpenError { NoLayerShell, X11, Other(anyhow::Error) }`.

- [ ] **Step 1: Failing tests in `controller.rs`:**
  - `shows_only_in_call_unfocused_enabled_and_supported`: the truth table over the four inputs. True only for `(true, Available, true, false)`.
  - `unsupported_never_shows`: `Unavailable(..)` with everything else true → false.
- [ ] **Step 2:** Run `cargo test -p dilla-desktop --lib screens::overlay::controller`. Expected: FAIL.
- [ ] **Step 3:** Implement `should_show`, the controller's open/close on transitions, and the corner change (close and reopen at the new anchor).
- [ ] **Step 4: Linux `open_overlay`.**
  - **Wayland:** `WindowKind::LayerShell(LayerShellOptions { namespace: "dilla-overlay".into(), layer: Layer::Overlay, anchor: <corner → TOP|LEFT etc.>, exclusive_zone: None, margin: <layout.overlayMargin on the two anchored edges>, keyboard_interactivity: KeyboardInteractivity::None, .. })`. Use `WindowBackgroundAppearance::Transparent`, `focus: false`, `show: true`, and a size of `overlayRowW × MAX_ROWS rows`. Right after opening, call `window.set_input_region(Some(&[]))`.
  - **Errors:** map `err.downcast_ref::<LayerShellNotSupportedError>()` to `NoLayerShell`. An X11 session (GPUI's X11 client is in use; detect by `WAYLAND_DISPLAY` being unset at start, the same way the app picks its backend) returns `X11` without trying.
  - **Support:** on `NoLayerShell` or `X11`, set `OverlaySupport::Unavailable("signalSettings.voice.overlayNoLayerShell" | "…overlayNoX11")` once, and stop trying. The controller never re-attempts until restart.
  - **Elsewhere:** on Windows and macOS this task's `open_overlay` returns `Other(anyhow!("not yet"))`, and the controller marks those unavailable with `overlayNoLayerShell`. Task 5 replaces that.
- [ ] **Step 5: Quit gate.**
  - In `install_close_hook`, the overlay's own close never triggers `on_closed` fan-out or the empty-windows check.
  - Before checking `cx.windows().is_empty()` for a real window's close, close the overlay first if it is the only window left.
  - Add an integration test `closing_the_last_window_with_the_overlay_open_quits_as_before`: open the overlay via the controller in a test with support forced `Available` (a `test-hooks` override that opens `OverlayView` in a PopUp window instead of layer-shell), then close the main window. Assert the app takes the same path as without an overlay: `cx.windows()` is empty and the quit hook (or manager fallback) fired.
- [ ] **Step 6: Integration tests** (same `test-hooks` override):
  - `overlay_opens_when_unfocused_in_call_and_closes_on_focus`: join call sim, set enabled, deactivate main → overlay window exists; activate main → it's gone.
  - `turning_the_setting_off_closes_the_overlay_at_once`.
  - `leaving_the_call_clears_the_overlay_at_once`: with a fading row present → no overlay window after leave.
  - `no_layer_shell_marks_unavailable_once`: the override returns `NoLayerShell` → `OverlaySupport::Unavailable`, and a second `sync` makes no new open attempt (count attempts in the override).
- [ ] **Step 7:** Run `cargo test -p dilla-desktop --features automation --test voice overlay_` and `cargo test -p dilla-desktop --lib screens::overlay`. Expected: PASS. Clippy clean.
- [ ] **Step 8: Live check on this machine** (KDE Wayland). Build `cargo build -p dilla-desktop`, join a call with a second client (the testkit host or CT 144 is fine), unfocus Dilla, and confirm all of these:
  - the panel appears top-left over another window;
  - clicks pass through to the window underneath;
  - keyboard focus stays where it was;
  - it disappears on focusing Dilla.

  Screenshot it with `spectacle -b -n -o /home/thim/.cache/dg/overlay-live.png` and keep the path for the report.
- [ ] **Step 9:** Commit as "overlay: controller and Wayland layer-shell window".

### Task 5: Windows and macOS click-through windows

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/overlay/platform.rs`
- Modify: `clients/desktop/dilla-desktop/Cargo.toml` (only if a feature is missing: `objc2-app-kit` needs no new feature for `NSWindow`/`NSView`; windows-sys already has `Win32_UI_WindowsAndMessaging`)

**Interfaces:**
- Consumes: Task 4's `open_overlay` signature and `OverlayOpenError`.
- Produces: `open_overlay` works on Windows and macOS. The controller marks them `Available`.

- [ ] **Step 1: Windows.**
  - Open with `WindowKind::PopUp` (GPUI already gives `WS_EX_TOOLWINDOW | WS_EX_TOPMOST`), transparent background, `focus: false`, and the bounds computed from the primary display's visible bounds plus the corner and `layout.overlayMargin`.
  - Then get the HWND through `raw_window_handle::HasWindowHandle` on the `Window`.
  - `GetWindowLongPtrW(hwnd, GWL_EXSTYLE)` | `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE` → `SetWindowLongPtrW`, then `SetWindowPos(hwnd, HWND_TOPMOST, 0,0,0,0, SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE|SWP_FRAMECHANGED)`.
  - For `WS_EX_LAYERED` with per-pixel alpha through DirectComposition, check that the window still draws. If GPUI's swap chain stops presenting with `WS_EX_LAYERED`, drop `WS_EX_LAYERED` and keep `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`: with a DirectComposition (`WS_EX_NOREDIRECTIONBITMAP`) window that is enough for hit-test pass-through. Write which one held in the commit message.
- [ ] **Step 2: macOS.**
  - Open with `WindowKind::PopUp` (GPUI gives a non-activating `NSPanel` at `NSPopUpWindowLevel`, `CanJoinAllSpaces | FullScreenAuxiliary`), with a transparent background.
  - Then get the `NSView` from `HasWindowHandle` (AppKit handle), and from it `view.window()`.
  - Call `setIgnoresMouseEvents(true)` and `setHasShadow(false)`.
  - Position at the corner of the main screen's `visibleFrame`.
- [ ] **Step 3: Unit test** `corner_bounds_inside_visible_area` in `platform.rs` (all platforms, pure): `fn corner_bounds(visible: Bounds<Pixels>, size: Size<Pixels>, corner: OverlayCorner, margin: Pixels) -> Bounds<Pixels>`, checking each corner lands `margin` in from the two edges. Windows and macOS use it; Wayland anchors instead.
- [ ] **Step 4:** Run `cargo test -p dilla-desktop --lib screens::overlay::platform` on Linux. Expected: PASS. Check that both targets compile: `cargo check -p dilla-desktop --target x86_64-pc-windows-msvc` if that target is installed. If not, push and rely on CI `gpui-win-x64` and `gpui-mac-arm64`, and say so in the report.
- [ ] **Step 5:** Commit as "overlay: click-through windows on Windows and macOS". Live checks on Windows and macOS are Jonas's (listed in the PR body): borderless game, click-through, no focus steal, push to talk works.

### Task 6: Docs

**Files:**
- Modify: `docs/user/voice.md` (a section "Who's speaking, over your game" after "Mute, deafen and push to talk", `:141`; add a line to "Known limits", `:568`), `docs/user/screenshots/manifest.json`, README "what works"
- Create: `docs/user/screenshots/voice-overlay.png` from the `native_overlay_two` golden (manifest `shots` entry pointing at that test and frame)

- [ ] **Step 1:** Write the section:
  - what it shows;
  - when it shows;
  - how to turn it on and pick a corner;
  - that it's watch-only;
  - the stream/screen-share note;
  - which desktops support it (KDE Plasma, Hyprland, Sway; not GNOME; not X11);
  - Windows: borderless or windowed games only, not exclusive fullscreen.

  Use the same words as the setting strings.
- [ ] **Step 2:** Run `npm run check:docs-shots`. Expected: `ok`.
- [ ] **Step 3:** Commit as "docs: voice overlay".
