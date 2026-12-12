# Voice panel (desktop alpha.34) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the green voice dock with a Discord-like voice panel. The panel sits flush on the user panel and grows
from its top edge when a call starts. It has a status row (link bars, label, place line, noise suppression, leave), an
action row (camera and share screen, each half the row) and, while the Bot plays, a now-playing section on top.

**Architecture:**
- The panel's pure logic lives in a new `screens/voice/panel.rs`:
  - the status per call state;
  - the tooltip values;
  - first-connected tracking;
  - the panel's timeline (grow, rows, music section, exit).
- `voice::dock` stays the entry point (same signature) and draws through it.
- The motion curves are new pure `*_at` functions in `dilla-desktop-ui/src/motion.rs`. The timeline holds timestamps in
  `VoiceUi`, not in element state, because the exit draws a call that is already gone and a leave can interrupt a grow.
- The noise toggle is a client setting (`voice.noiseLast`) written through `VoicePrefs::set`. That is the path Voice
  settings already uses to apply noise live mid-call.

**Tech Stack:** Rust (`dilla-client`, `dilla-desktop-ui`, `dilla-desktop` on GPUI), TypeScript design sources
(`clients/desktop/design`, `clients/desktop/strings`) and their Node generators.

**Spec:** `docs/superpowers/specs/2026-12-12-voice-panel-design.md` (binding). References:
`docs/design/signal/voice-panel/`. Its open decisions are settled by Jonas 2026-12-12 (rulings R2, R3). R1 follows
the spec's later revision of the same day, which supersedes Jonas's decision 1.

`D/` = `clients/desktop/`, `dd` = `D/dilla-desktop/src/screens`, `ui` = `D/dilla-desktop-ui/src`,
`dc` = `D/dilla-client/src`, `M` = `dd/voice/mod.rs`.

## Findings that shaped the plan

- **The dock today:**
  - `dock` (M:3289) draws a card (`OK_SOFT`, `radius::LG`, `mx(DOCK_INSET)`) wrapped in `up_in(.., motion::DOCK)`,
    with an 8px `BG` band under it (M:3425).
  - `dock_line` (M:3278) is its only caller of `voice.dock.connecting`, and of `voice.dock.paused`.
  - `link_text` stays: the call bar uses it (M:6160).
  - `dock_line` tests: M:6960-6985 and M:7255-7262.
- **The voice UI state:**
  - `VoiceUi` (M:287) holds `dock_name_focus` and the private `client`.
  - `voice::sync` (M:1329) sees every new state and already detects "the call ended" (M:1381).
- **Call state:**
  - `CallPhase` is `Idle | Joining | WaitingForRemove | In` (`#[non_exhaustive]`).
  - `OwnCall::paused()` is `phase == In && error.is_some()`.
  - A lost leaf ends `Idle` with `next` set before the rejoin (`dc/features/voice.rs:1625`, `OwnCall::next`). So a
    rejoin can pass through `Idle`.
- **Noise:**
  - `VoiceValues::with`/`apply` (`dc/features/voice_prefs/values.rs:395-490`) write one key per `Setting`.
  - Voice settings calls `client.voice_prefs().set(Setting::Noise(n))` (`dd/voice_settings/section.rs:843`), and the
    media session applies it live (the session test "changing noise or sensitivity in a call applies now").
- **Components:**
  - `IconButton::pressed(true)` draws accent, plus a 2px accent underline that the design does not have
    (`ui/components/icon_button.rs:157-167`).
  - `WithTooltip` takes a label only, and shows on hover only. The keyboard-focus tip pattern exists:
    `reactions::bar::track_focus_tip` + `tooltip::tip_layer`, both `pub(crate)` in `dilla-desktop-ui`.
- **The compact now-playing row** (`ui/components/bot_admin/now_playing.rs:337-470`):
  - its line is `"{state} · {pos} / {dur}"`, with 13px icons and an `OK_DIVIDER` top border;
  - it rises with `rise_in(.., motion::PLAYER_ROW)`;
  - its progress track is already `HOVER_HI` (#1A1E25).
- **Tokens:**
  - There is one theme (`signal`), so "every theme" is Signal.
  - The contrast pairs live in `D/design/tokens.ts` (`TEXT_PAIRS` :110, `UI_PAIRS` :126) and are tested by
    `D/design/tokens.test.ts`. `design/contrast.ts` only holds the maths (`contrastRatio`, `composite`).
  - `contrastRatio` flattens an rgba background onto black, so "accent on accentSoft" needs an explicit composite onto
    `surface`.
  - Computed ratios, all passing:

    | pair | ratio |
    |---|---|
    | ok/surface | 15.0 |
    | warn/surface | 13.2 |
    | danger/surface | 7.0 |
    | fg2/surface | 6.2 |
    | fgStrong/surfaceHi | 9.3 |
    | fg/#1F242C | 12.7 |
    | accent on accentSoft over surface | 6.3 |

- **The sidebar** is resizable within `[12rem, 24rem]`, so it can be as narrow as 192px
  (`ui/components/shell/panes.rs:8`).
- **The px guard** is `no_window_coordinates_in_screens` in `D/parity/tests/screen.rs:792`, against
  `D/parity/screens-px-baseline.txt`.
- **The strings test conflicts with the spec.** `D/strings/strings.test.ts:152` asserts that `voice.dock.connected` is
  undefined (MP5, 2026-10-21); the spec adds it. Flow 06 (`docs/design/flows/06-voice.md` :15, :96, :288) documents the
  MP5 dock.
- **Shots:**
  - `voice-sim` (M:1128, feature `test-hooks`) can pause a call. It cannot hold a join or set a ping.
  - The docs shot `voice-dock.png` comes from `voice::native_voice_dock`, with crop `[112, 1340, 480, 260]`
    (`docs/user/screenshots/manifest.json:77`).
- **Release notes:** `docs/releases/desktop/0.2.0-alpha.34.md` already exists on this branch, with two bullets.

## Global Constraints

- **Rulings on the spec against the code:**
  - **Paused** is `OwnCall::paused()`, not a phase.
  - **Waiting to rejoin** is `CallPhase::WaitingForRemove`. An unknown future phase draws as connecting.
  - **Connected for the first time** is new per-call tracking (`panel::ConnectedOnce`, Task 3).
  - **The bar pop** (0.2 → 1.3 at 60 % → 1) is a new `bar_pop_at`. `pop_at` keeps its 0.3 → 1.2 → 1.
  - **Colours:**
    - The spec's `#2A3038` is `color::TRACK_OFF` (#2A303A).
    - `#1F242C` is a new token, `hoverAction`.
    - The progress track `#1A1E25` is `color::HOVER_HI`.
  - **Announcements:** connecting, connected, weak, bad and paused are new `call_announcement` logic and strings (Task
    3). The ping is never announced.
  - **Width:** the panel is `w_full()` of the resizable sidebar. There is no fixed 244.
  - **Exit:** the voice UI state keeps the last shown state and draws it for `motion::DOCK_OUT` after the call goes
    idle (Task 7).
  - **Height:** a clipped, top-aligned height helper in `motion.rs`, with pure `*_at` functions and tests (Task 2).
  - **Icon:** `audio-lines` is vendored into `icons.ts` from Lucide 1.57.0, with its SHA-256, then regenerated.
  - **The dock test** at `D/dilla-desktop/tests/voice.rs:174` (`music.top() >= leave.bottom()`) inverts: music now
    sits above the status row.
  - **Docs:** Signal README §5.4's dock bullet (`docs/design/signal/README.md:186-190`) is rewritten. The prototype
    is not edited.
- **Generated files:**
  - Edit `D/design/tokens.ts` and `D/design/icons.ts`, then run `node scripts/gen-gpui-tokens.mjs`.
  - Edit `D/strings/en.ts`, then run `node scripts/gen-gpui-strings.mjs`.
  - Never hand-edit `ui/tokens.rs`, `ui/icon_names.rs`, `ui/assets/icons/*.svg` or `dilla-desktop/src/strings.rs`.
    `--check` on each generator must pass.
- **Ids:**
  - Keep `voice-dock`, `voice-dock-region` (landmark "voice controls"), `voice-dock-name`, `voice-dock-stats` and
    `voice-leave`.
  - Add `voice-dock-noise`, `voice-dock-camera` and `voice-dock-share`. There is no `voice-dock-stage` (R1).
  - Add `voice-dock-ping`, the ping suffix, which the truncation tests need.
- **Reduced motion** (`cx.reduce_motion()`):
  - the panel is drawn at full height at once, and removed at once;
  - there is no stagger, no label swap, no bar pop and no hairline line;
  - the connecting bars stand still, all three `color::WARN`;
  - the music section is drawn or removed at once.
- **Layout:**
  - No `px(<digit>)` in `D/dilla-desktop/src/screens/` (test modules included). The guard is
    `no_window_coordinates_in_screens` (`D/parity/tests/screen.rs:792`). Never raise `screens-px-baseline.txt`.
  - Every new metric is a named constant: in `M`'s metrics module for the panel, and in `now_playing.rs` for the
    compact section.
- **Strings:**
  - New strings go in `D/strings/en.ts`, with exactly the spec's copy, then regenerate.
  - `voice.dock.connecting` changes to "Connecting…". Its only code use is `dock_line` (M:3282), which Task 5 removes.
    Flow 06 documents it, and Task 8 updates that.
- **Contrast:** the new pairs go in `TEXT_PAIRS`/`UI_PAIRS` in `D/design/tokens.ts`, not in `contrast.ts`, which holds
  no pairs. They must pass in every theme (today only `signal`).
- **Privacy:** the panel, the timeline, the announcements and the noise toggle log nothing. Never log a channel name,
  a person, a track title or any id.
- **Wire:** stays 7. No server, protocol or schema change.
- **Cargo and disk:**
  - run one cargo command at a time, with `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg`;
  - never run `cargo clean`;
  - run `npm run target:cap` after each task;
  - check `df -h /home` before `ci:local`.
- **Parity:** regenerate (`DILLA_PARITY_BLESS=1`) only the goldens of fixtures that show the sidebar during a call.
  Task 8 lists every golden that changed.
- **Scope:** never touch anything outside `~/Repositories/dilla`.
- **Git:**
  - stage with `git add <paths>`, then commit with `git commit -s --only <paths> -F <msgfile>`;
  - never `git add -A`, never stash, no `&&` or `;` chains;
  - every commit message ends with:
    `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`
    `Claude-Session: https://claude.ai/code/session_012Nny5K2B969mk49QX3XSXG`
- **Before the push:** `npm run ci:local` runs green.
- **Order:** the tasks run in order. Tasks 2 and 4 touch disjoint crates, so they may run side by side, with their
  cargo commands one at a time.

## Rulings

- **R1: two action buttons until the soundboard ships** (spec 2026-12-12, supersedes Jonas's decision 1).
  - The action row is camera and share only, each half the row (`flex_1`).
  - The third slot is meant for the soundboard (`2026-12-12-soundboard-design.md`, interface-only, not planned here).
    Draw no dead or disabled third button, even though the reference PNGs show three.
  - There is no "open the call" button, and no `voice-dock-stage` or `voice.dock.stage`. The status block
    (`voice-dock-name`) still opens the call.
  - The soundboard's `layout-grid` icon is not vendored, and the "soundboard open" on state is not built.
- **R2 (Jonas 2026-12-12): the noise button.**
  - A press switches between Off and the last mode that was not Off, or Lightweight if there was none.
  - The mode is still chosen in Voice settings.
  - The last non-Off mode is stored as `voice.noiseLast`, and the change applies live, as a mid-call change in Voice
    settings does.
  - The button reports pressed when noise is not Off.
- **R3 (Jonas 2026-12-12): the rates.** The upload and download rates move to the tooltip only. The visible line is
  "{place}" or "{place} · {ping}".
- **R4: the last mode follows every change.** A `Setting::Noise(Off)` records the mode it turns off, so a person on
  Automatic who turns noise off from the panel gets Automatic back. A non-Off setting records itself.
  `voice.noiseLast` never holds `off`; an unreadable value reads as Lightweight.
- **R5: camera and share follow the DM call toolbar.** They call `toggle_share(ShareKind::Camera | ShareKind::Screen,
  ..)` directly, as the DM call toolbar does. The stage's quality menu belongs to the stage, so the panel does not open
  it. Neither button is drawn disabled (the stage's are not either): `toggle_share` already refuses a start outside a
  live call.
- **R6: one owner for the music section.** The compact now-playing variant draws the whole 58px section: its hairline,
  fill and paddings. The dock only clips its height. The status section draws its own top hairline. So a panel with
  music is 58 + 95 = 153px.
- **R7: the exit.**
  - The panel's exit plays only when the call ends (the phase goes `Idle`). It plays from the panel's current height,
    so a leave mid-grow shrinks from where it is.
  - The panel stays drawn on the call's own stage (R13), so moving there changes nothing, and a call that ends there
    plays the exit like anywhere else.
  - A panel that is drawn again during its exit (a rejoin through `Idle`, a move) grows from its current height and
    does not replay its rows.
  - During the exit the panel draws the retained state with inert controls: no handlers, no Tab stops. A music
    section that was showing shrinks as fill and hairline only, because its row comes from the live Bot state, which
    is gone.
- **R8: what replays on a rejoin.** First-connected is remembered per channel. It is cleared only when the call goes
  `Idle` with no `next`, which is a real leave. A rejoin or a reopen of the same channel never replays the swap, the
  pop or the line. A window that first sees the call already `In` plays none of them.
- **R9: announcements** (Task 3).
  - A label change is said once:
    - "Connecting to {where}." when a join starts;
    - "Weak connection.", "Bad connection.", "Voice connected." (a recovery), and "Call paused.".
  - The first `In` keeps today's "You joined {where}." and adds nothing.
  - A rejoin's wait keeps "Rejoining {where}…" and adds no "Connecting".
  - Every weak, bad and recovery change is said when it happens, with no rate limit (Jonas 2026-12-12: "Every
    change").
  - "Call paused." is not said while the call's own stage is the route, because the stage's paused notice speaks
    there. It is said everywhere else (Jonas 2026-12-12: "say it once").
- **R10: the place line.** It is two runs: the place (ellipsis, shrinks) and the ping suffix (never shrinks). The suffix
  is `tf("voice.dock.where", place = "", ping)`, which is " · 3 ms"; a test pins that the string starts with
  `{place}`. The compact time line ellipsizes at the narrowest sidebar, so it never runs under the controls.
- **R11: new motion tokens.** The spec's other durations become tokens too, so that no duration is a literal:
  - `dockRowStagger` 50ms;
  - `dockRowOut` 100ms;
  - `dockPulse` 600ms;
  - `dockBarStagger` 60ms;
  - `dockEdge` 900ms.

  The row fades use the CSS keyword `ease-out` (`motion::CSS_EASE_OUT`), as the reference's `ease-out` does. The
  rises use `motion::EASE_OUT`.
- **R12: shots for Jonas.** Two `voice-sim` commands are added (feature `test-hooks`):
  - `joining <own person>` holds the own call at `Joining`;
  - `link <own person> <ms>` sets the ping, a loss of 0 and a rate of (2, 56).

  They let the connecting, connected and weak states be shot.

- **R13: the panel shows on the call's own stage too** (Jonas 2026-12-12: "the new design should be visible even if
  you are in a voice channel"). This overrides the spec's "`dock_shown` is unchanged".
  - `dock_shown` becomes "the call is not `Idle`", for every route; its doc and tests say so.
  - On the stage the panel sits under the sidebar's list as everywhere else. The stage keeps its own bar and controls.
  - Pressing the status block on the call's own stage keeps calling `open_call`, which is then a no-op focus of the
    stage; it is not disabled.
  - While the Bot plays, the panel's music section shows on the stage too, beside the stage's own now-playing bar.

## Review Focus

1. **A call left while the panel is still growing.** It shrinks from its current height, never jumps to full or
   vanishes. *(Task 7 `a_leave_mid_grow_shrinks_from_the_current_height`.)*
2. **Music starting or ending during the join, or during the exit.** The status rows never move, and the panel's
   height is `fraction × (95 + 58 × music)`. *(Task 7 `music_during_the_grow_adds_its_height_on_top`.)*
3. **A long channel name and a long paused track at the narrowest sidebar (192px).** The place truncates and the ping
   stays whole. The title and the time line end before play/pause. *(Task 5
   `a_long_place_truncates_and_the_ping_stays_at_the_narrowest_sidebar`, Task 6
   `the_compact_row_stays_clear_of_its_controls_at_the_narrowest_sidebar`.)*
4. **A rejoin (`Idle` with `next`, then `WaitingForRemove`, then `In`) after being connected.** No swap, pop or line
   replays, and the panel does not collapse. *(Task 3 `a_rejoin_after_a_connect_is_not_first_connected`, Task 7
   `a_reopen_during_the_exit_grows_from_the_current_height_and_keeps_its_rows`.)*
5. **Reduced motion turned on mid-call, and a call ended while its own stage is open.** A running grow or exit snaps
   to its end state; on the stage the panel stays and a leave there plays the exit (R13). *(Task 7
   `reduced_motion_mid_grow_snaps_and_an_exit_is_not_drawn`, `the_panel_stays_on_the_stage_and_a_leave_there_plays_the_exit`.)*

---

### Task 1: Tokens, icon and contrast (sonnet; TS + generator, one cargo check)

**Files:**
- `D/design/tokens.ts`:
  - `ColorTokens` and `themes.signal`: add `hoverAction: '#1F242C'`;
  - `motion` (:229): change `dock` to `'380ms'`, and add a commented line with the new durations;
  - `TEXT_PAIRS` and `UI_PAIRS`.
- `D/design/tokens.test.ts`.
- `D/design/icons.ts`: the SHA table, and the `'audio-lines'` entry.
- Regenerated: `ui/tokens.rs`, `D/design/tokens.css`, `ui/icon_names.rs` and `ui/assets/icons/audio-lines.svg`.

**Interfaces:**
- Produces:
  - `tokens::motion::{DOCK (380ms), DOCK_OUT, DOCK_ROW_DELAY, DOCK_ROW_STAGGER, DOCK_ROW_FADE, DOCK_ROW_OUT, DOCK_PULSE,
    DOCK_BAR_STAGGER, DOCK_EDGE}`, with the values `dockOut '220ms'`, `dockRowDelay '60ms'`, `dockRowStagger '50ms'`,
    `dockRowFade '260ms'`, `dockRowOut '100ms'`, `dockPulse '600ms'`, `dockBarStagger '60ms'`, `dockEdge '900ms'`;
  - `tokens::color::HOVER_ACTION`;
  - `IconName::AudioLines`.
- Pairs:
  - `TEXT_PAIRS` adds `['ok','surface']`, `['warn','surface']`, `['danger','surface']`, `['fg2','surface']`.
  - `UI_PAIRS` adds `['fgStrong','surfaceHi']` (the action icon) and `['fg','hoverAction']` (the hovered icon).

- [ ] **Step 1: Write the failing tests.** In `tokens.test.ts`:
  ```ts
  it('voice panel: the hover fill and the motion durations', () => {
    assert.strictEqual(themes.signal.hoverAction, '#1F242C');
    assert.strictEqual(structural.motion.dock, '380ms');
    assert.strictEqual(structural.motion.dockOut, '220ms');
    assert.strictEqual(structural.motion.dockRowDelay, '60ms');
    assert.strictEqual(structural.motion.dockRowFade, '260ms');
  });
  it('voice panel: accent on accentSoft over surface is at least 3:1', () => {
    for (const n of names) assert.ok(contrastRatio(themes[n].accent, composite(themes[n].accentSoft, themes[n].surface)) >= 3);
  });
  ```
  Also assert that the four new text pairs and two UI pairs are in the arrays (the existing loop then checks their
  ratios).
- [ ] **Step 2:** run `node --test clients/desktop/design/tokens.test.ts` and confirm that the new tests fail.
- [ ] **Step 3: Vendor the icon.** Download `https://raw.githubusercontent.com/lucide-icons/lucide/1.57.0/icons/audio-lines.svg`
  into the scratchpad, then:
  - run `sha256sum` on it and add `icons/audio-lines.svg  <hash>` to the header table;
  - copy its child elements verbatim into `'audio-lines': [...]` with a `// Voice panel (2026-12-12): noise suppression.`
    comment.

  It is not Feather-derived, so the Feather list stays as it is.
- [ ] **Step 4:** add the tokens and pairs, then run `node scripts/gen-gpui-tokens.mjs`.
- [ ] **Step 5:** run these. All pass:
  - `node --test clients/desktop/design/*.test.ts scripts/gen-gpui-tokens.test.mjs`;
  - `node scripts/gen-gpui-tokens.mjs --check`;
  - `cargo test -p dilla-desktop-ui --lib tokens --locked`.
- [ ] **Step 6:** run `npm run target:cap`, then commit `design: voice panel tokens, the audio-lines icon and its
  contrast pairs`.

### Task 2: The panel's motion functions (opus; `dilla-desktop-ui` only)

**Files:** `ui/motion.rs` (beside `up_in` :730, `pop_at` :470), and its `mod tests`.

**Interfaces:**
- Consumes: Task 1's `motion::*` tokens, and the existing `cubic_bezier`, `after`, `CSS_EASE_OUT` and
  `motion::EASE_OUT`.
- Produces (all `pub`; a run of zero is over at once and gives the settled value):
  - `pub const PANEL_ROW_RISE_PX: f32 = 12.0; pub const MUSIC_ROW_RISE_PX: f32 = 8.0; pub const LABEL_SWAP_PX: f32 = 6.0;`
  - `pub fn height_at(from: f32, to: f32, elapsed: Duration, run: Duration, curve: [f32; 4]) -> f32`: from `from` to
    `to` on `curve`.
  - `pub fn row_in_at(elapsed: Duration, delay: Duration, rise: Duration, fade: Duration, rise_px: f32) -> (f32, f32)`:
    the (opacity, offset down in px). After `delay`, the opacity runs 0 → 1 over `fade` on `CSS_EASE_OUT`, and the
    offset runs `rise_px` → 0 over `rise` on `EASE_OUT`.
  - `pub fn row_out_at(elapsed: Duration, fade: Duration, sink: Duration, rise_px: f32) -> (f32, f32)`: the opacity runs
    1 → 0 linear over `fade`; the offset runs 0 → `rise_px` over `sink` on `EASE_OUT`.
  - `pub struct LabelSwap { pub out_opacity: f32, pub out_offset: f32, pub in_opacity: f32, pub in_offset: f32 }` and
    `pub fn label_swap_at(elapsed: Duration, run: Duration) -> LabelSwap`:
    - the outgoing label runs 0 → `-LABEL_SWAP_PX` and 1 → 0;
    - the incoming label runs `LABEL_SWAP_PX` → 0 and 0 → 1;
    - offsets are on `EASE_OUT`, opacities on `CSS_EASE_OUT`.
  - `pub fn bar_pop_at(elapsed: Duration, run: Duration, curve: [f32; 4]) -> f32`: 0.2 → 1.3 at 60 % → 1, the curve
    per segment.
    - `pop_at` and `bar_pop_at` share one private `fn keyframe_pop(from: f32, peak: f32, peak_at: f32, elapsed, run,
      curve) -> f32`.
    - `pop_at`'s results do not change.
  - `pub fn hairline_sweep_at(elapsed: Duration, run: Duration, curve: [f32; 4]) -> (f32, f32)`: the (width fraction,
    opacity).
    - For `t < 0.55`: `(curve(t/0.55), 1)`.
    - After that: `(1, 1 - curve((t-0.55)/0.45))`.
    - At and after the end: `(1, 0)`. A zero run also gives `(1, 0)`, which draws nothing.
  - `pub fn clipped_height(content: impl IntoElement, height: f32) -> gpui::Div`: a `div().h(px(height))
    .overflow_hidden().flex().flex_col()`, with `content` at its natural height (`flex_none`), aligned to the top.
  - `pub fn offset_style<E: Styled>(el: E, opacity: f32, offset: f32) -> E`: `el` untouched at `(1, 0)`, else
    `.relative().top(px(offset)).opacity(opacity)`.
  - `pub fn run_unless_reduced(run: Duration, cx: &App) -> Duration`: `Duration::ZERO` under `cx.reduce_motion()`.

- [ ] **Step 1: Write the failing tests** (RED), in `motion.rs` `mod tests`:
  - `height_runs_from_its_start_to_its_end`:
    - `height_at(0.,1.,0ms,380ms,EASE_OUT) == 0`;
    - `== 1` at 380ms;
    - `height_at(0.4,0.,0ms,220ms,EASE_OUT) == 0.4`;
    - it is monotonic over 20 samples;
    - a zero run gives `to`.
  - `the_status_row_waits_for_its_delay_then_rises_12px`:
    - `row_in_at(59ms, 60ms, 380ms, 260ms, 12.) == (0., 12.)`;
    - at `60+260ms` the opacity is 1;
    - at `60+380ms` the offset is 0;
    - the action row at `delay 110ms` is still `(0., 12.)` at 100ms.
  - `a_row_leaves_by_fading_in_100ms_and_sinking`:
    - `row_out_at(50ms,100ms,220ms,12.).0 ≈ 0.5` (linear);
    - `.0 == 0` at 100ms;
    - `.1 == 12` at 220ms.
  - `the_label_swap_crosses_6px`:
    - at 0: `out=(1,0)` and `in=(0,6)`;
    - at 220ms: `out=(0,-6)` and `in=(1,0)`.
  - `the_bar_pop_overshoots_to_1_3`:
    - `bar_pop_at(0) == 0.2`;
    - `≈ 1.3` at 60 % of 450ms;
    - `== 1` at 450ms;
    - `pop_at` still gives 0.3, 1.2 and 1 at the same points.
  - `the_hairline_draws_in_55_percent_then_fades`:
    - at 0: `(0,1)`;
    - at 495ms of 900ms: `(1,1)`;
    - at 900ms: `(1,0)`;
    - a zero run gives `(1,0)`.
  - `every_panel_function_is_settled_for_a_zero_run`: the reduced-motion contract. Each function with
    `Duration::ZERO` runs returns its end value.
- [ ] **Step 2:** run `cargo test -p dilla-desktop-ui --lib motion --locked` and confirm that the new tests fail.
- [ ] **Step 3:** implement as specified. Doc comments cite the spec's Motion section.
- [ ] **Step 4:** run `cargo test -p dilla-desktop-ui --lib motion --locked`. It passes, the existing tests included.
- [ ] **Step 5:** run `npm run target:cap`, then commit `ui: the voice panel's height, row, swap, pop and sweep motion`.

### Task 3: Panel status, strings, first-connected and announcements (opus; pure logic)

> **Pre-flight rulings (2026-12-12):**
> - **F7:** `link_details` returns `[(key, value)]`, and the drawing site in Task 5 calls `t(key)`.
> - **F8:** drop this task's edit of the `dock_line` test; Task 5 deletes `dock_line` and its tests.


**Files:**
- Create `dd/voice/panel.rs`, with `pub mod panel;` in M.
- `D/strings/en.ts` (by `voice.dock.*` :672 and `voice.announce.*` :710), `D/strings/strings.test.ts` (:140-154), and
  the regenerated `dilla-desktop/src/strings.rs`.
- `dd/shell.rs`: `CallHeard` (:2578), its construction (:1566-1585), `call_announcement` (:2594), and its tests (:2690+).

**Interfaces:**
- Consumes: `link_quality`, `LinkQuality`, `ping_text` and `call_place` (M), and `OwnCall`.
- Produces (in `panel.rs`):
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum PanelLabel { Connecting, Connected, Weak, Bad, Paused }`.
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum BarTint { Ok, Warn, Danger, Off }`.
  - `#[derive(Clone, Debug, PartialEq)] pub struct PanelStatus { pub label: PanelLabel, pub bars: [BarTint; 3], pub pulse: bool, pub place: String, pub ping: Option<String> }`,
    where `ping` is the suffix " · 3 ms".
  - `pub fn panel_status(call: &OwnCall, place: &str) -> PanelStatus`. Its table is the spec's states table:

    | call | label | bars | pulse | ping suffix |
    |---|---|---|---|---|
    | `Joining`, `WaitingForRemove`, any other non-`In` phase | Connecting | `[Warn; 3]` | yes | `None` |
    | `In` and paused | Paused | `[Warn; 3]` | no | `None` |
    | `In`, ping and loss read, `LinkQuality::Poor` | Weak | `[Warn, Warn, Off]` | no | when the ping is read |
    | `In`, ping and loss read, `LinkQuality::Bad` | Bad | `[Danger, Off, Off]` | no | when the ping is read |
    | `In`, otherwise (good, or not read yet) | Connected | `[Ok; 3]` | no | when the ping is read |

  - `pub fn label_text(label: PanelLabel) -> &'static str`: the `voice.dock.*` label strings.
  - `pub fn label_of(call: &OwnCall) -> Option<PanelLabel>`: `None` while `Idle`.
  - `pub const UNREAD: &str = "—";`
  - `pub fn link_details(call: &OwnCall) -> [(&'static str, String); 4]`: the keys `voice.dock.details.ping`,
    `.upload`, `.download` and `.loss`, with the values "3 ms" (`ping_text`), "2 kb/s", "56 kb/s" and "0 %". An unread
    value is `UNREAD`.
  - `#[derive(Default)] pub struct ConnectedOnce { channel: Option<ChannelId>, connecting: bool, at: Option<Instant> }`.
    - `pub fn observe(&mut self, call: &OwnCall, now: Instant)`. `at` is set to `now` only when the call reaches `In`
      on a channel other than `self.channel`, after this tracker saw it `Joining` or `WaitingForRemove`.
    - It resets only on `Idle` with `next == None`.
    - `pub fn since(&self, now: Instant) -> Option<Duration>`.
- Strings (exact copy):
  - Added:
    - `voice.dock.connected` "Voice connected";
    - `voice.dock.weak` "Weak connection";
    - `voice.dock.bad` "Bad connection";
    - `voice.dock.pausedLabel` "Call paused";
    - `voice.dock.where` "{place} · {ping}";
    - `voice.dock.noise` "noise suppression".
  - The tooltip: `voice.dock.details.ping` "Ping", `.upload` "Upload", `.download` "Download", `.loss` "Packet loss",
    `.kbps` "{kbps} kb/s" and `.lossValue` "{pct} %".
  - The announcements:
    - `voice.announce.connecting` "Connecting to {where}.";
    - `voice.announce.connected` "Voice connected.";
    - `voice.announce.weak` "Weak connection.";
    - `voice.announce.bad` "Bad connection.";
    - `voice.announce.paused` "Call paused.".
  - Changed: `voice.dock.connecting` becomes "Connecting…".
- Shell:
  - `CallHeard` gains `label: Option<PanelLabel>` and `place: Option<String>` (`call_place` while not idle).
  - `fn call_announcement(before: &CallHeard, now: &CallHeard, on_own_stage: bool) -> Option<String>`. Its precedence:
    1. rejoining;
    2. joined or left;
    3. a label change (R9);
    4. deafen;
    5. mute.
  - The shell passes `on_own_stage` (the route is the call's own stage; computed from the route, not from
    `dock_shown`, which no longer looks at the route). It only drops
    "Call paused."; every other sentence is said on the stage too.

- [ ] **Step 1: Write the failing tests** (RED):
  - In `panel.rs` `mod tests`:
    - `each_state_has_its_label_bars_and_line`: one assertion per row of the table above. Build each case with
      `OwnCall { phase, ping_ms, loss_pct, error, .. }`. For example, `In` with 248 ms and 0.0 gives
      `(Weak, [Warn, Warn, Off], ping: Some(" · 248 ms"))`; `In` with `error` set gives `Paused`, no ping.
    - `the_line_is_the_place_alone_before_a_ping`: `In`, no ping gives `ping == None`, `label == Connected`.
    - `the_where_string_starts_with_the_place`:
      `assert!(t("voice.dock.where").starts_with("{place}"))`.
    - `the_tooltip_says_dash_for_an_unread_value`:
      - a fresh `In` gives all four values `"—"`;
      - with `ping 3, rate (2,56), loss 0.0` the values are `["3 ms","2 kb/s","56 kb/s","0 %"]`.
    - `connecting_then_in_is_first_connected_once`:
      - `Joining`, then `In` at t0, gives `since(t0+1s) == Some(1s)`;
      - a second `observe(In)` keeps `t0`.
    - `a_rejoin_after_a_connect_is_not_first_connected`: Review Focus 4. Feed `Joining`, then `In`@t0, then
      `Idle{next: Some(ch)}`, then `WaitingForRemove`, then `In`@t1. Then `since(t1) == Some(t1 - t0)`.
    - `a_call_already_in_when_first_seen_is_not_first_connected`: the first observe is `In`, so `since == None`.
    - `a_real_leave_forgets_the_channel`: after `Idle{next: None}`, `Joining`, `In`@t2, `since(t2) == Some(0)`.
  - In `shell.rs` tests:
    - `a_join_says_connecting_then_joined`;
    - `a_drop_to_weak_is_said_once_and_the_ping_never_is` (a ping change with the same label says nothing);
    - `every_quality_change_is_said`: Connected to Weak to Connected to Bad gives four sentences, with no gap;
    - `call_paused_is_not_said_on_the_call_s_own_stage`: `on_own_stage = true`, In to paused gives `None`, and
      `on_own_stage = false` gives "Call paused.";
    - `a_rejoin_says_rejoining_not_connecting`;
    - `paused_is_said`.
    - The existing call_announcement tests pass with `on_own_stage: false` and a `label` that does not change.
  - In `strings.test.ts`:
    - rename the MP5 test's last asserts. Keep `!Object.values(table).includes('voice connected')` (lower case) and
      drop the `voice.dock.connected` undefined assert, with a comment naming the spec, 2026-12-12;
    - add `it('voice panel 2026-12-12: the panel's copy', ...)`, asserting every new key's exact value and
      `voice.dock.connecting === 'Connecting…'`.
- [ ] **Step 2:** run these and confirm that the new tests fail:
  - `node --test clients/desktop/strings/strings.test.ts`;
  - `cargo test -p dilla-desktop --lib screens::voice::panel --locked`.
- [ ] **Step 3:** implement:
  - add the strings and run `node scripts/gen-gpui-strings.mjs`;
  - write `panel.rs` and the shell changes;
  - `dock_line` keeps compiling until Task 5 removes it. Its test `the_dock_says_connecting_while_a_rejoin_waits`
    changes "connecting" to "Connecting…".
- [ ] **Step 4:** run these. All pass:
  - `node --test clients/desktop/strings/*.test.ts scripts/gen-gpui-strings.test.mjs`;
  - `cargo test -p dilla-desktop --lib screens::voice --locked`;
  - `cargo test -p dilla-desktop --lib screens::shell --locked`.
- [ ] **Step 5:** run `npm run target:cap`, then commit `desktop: the voice panel's states, copy and announcements`.

### Task 4: The noise toggle's state (sonnet; `dilla-client` only; may run beside Task 2)

**Files:** `dc/features/voice_prefs/values.rs`: the key consts (:17), `VoiceValues` (:240), `Default`, `read`, `with`
and `apply`, and its tests.

**Interfaces:**
- Produces:
  - `pub const NOISE_LAST: &str = "voice.noiseLast";`
  - `VoiceValues.noise_last: NoisePreference`, never `Off`. The default is `Lightweight`; an `off` or unreadable stored
    value reads as `Lightweight`.
  - `impl VoiceValues { pub fn noise_toggled(&self) -> NoisePreference }`: `noise_last` when `noise == Off`, else `Off`.
  - `with(Setting::Noise(n))` sets `noise_last` to `n` when `n != Off`, and to the outgoing `self.noise` when `n == Off`
    and `self.noise != Off` (R4).
  - `apply(Setting::Noise(_))` writes both `NOISE` and `NOISE_LAST`.
- The live apply is unchanged: the panel calls `client.voice_prefs().set(Setting::Noise(values.noise_toggled()))`
  (Task 5).

- [ ] **Step 1: Write the failing tests** (RED), in `values.rs` tests:
  - `the_toggle_goes_off_and_back_to_the_last_mode`:
    - `Automatic` → `with(Noise(Off))` gives `noise_last == Automatic`;
    - `noise_toggled() == Automatic`;
    - from `Lightweight`, `noise_toggled() == Off`.
  - `the_toggle_defaults_to_lightweight`: default values with `noise = Off` give `noise_toggled() == Lightweight`.
  - `the_last_mode_survives_a_reopen`: `apply(Noise(Automatic))`, then `apply(Noise(Off))`, then
    `read(reopened).noise_last == Automatic`.
  - `a_stored_off_last_mode_reads_as_lightweight`: `prefs.set(NOISE_LAST, "off")` gives `Lightweight`.
- [ ] **Step 2:** run `cargo test -p dilla-client --lib features::voice_prefs --locked` and confirm that the new tests
  fail.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** run `cargo test -p dilla-client --lib features::voice_prefs --locked` (the session test "changing noise
  or sensitivity in a call applies now" included). It passes.
- [ ] **Step 5:** run `npm run target:cap`, then commit `client: remember the last noise mode for the call panel's
  toggle`.

### Task 5: The panel's layout (opus; after Tasks 1-4)

> **Pre-flight rulings (2026-12-12):**
> - **F1:** this task owns R13. `dock_shown` becomes `phase != Idle || next.is_some()`, which takes no route. Rewrite its
>   tests at `screens/voice/mod.rs` ~7209-7247 to match: shown on the call's own stage, hidden only when truly idle.
> - **F2:** `Idle` with `next` set (a rejoin through Idle) counts as shown, so a rejoin never collapses the panel
>   (Review Focus 4).
> - **F3:** keep today's `up_in` wrapper until Task 7 replaces it. Every geometry test in this task (95px, two half
>   buttons, truncation, Tab order) runs with reduced motion on, so the bounds are final at the first frame.
> - **F8:** delete the `voice.dock.paused` key, with its TS source and strings test, together with `dock_line`.


**Files:**
- `M`:
  - the metrics module (:74-79): replace `DOCK_INSET` and `DOCK_PAD`; keep `DOCK_GAP` and `DOCK_CONTROLS_GAP`;
  - `dock` (:3289-3428): rewritten to draw through `panel.rs`;
  - remove `dock_line` and its tests;
  - move `a_paused_call_says_paused` to `panel_status`.
- `dd/voice/panel.rs`: the draw functions.
- `ui/components/tooltip.rs`: the details tooltip and the focus show.
- `ui/components/icon_button.rs`: `pressed_mark`.
- `D/dilla-desktop/src/slots.rs:274-278` (doc comment only), and `dd/shell.rs:1866` and `:1893` (comments only).
- `D/dilla-desktop/tests/voice.rs` :114-176 and new tests.

**Interfaces:**
- Consumes:
  - Tasks 1-4;
  - `toggle_share` (M:2672), `open_call` (M:720, the status block only), `leave` and `call_room`;
  - `VoiceUi.client` (a child module may read the private field).
- Metrics (in M's metrics module, each with a doc line naming the spec):
  - `PANEL_PAD_Y = 10.0`, `PANEL_PAD_X = 8.0`, `PANEL_ROW_INSET = 6.0`;
  - `STATUS_ROW_H = 34.0`, `ACTION_ROW_H = 32.0`, `ACTION_GAP = 6.0`, `ACTION_GLYPH = 16.0`;
  - `LINK_BARS_W = 16.0`, `LINK_BARS_H = 14.0`, `LINK_BAR_W = 3.0`, `LINK_BAR_GAP = 2.0`, `LINK_BAR_RADIUS = 1.0`,
    `LINK_BAR_HEIGHTS: [f32; 3] = [5.0, 9.0, 13.0]`;
  - `PANEL_LINE_H = 16.0`;
  - `PANEL_H = 95.0` (1 + 10 + 34 + 8 + 32 + 10).
- In `tooltip.rs`:
  - `pub const DETAILS_W: f32 = 200.0;`
  - `WithTooltip::rows(self, rows: Vec<(SharedString, SharedString)>) -> Self`: the tip is a `DETAILS_W`-wide box with
    one row per pair. The label is left in `FG_2`, the value right in `FG`, at `text::XS` on 16px lines.
  - `WithTooltip::focus(self, focused: bool) -> Self`: keyboard focus shows it after `SHOW_DELAY` (reuse
    `reactions::bar::track_focus_tip`; Escape hides it as there).
- `IconButton::pressed_mark(self, mark: bool) -> Self` (default `true`): `false` drops the 2px underline.
- In `panel.rs`:
  - `pub(super) fn draw(state: &AppState, music: Option<AnyElement>, live: bool, now: Instant, window: &mut Window, cx: &mut App) -> AnyElement`.
  - `live == false` draws inert controls (Task 7's exit).
  - Task 7 wraps the result in the timeline.

What it draws (the reference is `png/states.png`):

- **The region:** `voice-dock-region` (landmark `voice.dock.region`), `w_full()`, `bg(SURFACE)`.
  - The music section comes first (Task 6 draws it; here it is drawn as given).
  - Then the status section: a 1px `HAIRLINE` top border, `PANEL_PAD_Y` top and bottom, `PANEL_PAD_X` at the sides,
    and `DOCK_GAP` between its rows. It has no radius, no inset and no band under it.
  - The whole panel is `tracked_box("voice-dock", ..)`.
- **The status row** (`STATUS_ROW_H`, `pl(PANEL_ROW_INSET)`, `DOCK_GAP` gaps, items centred):
  - **The link bars:** `LINK_BARS_W`×`LINK_BARS_H`, bottom aligned, with `BarTint` mapped to `OK`, `WARN`, `DANGER` and
    `TRACK_OFF`. Under `status.pulse` each bar's height is `h × bar_scale(t, DOCK_PULSE, i)`, through a repeating
    `with_animation` at `EQUALISER_FPS`. Under reduced motion the bars stand at full height.
  - **The status block:** the existing `voice-dock-name` button, keeping its focus handle, its keys and its name
    `nav.call.open`. It holds:
    - the label: `label_text`, `text::UI`, `WEIGHT_LABEL`, `PANEL_LINE_H`, coloured `OK`, `WARN` or `DANGER` per the
      spec;
    - the place line, `voice-dock-stats`: `FG_2`, `text::META`, `PANEL_LINE_H`. It is two runs: the place
      (`.ellipsis()`, `min_w_0`) and `voice-dock-ping`, the suffix (`flex_none`). Its a11y label is `link_spoken` once
      the ping and the loss are read, as today.

    The block is wrapped in `WithTooltip::new("voice-dock-details", ..).rows(link_details(..)).focus(name focused)`.
  - **The controls** (`DOCK_CONTROLS_GAP` apart):
    - `voice-dock-noise`: an `IconButton(AudioLines, t("voice.dock.noise"))`, `S28`, `.pressed(noise != Off)`,
      `.pressed_mark(false)`. On click it calls `client.voice_prefs().set(Setting::Noise(values.noise_toggled()))`.
      Without a client it does nothing.
    - `voice-leave`: unchanged.
- **The action row** (R1: `ACTION_ROW_H`, two `flex_1` buttons, each half the row, `ACTION_GAP` apart, `radius::MD`, `ACTION_GLYPH` icons):
  - `voice-dock-camera`: `Video`, `voice.cameraOn`, `toggle_share(Camera)`.
  - `voice-dock-share`: `MonitorUp`, `voice.shareOn`, `toggle_share(Screen)`.

  Each button:
  - is off with `SURFACE_HI` and a `FG_STRONG` icon;
  - is hovered with `HOVER_ACTION` and `FG`;
  - is on with `ACCENT_SOFT` and `ACCENT`; camera and share report `.toggled(on)`;
  - has `tab_index(0)`, a `focus_visible` ring, and a name tooltip.
- **Tab order:** the music section's play/pause and skip (when music plays), the status block, noise, leave, camera,
  share. This is DOM order.

- [ ] **Step 1: Write the failing tests** (RED), in `tests/voice.rs`:
  - Rewrite `the_dock_leaves_the_call_s_own_stage_and_holds_now_playing` as
    `the_dock_shows_on_every_route_in_a_call_and_holds_now_playing` (R13):
    - same routes, but `voice-dock` is now present on the call's own stage too, and absent only when idle;
    - `music` is inside `dock`;
    - `assert!(music.bottom() <= name.top(), "above the status row")`, with `name = voice-dock-name`.
  - `the_panel_is_95px_and_spans_the_sidebar`, in a host whose width is 244 (`px` literals are fine in `tests/`): the
    panel's bounds are `w == 244` and `h == 95` with no music.
  - `the_panel_controls_do_what_they_say`:
    - the action row holds exactly two buttons, each half its width (within 1px), and no `voice-dock-stage` exists;
    - press `voice-dock-noise` with a client stand-in or prefs; the published `voice_prefs.values.noise` flips to `Off`
      and back to the previous mode;
    - `voice-dock-camera` and `voice-dock-share` with `voice.share.camera = true` report `toggled == Some(true)`
      through the a11y probe the file's other toggle tests use;
    - with no media session a press changes nothing and does not panic.
  - `the_noise_button_reports_pressed_unless_off`.
  - `a_long_place_truncates_and_the_ping_stays_at_the_narrowest_sidebar` (Review Focus 3):
    - a host 192 wide, an 80-character channel name, `ping_ms = Some(248)`;
    - `voice-dock-ping`'s bounds are within `voice-dock-stats`, and its right edge is `<=` `voice-dock-noise`'s left
      edge;
    - its width is the width of " · 248 ms" drawn alone, so it is not truncated.
  - `the_tab_order_runs_name_noise_leave_camera_share`: Tab from `voice-dock-name` visits the four in order, and the
    next Tab leaves the panel.
  - The existing `the_call_panel_name_opens_the_call` and `leaving_from_the_dock_releases_the_call_media` stay
    unchanged and green.
  - In `tooltip.rs` tests: `details_rows_are_200_wide_with_label_and_value`.
- [ ] **Step 2:** run `cargo test -p dilla-desktop --features automation --test voice dock panel --locked` and confirm
  that the new tests fail.
- [ ] **Step 3:** implement. Replace the comments the spec reverses:
  - M:3327 ("the dock holds leave only"): camera and share are in the panel (spec, 2026-12-12);
  - M:3407 (the band): there is no band;
  - M:3321 (the tinted line): quality is in the bars and the label.
- [ ] **Step 4:** run these. All pass:
  - `cargo test -p dilla-desktop --features automation --test voice --locked`;
  - `cargo test -p dilla-desktop --lib screens::voice --locked`;
  - `cargo test -p dilla-desktop-ui --lib components --locked`;
  - `cargo test -p dilla-parity --test screen no_window_coordinates_in_screens --locked`.
- [ ] **Step 5:** run `npm run target:cap`, then commit `desktop: the voice panel replaces the dock card`.

### Task 6: The now-playing section (sonnet; `dilla-desktop-ui`, then one test in `tests/voice.rs`)

> **Pre-flight ruling F3 (2026-12-12):** the 153px and title-truncation tests run with reduced motion on.


**Files:** `ui/components/bot_admin/now_playing.rs`: `compact` (:337), `compact_unavailable` (:427), the module doc
(:1-10), and the tests (:955).

**Interfaces:**
- Produces:
  - Constants: `COMPACT_PAD_Y = 10.0`, `COMPACT_PAD_X = 8.0`, `COMPACT_INSET = 6.0`, `COMPACT_ROW_H = 28.0`,
    `COMPACT_BAR_GAP = 6.0`, `COMPACT_BAR = 3.0`, `COMPACT_BUTTON = 26.0`, `COMPACT_BUTTON_GAP = 2.0`,
    `COMPACT_GLYPH = 14.0`, `COMPACT_TIME_LINE = 14.0`, `pub const COMPACT_H: f32 = 58.0`.
  - `pub fn compact_time(paused_word: Option<&str>, position_s: f64, duration_s: f64) -> String`. It gives
    "{pos} / {dur}" while playing, and "{paused} · {pos} / {dur}" while paused.
- The section is `COMPACT_H` tall:
  - a 1px `HAIRLINE` top border (replacing `OK_DIVIDER`), fill `SURFACE`, `COMPACT_PAD_Y` at top and bottom,
    `COMPACT_PAD_X` at the sides;
  - the row and the bar inset `COMPACT_INSET` on the left, `COMPACT_BAR_GAP` apart.
- The row:
  - the Bot square (22px, as today);
  - the title: `text::BTN`, `FG`, `.ellipsis()`;
  - the time line: `text::MICRO`, `FG_2`, `COMPACT_TIME_LINE`, `.ellipsis()` (R10);
  - play/pause and skip: `COMPACT_BUTTON`, `COMPACT_GLYPH`, `COMPACT_BUTTON_GAP` apart.
- The bar: 3px, `radius` 3, track `HOVER_HI`, fill `ACCENT`. The 1s linear step is unchanged.
- The unavailable and stopped states keep their wording, in the same 58px section with no time and no bar.
- The `rise_in(PLAYER_ROW)` entrance is removed here; Task 7 draws the section's motion. The card and the stage
  variants do not change.

- [ ] **Step 1: Write the failing tests** (RED):
  - In `now_playing.rs` tests:
    - `the_compact_time_has_no_now_playing_prefix`:
      - `compact_time(None, 41.0, 69.0) == "0:41 / 1:09"`;
      - `compact_time(Some("Paused"), 41.0, 69.0) == "Paused · 0:41 / 1:09"`.
    - `the_compact_section_is_58px`: the constants sum, `1 + 10 + 28 + 6 + 3 + 10 == COMPACT_H`.
  - In `tests/voice.rs`: `the_compact_row_stays_clear_of_its_controls_at_the_narrowest_sidebar` (Review Focus 3). A
    192-wide dock host whose music is a real `NowPlaying` `Compact` with a 120-character title, `playing(false)` and a
    position of 3599s:
    - the title's and the time line's right edges are `<=` the toggle's left edge (each line gets a debug selector,
      `(id, "title")` and `(id, "time")`);
    - the section's height is 58;
    - the panel's height is 153.
- [ ] **Step 2:** run `cargo test -p dilla-desktop-ui --lib bot_admin --locked` and confirm that the new tests fail.
- [ ] **Step 3:** implement, and rewrite the module doc's dock sentence.
- [ ] **Step 4:** run `cargo test -p dilla-desktop-ui --lib bot_admin --locked`, then
  `cargo test -p dilla-desktop --features automation --test voice --locked`. Both pass.
- [ ] **Step 5:** run `npm run target:cap`, then commit `ui: the compact now-playing row becomes the voice panel's top
  section`.

### Task 7: The panel's motion and exit (opus; after Tasks 5 and 6)

> **Pre-flight rulings (2026-12-12):**
> - **F4:** this task widens `panel::draw` to take a `PanelFrame`, holding:
>   - the height fraction;
>   - each row's offset and opacity;
>   - the music fraction;
>   - the progress of the swap, pop and line;
>   - a flag for the music section drawn as an empty strip.
>   The dock's clip draws the exit's empty music strip (the fill and hairline only). Task 5's tests keep passing with
>   `PanelFrame::settled()`.
> - **F5:** `PanelStep` becomes `{ active: bool, music: bool, reduced: bool }`, with `active = dock_shown(state)`. Its
>   pure test drops the route half. The stage half is a GPUI test in `tests/voice.rs`,
>   `the_panel_stays_on_the_stage_and_a_leave_there_plays_the_exit`.
> - **F9:** drop `run_unless_reduced`, and use `PANEL_ROW_RISE_PX` and `MUSIC_ROW_RISE_PX`, not the literals 12 and 8.


**Files:**
- `dd/voice/panel.rs`: the timeline.
- `M`:
  - `VoiceUi` gains `panel: panel::PanelLife` and `connected: panel::ConnectedOnce`;
  - `sync` calls `connected.observe` with `cx.background_executor().now()`;
  - `dock` runs the timeline.
- `D/dilla-desktop/tests/voice.rs`.

**Interfaces:**
- Consumes: Task 2's functions, Task 3's `ConnectedOnce`, and Task 5's `panel::draw`.
- Produces (in `panel.rs`):
  - `#[derive(Clone, Copy, Debug)] pub struct PanelStep { pub shown: bool, pub idle: bool, pub music: bool, pub reduced: bool }`.
    - `shown` is `dock_shown(state)`: the call is not `Idle` (R13; the route no longer matters);
    - `idle` is `phase == Idle`;
    - `music` means the music closure gave an element.
  - `#[derive(Debug, Default)] pub struct PanelLife { .. }`. Its private fields:
    - the panel's height transition `(from, to, at, run)`;
    - the music section's transition;
    - `rows_at: Option<Instant>`;
    - `music_rows_at: Option<Instant>`;
    - `leaving: Option<(Instant, f32, Arc<AppState>)>`;
    - `last: Option<Arc<AppState>>`;
    - `shown: bool`, `music: bool`.
  - `pub fn step(&mut self, step: PanelStep, state: &Arc<AppState>, now: Instant) -> PanelFrame`.
  - `#[derive(Clone, Debug, PartialEq)] pub struct PanelFrame`, with:
    - `pub draw: Option<Drawn>`, where `pub enum Drawn { Live, Leaving(Arc<AppState>) }`;
    - `pub height: f32` (px: `fraction × (PANEL_H + COMPACT_H × music_fraction)`);
    - `pub music: f32` (px);
    - `pub status_row: (f32, f32)`, `pub action_row: (f32, f32)`, `pub music_row: (f32, f32)`;
    - `pub running: bool`.
- The rules:
  - **Open.** On `shown` from false to true: the height runs from the current fraction to 1 over `DOCK`. When it starts
    from 0:
    - `rows_at = now`;
    - the status row is `row_in_at(.., DOCK_ROW_DELAY, DOCK, DOCK_ROW_FADE, 12)`;
    - the action row is the same with the delay `DOCK_ROW_DELAY + DOCK_ROW_STAGGER`;
    - music already playing has fraction 1 and shares the status row's rise (no section motion of its own).
  - **Close.** On `shown` from true to false:
    - with `idle`: `leaving = (now, current fraction, last)`. The height runs to 0 over `DOCK_OUT`, and the rows follow
      `row_out_at(.., DOCK_ROW_OUT, DOCK_OUT, 12)`;
    - `shown` only turns false with `idle` now (R13), so there is no "hidden at once" branch.
  - **Music.** A change of `music` while shown:
    - on: the section grows to 1 over `SLOW`, and its row is `row_in_at(.., DOCK_ROW_DELAY, SLOW, DOCK_ROW_FADE, 8)`;
    - off: it shrinks over `DOCK_OUT`, as fill only (R7; Jonas 2026-12-12 approved the empty strip).
  - **Reduced.** `reduced` gives every fraction its end value and the rows `(1, 0)`. `leaving` is dropped (`draw:
    None`).
  - **Done.** `leaving` ends `DOCK_OUT` after it started, giving `draw: None`.
  - **Frames.** `running` holds while any transition, row or `ConnectedOnce` effect (swap `NORMAL`, pop
    `BADGE + 2×DOCK_BAR_STAGGER`, line `DOCK_EDGE`) is unfinished. `dock` then calls `window.request_animation_frame()`.
- The connected effects are drawn in `panel::draw` from `connected.since(now)`, only while the frame is `Live`:
  - the label swap: `label_swap_at(.., NORMAL)`, the two labels stacked absolutely in a `PANEL_LINE_H` box;
  - bar `i`: height `× bar_pop_at(after(t, i × DOCK_BAR_STAGGER), BADGE, EASE_OUT)`;
  - the line: an absolute 1px `OK` line on the panel's top edge, `hairline_sweep_at(t, DOCK_EDGE, EASE_OUT)`.
- `dock` keeps its signature. It:
  - computes the `PanelStep`;
  - calls `life.step`;
  - draws `clipped_height(panel::draw(..), frame.height)`, with each row through `offset_style`.

  When `Drawn::Leaving(s)`, it draws `s` with `live = false`, so the ids stay present while the exit runs.

- [ ] **Step 1: Write the failing tests** (RED):
  - Pure, in `panel.rs` with fixed `Instant`s:
    - `a_join_grows_the_panel_and_staggers_its_rows`:
      - at 0 the height is 0;
      - at `DOCK` it is 95;
      - the status row is `(0, 12)` before 60ms;
      - the action row is `(0, 12)` before 110ms.
    - `a_leave_mid_grow_shrinks_from_the_current_height` (Review Focus 1): leave at 100ms. The height at the leave
      equals the height just before it, it decreases monotonically, and it is 0 with `draw: None` after `DOCK_OUT`.
    - `music_during_the_grow_adds_its_height_on_top` (Review Focus 2): music on at 150ms. The height at `DOCK + SLOW`
      is 153, and the status row's offset never changes because of it.
    - `music_already_playing_grows_as_one_153px_panel`.
    - `a_reopen_during_the_exit_grows_from_the_current_height_and_keeps_its_rows` (Review Focus 4). After the reopen,
      the rows are `(1, 0)` and the height starts at the exit's fraction.
    - `the_panel_stays_on_the_stage_and_a_leave_there_plays_the_exit` (Review Focus 5, R13):
      - moving the route to the call's own stage keeps `shown` true and changes nothing drawn;
      - then `idle` on the stage: the exit runs, with height 1 → 0 over `DOCK_OUT`, as anywhere else.
    - `reduced_motion_mid_grow_snaps_and_an_exit_is_not_drawn` (Review Focus 5):
      - mid-grow with `reduced` gives height 95 and rows `(1, 0)`;
      - a leave with `reduced` gives `draw: None` at once.
    - `nothing_runs_once_settled`: `running == false` after every run, so no frames are requested.
  - In `tests/voice.rs` (GPUI, fake clock):
    - `the_panel_stays_drawn_for_dock_out_after_the_call_ends`:
      - sync `In`, then sync `Idle`;
      - `voice-dock` is still present and `voice-leave` has no handler (a click changes nothing);
      - `vcx.executor().advance_clock(DOCK_OUT + 1ms)`, refresh, `run_until_parked`;
      - now `voice-dock` is absent.
    - `the_label_swaps_once_when_the_call_connects`: sync `Joining`, then `In`. The two labels are drawn during the
      swap and one after it; a re-sync of `In` does not restart it.
- [ ] **Step 2:** run `cargo test -p dilla-desktop --lib screens::voice::panel --locked` and confirm that the new tests
  fail.
- [ ] **Step 3:** implement. The `up_in` wrapper and `voice-dock-enter` go.
- [ ] **Step 4:** run these. All pass:
  - `cargo test -p dilla-desktop --lib screens::voice --locked`;
  - `cargo test -p dilla-desktop --features automation --test voice --locked`.
- [ ] **Step 5:** run the app (`npm run dev:desktop` or the `run` skill), join and leave a voice channel, and check the
  grow, the swap, the pop and the exit by eye against `join-animation.html?k=4`.
- [ ] **Step 6:** run `npm run target:cap`, then commit `desktop: the voice panel grows in, connects and leaves with
  motion`.

### Task 8: Shots, parity goldens, docs and notes (sonnet for code, haiku for docs)

> **Pre-flight ruling F6 (2026-12-12):**
> - The new native panel tests do not `click("channel-general")`; the panel shows on the stage now.
> - Keep `native_voice_dock`'s click, so that golden stays the off-stage view, and fix its stale doc comment.
> - Add one stage shot with the panel, `native_voice_panel_on_stage`.


**Files:**
- `M`:
  - `Sim` (:391) gains `phase: Option<CallPhase>` and `link: Option<u32>`;
  - `Sim::over` applies them;
  - `simulate` (:1128) gains `joining <person>` and `link <person> <ms>`, both own-device only, like `share`.
- `D/dilla-desktop/tests/voice.rs`:
  - `native_voice_dock` (:4294) gains `voice-sim link ada 3`, and its doc comment is corrected;
  - new native tests.
- Goldens under `D/parity/references/linux/native/`.
- `docs/user/screenshots/manifest.json:77` and `docs/user/screenshots/voice-dock.png`.
- `docs/user/voice.md` (:15, :25, :29-30, :64-78), and `docs/user/desktop.md:88`.
- `docs/design/signal/README.md:186-190`.
- `docs/design/flows/06-voice.md` (:15, :17, :96 amendment note, :288-290).
- `docs/releases/desktop/0.2.0-alpha.34.md`.

**Interfaces:**
- New native tests, each `#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), ignore = ..)]`. Each replays
  the fixture's steps, runs the sims named, then `driver.click("channel-general")`:

  | test | fixture | sims | golden |
  |---|---|---|---|
  | `native_voice_panel_connecting` | `stage` | `joining ada` | `voice-panel-connecting` |
  | `native_voice_panel_weak` | `stage` | `link ada 248` | `voice-panel-weak` |
  | `native_voice_panel_now_playing` | `music-stage-bar` | `link ada 3` | `voice-panel-now-playing` |

- [ ] **Step 1: Add the sims and the three tests.** Run each once with `DILLA_PARITY_BLESS=1` to create its golden.
  Look at each PNG before keeping it.
- [ ] **Step 2: Find the goldens the panel changes.** Run the native tests of every file whose fixtures hold an own
  call, without blessing:
  - `cargo test -p dilla-desktop --features automation --test voice native_ --locked`;
  - then the same for `--test bot_admin`, `--test afk_row`, `--test notify`, `--test ring` and `--test dms`.

  For each failure, open the diff frame under `target/screen-parity/`. Bless with
  `DILLA_PARITY_BLESS=1 cargo test ... <test name>` only when the difference is the sidebar's panel (and the list
  height it moves). Any other difference is a bug to fix first.
  - Expected to change: `voice-dock`, `voice-sidebar-person-menu`, and `music-card-live` and `music-card-ended` if
    their call shows in the sidebar.
  - Also expected to change (R13): every stage shot that shows the sidebar during a call, since the panel now stays
    there. `music-stage-bar` changes only if its frame includes the sidebar.
  - Write the actual list into the commit message.
- [ ] **Step 3: The comparison shots for Jonas.** After the blesses, these pairs are on disk. Name them in the task
  report, each beside its reference:

  | state | ours (`D/parity/references/linux/native/`) | reference (`docs/design/signal/voice-panel/png/`) |
  |---|---|---|
  | connecting | `voice-panel-connecting-2x.png` | `join-2-connecting.png` |
  | connected | `voice-dock-2x.png` | `join-3-connected.png` |
  | now playing | `voice-panel-now-playing-2x.png` | `join-4-now-playing.png` |

  They come from the native parity shoot (`dilla_parity::screen::assert_native_screen`, run by the tests above), at 2x
  with reduced motion.
- [ ] **Step 4: The docs screenshot.** Set the `voice-dock.png` crop to `[112, 1282, 488, 318]`: the 95px panel and
  the 64px user panel, at 2x. Then run `npm run docs:shots:desktop voice-dock.png` and `npm run check:docs-shots`.
- [ ] **Step 5: The docs.**
  - `docs/user/voice.md`, "The call panel":
    - it states "Connecting…", "Voice connected", "Weak connection", "Bad connection" and "Call paused", over
      "{place} · {ping}";
    - the bars;
    - the details on hover or focus (ping, upload, download, packet loss);
    - noise suppression's button (it switches between Off and your last mode; the mode is chosen in Settings → Voice);
    - camera and share screen (pressing the status block opens the call);
    - now playing on top;
    - the alt text for the new shot.
    - Fix :15, :25 and :29-30 where they say "connecting" or the card.
  - `docs/user/desktop.md:88`: "The call panel shows the link as bars and a label; the ping, the rates and the loss are
    in its details."
  - Signal README §5.4: replace the dock bullet with the panel. It is flush, 95px, with the rows, the states table in
    brief, now playing on top (58px), and the motion tokens. It points to the spec.
  - Flow 06:
    - :15 and :17 name the new labels;
    - :288 gets `voice.dock.connecting='Connecting…'`;
    - the new keys are listed after :290;
    - after :96 add "Amended 2026-12-12 (voice panel, Jonas): the label is back ('Voice connected'), the rates move to
      the details tooltip."
- [ ] **Step 6: The release notes.** Add bullets to, or create, `docs/releases/desktop/0.2.0-alpha.34.md`:
  - **A new call panel.** When you join a call, a panel grows from above your user panel. It has the link bars,
    "Connecting…" then "Voice connected", noise suppression and leave, then camera and share screen. Press the status to open the call.
    Hover the status for ping, upload, download and packet loss.
  - Music from the Bot shows at the top of the panel, and the call's controls stay where they are.
  - Keep the existing `Wire: 7` line.

  Run `npm run check:docs` and `node --test scripts/check-release-notes.test.mjs`.
- [ ] **Step 7:** run these:
  - `node scripts/gen-gpui-tokens.mjs --check`;
  - `node scripts/gen-gpui-strings.mjs --check`;
  - `npm run target:cap`;
  - `df -h /home`;
  - `npm run ci:local`.

  All are green.
- [ ] **Step 8:** commit `desktop: voice panel shots, goldens, docs and alpha.34 notes`, with the list of changed goldens
  in the body.
