# Seasonal effects: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to carry out this plan task by task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Holiday effects in the GPUI desktop client. Things fall through each main window, settle on the top edges
of real components, and are knocked off by a shake or a brush. **Phase A, the winter snow slice, is detailed and
approved to build** (Jonas, 2026-12-18: "start with snow season of the seasons and show it to me on my mac when its
ready"). Phases B and C are outlined and get detailed later.

**Architecture:**
- **Pure simulation, `dilla-desktop/src/screens/effects/sim/`.** It imports nothing from `gpui` and reads no clock or
  environment. Time comes in as `dt_ms: f32`, and randomness only from a `&mut EffectsRng` passed in.
- **Ledge store, `dilla-desktop-ui/src/ledge.rs`.** It lives in the UI crate so that dialogs, popovers, cards and
  chips can opt in. It is per window and owner-scoped (keyed by the owner view), which avoids the cached-view trap
  (`docs/superpowers/plans/2026-12-18-seasonal-effects-recon.md` §3). Components register through zero-cost `canvas` prepaints.
- **The layer, `dilla-desktop/src/screens/effects/layer.rs`.**
  - It is one `EffectsLayer` entity per **main** window and the last child of `AppView`'s root.
  - It renders `deferred(canvas(prepaint, paint).absolute().inset_0()).with_priority(EFFECTS_PRIORITY)`, with
    `EFFECTS_PRIORITY = usize::MAX`.
  - It has no hitbox, no id, no focus and no a11y role.
  - It draws everything in one paint pass and requests frames only while something moves.
- **Gate (Phase A only, `effects/gate.rs`).** A temporary in-crate rule says winter is active from 1 Dec to 6 Jan
  (local date) or when a test opts in. Phase B replaces it with the seasonal-sounds resolver.

**Tech Stack:** Rust 2024, GPUI (`gpui-pre 0.3.12`, vendored in `core/vendor/`), crates `dilla-desktop` and
`dilla-desktop-ui`, `jiff::civil::Date`, the `test-hooks` and `automation` features, `TestAppContext`, parity goldens.

**Spec:** `docs/superpowers/specs/2026-12-18-seasonal-effects-design.md`. §13 holds
Jonas's decisions and is binding. Every number, colour and outline the spec does not spell out comes from
`docs/design/signal/seasonal/seasons.reference.js`. The look is in `…/png/`. Platform
evidence is in `docs/superpowers/plans/2026-12-18-seasonal-effects-recon.md`. The superseded snow plan (`.superpowers/seasonal-snow.superseded/`) is
mined here. Do not follow it.

**Drawing spike** (`docs/design/signal/seasonal/spike/`): its PNGs arrived while this plan was finished, and there
is no written report yet. What the comparison sheets show:
- **Glows:**
  - A **round quad with a box shadow** matches the prototype's halo (`compare-lucia.png`, "shadow glow").
  - **Three stacked translucent discs show visible rings and do not match.**
  - So every glow is a shadowed round quad, as `metrics::css_blur` already converts CSS blur.
- **Eggs:** all three patterns, drawn as paths, match well (`compare-easter.png`).
- **Bonfire:**
  - The tongues and logs match.
  - Without additive blending, the white-hot centre is missing.
  - The `bonfire-core` variant, which adds a pale core tongue on top, comes closest. Use it, and show Jonas.
- **Winter's pile glow:** a path cannot carry a box shadow. A4 draws it as two offset outlines at low alpha. If they
  band like the discs did, fall back to a single outline 1 px wider at 25 %. Compare against `png/winter.png`.

Re-check the drawing tasks (A4, C0, and the Lucia and Walpurgis Night slices) if the spike's report adds anything.

**Branch and machine (Phase A):**
- Work on `feat/seasonal-effects`, cut from `origin/main` (`30279a622` or later). It does **not** depend on the
  settings redesign or on seasonal sounds.
- In the first commit, copy the spec to `docs/superpowers/specs/`, the design reference to
  `docs/design/signal/seasonal/` and this plan to `docs/superpowers/plans/2026-12-18-seasonal-effects.md`.
  `PROMPT.md` is not committed.
- Built on **dilla-mbp** (Jonas's MacBook Pro), where Jonas sees the result. macOS reports window moves
  (`windowDidMove:`), so shake is in scope there.
- The PR follows house rules: it waits until the previous desktop release is published, and nothing is released
  until Jonas says go.

---

## Global Constraints

Every task follows these. A task's own text never relaxes them.

**Behaviour (spec and Jonas, binding)**
- **Nothing happens in unison.** Every candle, flower, bulb, hat, egg, pumpkin and balloon draws its own chance, its
  own delay (0–620 ms unless the spec says otherwise) and its own return timer. A knock never removes two
  decorations at the same instant by construction. Phase A has no decorations, but the knock API takes
  per-item chance and delay from the start (`Knock`, A2).
- **Placement, colour and kind are picked at random each time** something appears or returns, from the
  `EffectsRng` passed in. Nothing is precomputed per session except where the spec says so (cobweb spoke lengths).
- The simulation is pure and takes its RNG as a parameter. Tests seed it (`EffectsRng::new(seed)`). Production seeds
  it once per layer from `getrandom` (already a dependency; check with `cargo tree -p dilla-desktop -i getrandom`).
- Work test-first. Each task writes its failing tests before the code.
- Motion is scaled by real frame time, `k = dt_ms / 16.7`, with `dt_ms` capped at 50.
- The layer:
  - exists only on main windows;
  - takes no pointer events, no focus and no a11y node;
  - never calls `stop_propagation` or `prevent_default`;
  - is drawn in **one** paint pass with **no element per particle** (one `canvas`, with `paint_quad` and
    `paint_path` inside it).
- **No frames are requested** while off, paused or under reduced motion. Paused means: hidden or minimised; inactive
  for 30 s (superseded 2026-12-18: dropped, an inactive window keeps snowing); `cx.power_mode() == PowerMode::LowPower`;
  your own camera or share shown full in the stage. While paused, settled things stay drawn, still (§13.4).
- Reduced motion (`cx.reduce_motion()`) hides the season entirely (superseded 2026-12-18, Jonas: "reduced motion hides
  the season entirely, so normal mode"): `mode` gives Off, so there is no layer, no still piles, nothing falls and there
  is no shake, brush or command. Turning it on clears the snow; turning it off starts fresh.
- Shake works only where `cx.compositor_name() != "Wayland"` (§13.5). It is never guessed from the pointer, and no
  KDE protocol is used.
- At most 900 pieces exist at once. Three consecutive frames over 20 ms halve the falling pieces for the session.
- **Log nothing.** No `log::` call is added anywhere in this plan. Nothing is sent. Phase A stores nothing.

**Allocation**
- In the steady state, nothing of ours is allocated per frame:
  - the piece buffers are `Vec::with_capacity(900)`, allocated once;
  - pile columns are allocated when a ledge first appears;
  - the outline and ledge scratch buffers are reused (`clear()`, never re-created).
- The one accepted per-frame allocation is GPUI's own: one `gpui::Path` per non-empty pile (`paint_path` takes it by
  value).

**Goldens and tests never snow by accident**
- Under `cfg!(any(test, feature = "test-hooks"))` (`automation` implies `test-hooks`), the real clock never turns an
  effect on. Only a test that sets `EffectsGate::On(date)` gets one.
- Every parity golden and screenshot test runs with effects off. A golden that moves because of this work is a bug.
- Ledge registration elements are zero-cost when no store is open: prepaint returns at once.

**Rules the code already enforces (keep them green)**
- No `px(<digit>)` literal under `dilla-desktop/src/screens/` (`no_window_coordinates_in_screens`). Every spec number
  is a named `const` in `effects/` (`sim/` holds plain `f32`).
- Strings change only at their source: `clients/desktop/strings/*.ts` plus a flow doc in `docs/design/flows/`, then
  `node scripts/gen-gpui-strings.mjs`. **Phase A adds no strings.** Phase B owns all effect copy (see "For Jonas"
  item 2 about the `seasonal.*` prefix).
- `strings.rs`, `tokens.rs` and `icon_names.rs` are generated. Never edit them by hand.

**Build, test and git**
- Cargo always runs as `CARGO_BUILD_JOBS=2 TMPDIR=<dg> npm run cargo -- <args> --locked`, written below as
  `npm run cargo -- …`. `<dg>` is:
  - `/home/thim/.cache/dg` on Linux;
  - `$HOME/.cache/dg` on dilla-mbp (`mkdir -p "$HOME/.cache/dg"` once).
  `scripts/cargo.mjs` is plain Node and runs on macOS.
- Run one cargo command at a time, and never `cargo clean`. Check `df -h` before a build. After each task run
  `npm run target:cap`. On Linux, also run `bash /home/thim/.cache/dg/prune-dg.sh`; it does not exist on dilla-mbp,
  so skip it there.
- Lib tests: `npm run cargo -- test -p dilla-desktop --lib --locked effects`.
- App tests: `npm run cargo -- test -p dilla-desktop --features automation --test effects --locked`.
- UI crate tests: `npm run cargo -- test -p dilla-desktop-ui --test ledges --locked`.
- On macOS, the Linux-font parity goldens may not match pixel for pixel. Their final gate is CI on Linux. On the Mac,
  run them only to check that nothing *new* fails against `origin/main` on the same machine.
- Git:
  - stage with `git add <paths>`;
  - commit with `git commit -s --only <paths> -F <dg>/effects-taskN.msg`;
  - each message ends with the session's `Co-Authored-By` and `Claude-Session` lines;
  - never chain with `&&`, and never use `git add -A`, `git stash` or `--no-verify`.
- Before a push, run the fast local check (fmt, lint, `npm run ci:local:changed`, scripts, docs). Act on the first
  failing CI job.

---

## Review Focus

These are failure modes the spec implies that are easy to miss. Each has a pinned test in the task named.

1. **Stale ledges through cached views.** If a cached child view does not prepaint, its ledges must survive. If an
   owner is released or stops drawing a child, its ledges must go.
   - Tests: `a_cached_owner_keeps_its_ledges`, `a_released_owner_drops_its_ledges` and
     `hiding_the_members_aside_drops_its_ledges` (A3).
2. **Snow over content.** A pile must never be taller than the free room above its edge. A ledge covered by a
   dialog or popover must hold nothing.
   - Tests: `a_pile_never_exceeds_its_room` (A1) and `a_covered_ledge_holds_no_snow` (A3).
3. **Clicks, hover and focus through the layer.** A button under a flake or a pile must still press and hover, and
   Tab order must not change.
   - Tests: `a_click_under_a_flake_and_a_pile_presses_the_button`, `effects_never_take_focus` and
     `effects_add_no_accessibility_node` (A4).
4. **A December golden run.** CI on 1 Dec – 6 Jan must produce identical goldens.
   - Test: `tests_never_snow_by_the_real_clock` (A2 pure, A4 app).
5. **Scroll, resize and window-size changes.** A ledge that scrolls out drops its pile as loose snow. After a window
   resize, pieces are re-spread, not lost off-screen.
   - Tests: `a_scrolled_out_ledge_is_not_visible` (A3), `a_ledge_that_moves_or_disappears_drops_its_pile` (A1) and
     `resizing_keeps_the_count_and_the_bounds` (A1).

---

## Ledges: differences for Jonas

Measured on `origin/main` (`30279a622`) against spec §5. Rows that match are left out: the composer (`radius::LG` 8,
wide), the attachment card and image (`radius::LG` 8), the code block (`radius::LG` 8), the dialog (`radius::XXL` 12)
and the member-list avatar (`AvatarSize::Member`, 28, circle).

| Spec row | Spec | Real component | Difference |
|---|---|---|---|
| Voice panel | rounded 8 | `screens/voice/panel.rs::draw`: a docked section at the foot of the sidebar, `bg(SURFACE)`, top `border_t_1` hairline, **no corner radius**, sidebar-wide (`layout::SIDEBAR` 244) | Square top edge, not rounded 8. Planned as `Rounded(0)`. |
| Embed (link preview) | rounded 8 | `dilla-desktop-ui/.../attachments/link_card.rs`: `radius::MD` | **6**, not 8. Planned as `Rounded(6)`. |
| Popover | rounded 12 (with dialogs) | Menus and selects (`action_menu.rs`, `select.rs`, `access_picker.rs`): `radius::MENU` **9**. Quality popover: `radius::XL` **10**. Reaction picker: `radius::MD` 6 | Popovers are 9 (most) or 10, not 12. Each registers its own radius. |
| Server icon in the rail | rounded 12 | `screens/rail.rs`: `layout::RAIL_TILE` 38 px, a **circle** (`radius::PILL`) unless selected; the selected one is `radius::XL` **10** | Circle or 10, not 12. The shape follows the tile's state (`Circle` / `Rounded(10)`). |
| Message avatar | 36, circle | `screens/timeline.rs`: `AvatarSize::Msg` = **30 px**, fixed, not density-driven | 30, not 36. Still above the 26 px hat threshold. Crown candle count "five on 36" scales by 30/36. |
| Reaction chip | rounded 8 | `dilla-desktop-ui/.../reactions/bar.rs`: `radius::ROW` **5**, height `CHIP_HEIGHT` 22 | 5, not 8. |

Nothing in the list is missing or renamed. "Embed" is two components, the link card and the attachment card, and
both register as `LedgeKind::Embed`. The snow heights ("most snow") are kept as the spec gives them.

---

## For Jonas: spec contradictions

1. **`winter` cannot go into the sounds resolver as written.**
   - The conflict: if `winter` became a `Theme` in seasonal sounds' `theme_for`:
     - sounds' runs would include winter, so switching *sounds* off on 24 Dec would last to 6 Jan;
     - the sounds vector `off_through_for(2027-11-10) == 2027-12-13` would become 2028-01-06;
     - `theme_for(2027-12-23)` would no longer be `None`.
   - This breaks spec §11 ("every date the sounds' test vectors name still resolves as before").
   - **Proposed:** keep `seasonal::theme_for` untouched and add `effects::scene_for(date) = theme_for(date)` or
     `Winter` within 1 Dec – 6 Jan. Effects runs use `scene_for`. Phase B is planned this way unless Jonas objects.
2. **String keys collide with the sounds plan.**
   - Sounds' `strings.flow20.test.ts` asserts that "no `seasonal.` key is missing from the flow" and that there are
     exactly 19 pairs. Spec §10's `seasonal.notice.*` and `seasonal.command.shake` would fail it.
   - The two plans also name the same things differently:
     - sounds' toast placeholder is `{theme}`, the spec's is `{holiday}`;
     - "Turn off" exists twice (`seasonal.toast.turnOff` and `seasonal.notice.off`).
   - The spec has no confirmation copy after Turn off for "both" or "effects only". Sounds has only "Seasonal sounds
     are off. On again from {date}.".
   - **Proposed:**
     - effects keys go under `effects.*` in a new `strings/effects.ts` with flow doc 21;
     - the shared toast texts `seasonal.toast.both*` and `seasonal.toast.effects*` are added to flow 20 by Phase B;
     - `{theme}` is used throughout;
     - one "Turn off";
     - two new confirmations, worded by Jonas.
3. **Reduced motion and the shared toast.** (Answered 2026-12-18, see below.)
   - §9 says reduced motion shows "no toast". The sounds toast has no such rule.
   - **Proposed:** under reduced motion the shared toast names sounds only, as if effects were off. (The effects half of
     "drawn still" is superseded 2026-12-18: Reduce motion hides the effects entirely, no still form.)
   - **Answered (Jonas, 2026-12-18):** the seasonal sounds' toast still shows under Reduce motion: it is a sound, not
     motion.
4. **The toast gate.**
   - Sounds shows its toast only if "Call sounds" is on for the instance.
   - The "effects only" and winter toasts need no such gate. Phase B gates each half separately.
5. **Message avatar 30 px, not 36** (see the table). It affects every crown and hat scale in Phase C (`s = 30 / 36`)
   and the Lucia candle count. **Proposed:** five candles at 30 px; three at 28.

---

## File structure (Phase A)

| File | Responsibility |
|---|---|
| `dilla-desktop/src/screens/effects/mod.rs` | Glue: `install`, `scene`, `mode`, `child`, `wake`, test hooks |
| `dilla-desktop/src/screens/effects/gate.rs` | **Temporary** winter rule and the hidden test gate (pure) |
| `dilla-desktop/src/screens/effects/sim/mod.rs` | `Scene`, re-exports |
| `…/effects/sim/rng.rs` | `EffectsRng` (SplitMix64) |
| `…/effects/sim/field.rs` | `Piece`, `Field`: falling and loose pieces, drift motion, 900 cap, shift, throw |
| `…/effects/sim/pile.rs` | `Outline`, `LedgeGeom`, `Pile`, `Piles` (columns, cap, dip, land, knock, brush, outline, sync; `fill_still` is test-only) |
| `…/effects/sim/shake.rs` | `ShakeDetector`, `Knock`, `knock_share` |
| `…/effects/sim/rules.rs` | `Mode`, `PauseInputs`, `pause_reason`, `FrameBudget`, `shake_supported` |
| `dilla-desktop/src/screens/effects/layer.rs` | `EffectsLayer`: frame loop, paint, pauses, budget |
| `dilla-desktop/src/screens/effects/input.rs` | Shake from `observe_window_bounds`, brush from mouse move |
| `dilla-desktop-ui/src/ledge.rs` | Ledge and occluder store; the `ledge(..)` and `occluder(..)` elements |
| `dilla-desktop-ui/tests/ledges.rs`, `dilla-desktop/tests/effects.rs` | Tests |

---

# Phase A: winter snow, self-contained (build now)

Parallelism: A1, A2 and A3 touch disjoint files and may run in parallel. A4 follows all three. A5 follows A4. A6 is
last.

### Task A1: Pure snow simulation: RNG, falling snow and piles  [parallel with A2, A3]

**Files:**
- Create: `effects/sim/{mod,rng,field,pile}.rs` and `effects/mod.rs` (module lines only).
- Modify: `dilla-desktop/src/screens/mod.rs` (`pub mod effects;`).

**Interfaces (Produces):**

```rust
// sim/mod.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scene { Winter }            // Phase C adds one variant per holiday

// sim/rng.rs: the only random source
#[derive(Clone, Debug)] pub struct EffectsRng(u64);
impl EffectsRng { pub fn new(seed: u64) -> Self; pub fn next_u64(&mut self) -> u64;
  pub fn unit(&mut self) -> f32; pub fn range(&mut self, lo: f32, hi: f32) -> f32;
  pub fn chance(&mut self, p: f32) -> bool; pub fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T; }

// sim/field.rs
pub const WINTER_FLAKES: usize = 130; pub const MAX_PIECES: usize = 900; pub const MAX_DT_MS: f32 = 50.0;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece { pub x: f32, pub y: f32, pub r: f32, pub alpha: f32, pub vx: f32, pub vy: f32,
                   pub phase: f32, pub s: f32, pub loose: bool }
pub struct Field { /* pieces: Vec<Piece> (cap 900), t_ms: f64, target: usize, w: f32, h: f32 */ }
impl Field {
  pub fn new(target: usize, w: f32, h: f32, rng: &mut EffectsRng) -> Self; // first pieces spread over the height
  pub fn resize(&mut self, w: f32, h: f32);
  pub fn set_target(&mut self, n: usize);
  pub fn step(&mut self, dt_ms: f32, piles: &mut Piles, rng: &mut EffectsRng);
  pub fn shift(&mut self, dx: f32, dy: f32);          // falling pieces only (moving through the snow)
  pub fn throw(&mut self, loose: &[Piece]);           // never past MAX_PIECES (fragments count; a reflow throws all, no cap: 2026-12-18)
  pub fn pieces(&self) -> &[Piece];
  pub fn clear_falling(&mut self);                     // test-only (Still is gone)
}

// sim/pile.rs
pub const COLUMN_PX: f32 = 2.0; pub const MIN_LEDGE_W: f32 = 20.0;
#[derive(Clone, Copy, Debug, PartialEq)] pub enum Outline { Rounded(f32), Circle }
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LedgeGeom { pub x: f32, pub top: f32, pub w: f32, pub max: f32, pub room: f32, pub outline: Outline }
pub enum Landing { Settled, PassThrough, Absorbed, Missed }
pub struct Pile { pub geom: LedgeGeom, /* h: Vec<f32> */ }
impl Pile {
  pub fn new(geom: LedgeGeom) -> Self;     // n = max(2, round(w / 2)); limit = min(max, room)
  pub fn cap(&self, c: usize) -> f32;      // max × min(1, edge / (Circle ? 0.42 w : 10))
  pub fn dip(&self, c: usize) -> f32;      // r − √(r² − d²) inside the corner radius (w/2 for a circle)
  pub fn land(&mut self, x: f32, prev_y: f32, y: f32, r: f32, rng: &mut EffectsRng) -> Landing;
  pub fn knock(&mut self, share: f32, push: f32, near: Option<(f32, f32)>, rng: &mut EffectsRng, out: &mut Vec<Piece>);
  pub fn drop_all(&mut self, rng: &mut EffectsRng, out: &mut Vec<Piece>);
  pub fn fill_still(&mut self);                        // test-only
  pub fn outline(&self, out: &mut Vec<(f32, f32)>) -> bool; // smoothed 1-2-3-2-1; lower edge ≤ 1.2 px under; false if all ≤ 0.3
  pub fn heights(&self) -> &[f32];
}
pub struct Piles { /* HashMap<u64, Pile> */ }
impl Piles {
  pub fn sync(&mut self, now: impl Iterator<Item = (u64, LedgeGeom)>, rng: &mut EffectsRng, out: &mut Vec<Piece>);
  pub fn knock_all(&mut self, share: f32, push: f32, rng: &mut EffectsRng, out: &mut Vec<Piece>);
  pub fn brush(&mut self, x: f32, y: f32, push: f32, rng: &mut EffectsRng, out: &mut Vec<Piece>); // 0.8, near
  pub fn iter(&self) -> impl Iterator<Item = &Pile>; pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Pile>;
  pub fn clear(&mut self);
}
```

These values come from `seasons.reference.js` (`SNOW`, `spawn`, `step`, `land`, `cap`, `dip`, `knock`):
- **Snow:** r is 0.8–2.5 and alpha is 0.45–0.95, with no depth scaling for snow. The speed is
  `0.35 + min(r, 2.5) × 0.38 + rand × 0.25`. `s` is 0.5–1.1, and the phase is 0–2π.
- **Drift:** each frame, `x += (breeze + sin(t × 0.0012 × s + phase) × 0.35) × k`, where
  `breeze = 0.25 + 0.2 × sin(t × 0.0004)`.
- **Respawn:**
  - a new piece starts at `x ∈ [−40, w + 40)` and `y ∈ [−42, −12)`;
  - a piece is dead past `y > h + 40` or `y < −44`, or `x < −60` or `x > w + 60`;
  - a dead falling piece is replaced, and a dead loose piece is removed.
- **Landing:**
  - a piece lands only if the step crossed the surface and `|Δy| ≤ 12`;
  - a full column lets the piece pass with probability 0.5, and otherwise absorbs it;
  - a landing adds `r × 0.9 × (0.1, 0.2, 0.34, 0.2, 0.1)`, clamped per column to `cap`.
- **Loose snow:**
  - `vy += 0.14 × k`, `vx *= 0.985` per frame;
  - **it never lands**;
  - a knock emits `ceil(take / 1.6)` loose flakes per column, with r 0.9–2.3, `vx = push × (0.4..1.4) ± 0.6`,
    `vy = −(0..1.4)` and alpha 0.85.
- **Brush:** within 16 px of a ledge sideways, and from 26 px above to 22 px below its top. It takes 80 % from the
  columns within 16 px.

- [ ] **Step 1: write the failing unit tests**, beside each file and seeded with `EffectsRng::new(7)`:
  - `rng`:
    - `the_same_seed_gives_the_same_draws`;
    - `different_seeds_differ`;
    - `unit_is_in_zero_one` over 10 000 draws.
  - `field`:
    - `a_flake_steps_by_speed_breeze_and_sway`: a known piece, `step(16.7)` with no piles. It moves by `vy` down and
      by breeze + sway sideways (1e-4).
    - `motion_is_scaled_by_time_and_capped_at_50_ms`: `step(100)` == `step(50)` from equal states.
    - `a_flake_past_the_bottom_is_replaced_at_the_top`.
    - `the_count_never_passes_900`: throw 2 000 → `pieces().len() == 900`.
    - `loose_snow_never_lands`: a loose piece through a pile leaves heights unchanged and is removed below.
    - `the_first_frame_is_spread_over_the_height`.
    - `resizing_keeps_the_count_and_the_bounds`: after `resize(w/2, h/2)` the count is unchanged and every falling
      piece is respawned inside the new bounds within one step.
    - `step_does_not_grow_the_buffer`: capacity is unchanged across 1 000 steps.
  - `pile`:
    - `landing_spreads_over_five_columns`: r = 2 on column 10 of an empty 100 px ledge adds
      1.8 × (0.1, 0.2, 0.34, 0.2, 0.1) to columns 8..=12.
    - `the_maximum_tapers_at_the_ends`: Rounded, w 100, max 8: `cap(0) < 1`, `cap(25) == 8`. Circle, w 28, max 4:
      the full cap only in the middle 16 %.
    - `a_full_spot_lets_half_through`: 1 000 landings on a full column → 450..=550 `PassThrough`, no height change.
    - `a_pile_never_exceeds_its_room`: max 9, room 4, 10 000 landings → every column ≤ 4.
    - `the_outline_follows_a_circle_and_a_rounded_corner`: `dip` is 0 mid-ledge and `r − √(r² − d²)` at the ends;
      for `Rounded(0)` (the voice panel) it is 0 everywhere.
    - `a_brush_touches_only_columns_within_16_px`: those lose 80 %. A pointer 27 px above or 23 px below does
      nothing.
    - `still_piles_are_40_percent_of_the_tapered_max`.
    - `a_ledge_that_moves_or_disappears_drops_its_pile`: `sync` with the same geometry keeps the heights. A 1 px move
      empties the pile and emits loose flakes. An absent key removes the pile. A 19 px ledge is never kept.
- [ ] **Step 2: run** `npm run cargo -- test -p dilla-desktop --lib --locked effects::sim`. Expected: FAIL.
- [ ] **Step 3: implement.**
  - `Field::step` iterates in place, replaces dead falling pieces in place and removes loose ones with `swap_remove`.
  - `Piles` keeps one scratch `Vec<Piece>` for emitted loose flakes, owned by the caller.
- [ ] **Step 4: verify.**
  - Run Step 2's command, then `npm run cargo -- clippy -p dilla-desktop --locked -- -D warnings`.
  - Run the purity grep:
    `grep -rn "gpui\|Instant\|SystemTime\|std::env\|thread_rng" clients/desktop/dilla-desktop/src/screens/effects/sim/`.
  - Expected: the tests and clippy PASS, and the grep is empty.
- [ ] **Step 5: commit.** Subject: "effects: the pure snow simulation, seeded".

---

### Task A2: Pure rules: shake, mode, pauses, budget, and the temporary gate  [parallel with A1, A3]

**Files:** Create `effects/sim/{shake,rules}.rs` and `effects/gate.rs`.

**Interfaces (Produces):**

```rust
// sim/shake.rs
pub const MIN_SPEED: f32 = 0.35;                         // px/ms, strictly faster
#[derive(Clone, Copy, Debug, PartialEq)] pub struct Knock { pub share: f32, pub push: f32 }
pub fn knock_share(speed: f32) -> f32;                  // min(0.75, 0.3 + speed × 0.25)
#[derive(Default)] pub struct ShakeDetector { /* last_x, last_t_ms, dir_was */ }
impl ShakeDetector {
  /// A horizontal origin sample. Returns the window's dx since the last sample and a knock on a reversal
  /// where both movements were faster than MIN_SPEED; push = −dir × (2 + |v| × 2).
  pub fn moved(&mut self, x: f32, t_ms: f64) -> (f32, Option<Knock>);
  pub fn reset(&mut self);
}

// sim/rules.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Mode { Off, Moving } // (Still removed 2026-12-18: Reduce motion gives Off)
pub fn mode(scene: Option<Scene>, reduce_motion: bool) -> Mode;
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum PauseReason { Hidden, Inactive, BatterySaver, OwnMediaFull } // superseded 2026-12-18: Inactive and inactive_for_ms were dropped
pub struct PauseInputs { pub visible: bool, pub inactive_for_ms: Option<u64>, pub low_power: bool, pub own_media_full: bool }
pub const INACTIVE_MS: u64 = 30_000; // superseded 2026-12-18: the 30 s inactive pause was dropped
pub fn pause_reason(p: &PauseInputs) -> Option<PauseReason>;
#[derive(Default)] pub struct FrameBudget { /* slow_in_row: u8, halved: bool */ }
impl FrameBudget { pub fn frame(&mut self, frame_ms: f32) -> bool; pub fn halved(&self) -> bool; } // true once, 3rd > 20 ms
pub fn shake_supported(compositor_name: &str) -> bool;  // != "Wayland"

// gate.rs: TEMPORARY, replaced in Phase B by the sounds resolver
pub const WINTER_FROM: (i8, i8) = (12, 1);
pub const WINTER_THROUGH: (i8, i8) = (1, 6);
pub fn winter_on(date: jiff::civil::Date) -> bool;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum EffectsGate { #[default] Auto, On(jiff::civil::Date), Off }   // impl gpui::Global in mod.rs
/// `test_build` = cfg!(any(test, feature = "test-hooks")): Auto never uses the clock there.
pub fn scene_for(gate: EffectsGate, today: jiff::civil::Date, test_build: bool) -> Option<Scene>;
```

- [ ] **Step 1: write the failing tests.**
  - `the_knock_share_by_speed`: speeds 0.2 and 0.35 give no knock (spec §11: 0.2, 0.35, 1, 3). Speed 1 gives 0.55.
    Speed 3 gives 0.75.
  - `vertical_movement_alone_does_nothing`.
  - `the_push_is_the_way_the_window_was_going`.
  - `three_fast_reversals_leave_each_column_under_5_percent_or_half_a_pixel`: uses A1's `Piles` and a full pile.
  - `mode_table`: None → Off, Winter + reduce → Off (2026-12-18, was Still), Winter → Moving.
  - `each_pause_reason`: 29 999 ms is not inactive and 30 000 is. (Superseded 2026-12-18: the 30 s inactive pause was dropped; an inactive window keeps snowing.)
  - `the_budget_halves_after_three_slow_frames_not_two`: 21, 21, 15, 21, 21 → never. 21, 21, 21 → true once.
  - `wayland_cannot_shake`: "Wayland" → false; "X11" and "" (macOS, Windows) → true.
  - `winter_is_1_dec_to_6_jan`: 30 Nov is off, 1 Dec on, 31 Dec on, 1 Jan on, 6 Jan on, 7 Jan off.
  - `tests_never_snow_by_the_real_clock`: `scene_for(Auto, 2026-12-18, true) == None`, while
    `scene_for(Auto, 2026-12-18, false) == Some(Winter)`. `On(2026-12-24)` gives `Some(Winter)` in both. `On(2027-02-01)`
    gives `None`. `Off` gives `None`.
- [ ] **Step 2: run** `npm run cargo -- test -p dilla-desktop --lib --locked effects`. Expected: FAIL.
- [ ] **Step 3: implement.** `gate.rs` carries a module doc line: "Temporary: Phase B replaces this with
  `effects::scene_for` over the seasonal-sounds resolver."
- [ ] **Step 4: verify** with Step 2's command, clippy and the purity grep, extended to `gate.rs`. Expected: PASS.
- [ ] **Step 5: commit.** Subject: "effects: shake, pauses, budget and the winter gate (pure)".

---

### Task A3: Ledges and occluders, and the opt-ins of the real components  [parallel with A1, A2]

**Files:**
- Create: `dilla-desktop-ui/src/ledge.rs` and `dilla-desktop-ui/tests/ledges.rs`.
- Modify (one `ledge(..)` child each, plus `ledge::begin` at the top of the owner view's render):
  - **UI crate:**
    - `src/lib.rs`;
    - `components/dialog.rs`: a Dialog ledge plus an occluder at priority 10;
    - `components/action_menu.rs`, `components/select.rs`, `components/access_picker.rs`,
      `components/share_picker/mod.rs`, `components/quality_popover.rs` and `components/reactions/picker.rs`: a
      Popover ledge plus an occluder at the component's own deferred priority;
    - `components/settings/frame.rs`: an occluder only, at 8;
    - `components/attachments/card.rs` and `components/attachments/link_card.rs`: Embed;
    - `components/reactions/bar.rs`: ReactionChip;
    - `components/members/mod.rs`: MemberAvatar.
  - **App crate:**
    - `screens/composer.rs`: Composer;
    - `screens/voice/panel.rs`: VoicePanel;
    - `screens/messages/body.rs`: CodeBlock;
    - `screens/timeline.rs`: MessageAvatar;
    - `screens/rail.rs`: ServerIcon;  (Removed 2026-12-18: the rail is a no-snow region and `LedgeKind::ServerIcon` is gone, see the spec.)
    - `screens/members/mod.rs`: owner `begin` only, if it is the owning view;
    - `screens/voice/mod.rs`: the full-screen tile's occluder at `FULL_SCREEN_VIEW`;
    - `screens/shell.rs`: `ledge::forget` when the members aside or the thread pane stops drawing;
    - `app.rs`: `ledge::clear` on a screen change.
  - Before editing a call site, confirm with `grep -n "fn render" <file>` which view owns it. The owner is
    `window.current_view()` at prepaint.

**Interfaces (Produces):**

```rust
// dilla-desktop-ui/src/ledge.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LedgeKind { VoicePanel, Composer, Embed, CodeBlock, Dialog, Popover, ServerIcon, MessageAvatar, MemberAvatar, ReactionChip }  // (ServerIcon was removed 2026-12-18: the rail holds no snow.)
impl LedgeKind { pub const fn max(self) -> f32; } // 8, 9, 7, 6, 8, 8, 6, 5, 4, 4 (spec §5; Popover = Dialog row)
#[derive(Clone, Copy, Debug, PartialEq)] pub enum LedgeShape { Rounded(Pixels), Circle }
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LedgeRect { pub key: u64, pub kind: LedgeKind, pub shape: LedgeShape, pub bounds: Bounds<Pixels>,
                       pub clip: Bounds<Pixels>, pub room: Pixels, pub layer: usize }
pub fn open(window: WindowId, cx: &mut App);   pub fn close(window: WindowId, cx: &mut App);
pub fn begin<V: 'static>(window: &Window, cx: &mut Context<V>);
pub fn forget(window: WindowId, owner: EntityId, cx: &mut App);
pub fn clear(window: WindowId, cx: &mut App);
/// Zero-cost: canvas(prepaint: register, paint: no-op).absolute().inset_0(); no id, no hitbox.
pub fn ledge(kind: LedgeKind, shape: LedgeShape, room: Pixels, layer: usize) -> impl IntoElement;
pub fn occluder(layer: usize) -> impl IntoElement;
/// For the layer's paint: top inside clip and viewport, w ≥ 20, not covered by a higher-layer occluder's top strip;
/// dead owners dropped first. Fills `out` (cleared first).
pub fn visible(window: WindowId, cx: &mut App, out: &mut Vec<LedgeRect>);
```

- Each component passes its **real** shape, taken from its own token (see the ledge table):
  - the voice panel is `Rounded(0)`;
  - the link card is `Rounded(radius::MD)`;
  - the attachment card is `Rounded(radius::LG)`;
  - the chip is `Rounded(radius::ROW)`;
  - the rail tile is `Circle`, or `Rounded(radius::XL)` when it is selected;
  - menus are `Rounded(radius::MENU)`;
  - the dialog is `Rounded(radius::XXL)`;
  - avatars are `Circle`.
- `key` hashes the owner `EntityId` and the element's `GlobalElementId`.
- `room` is the free space above the edge, from the component's own layout constants, clamped to
  `bounds.top − clip.top`.
- `begin` stores an `AnyWeakEntity`. In debug builds, registering without a `begin` panics and names the owner type.
- Model it on `screens/voice/layer.rs` (`begin`, `child`, `clear`, `VideoSlot::prepaint`).

- [ ] **Step 1: write the failing tests.**
  - In `dilla-desktop-ui/tests/ledges.rs` (`TestAppContext`):
    - `a_ledge_registers_its_painted_bounds_and_clip`;
    - `a_cached_owner_keeps_its_ledges`;
    - `an_owner_that_redraws_without_it_drops_it`;
    - `a_released_owner_drops_its_ledges`;
    - `a_ledge_without_begin_panics_in_debug` (`#[should_panic]`);
    - `a_covered_ledge_holds_no_snow`: layer 0 under `occluder(10)` is hidden; layer 20 over 10 is visible;
    - `a_scrolled_out_ledge_is_not_visible`;
    - `narrow_ledges_are_not_ledges`: 19 px;
    - `without_open_nothing_is_stored`;
    - `kinds_have_the_spec_heights`.
  - In `dilla-desktop/tests/effects.rs` (created here):
    - `every_ledge_kind_registers_in_the_shell`: the fixture shell with a message with a link card, an attachment,
      a code block and a reaction, the member list, a rail server and a call's voice panel, then a dialog and a
      select popover. Each `LedgeKind` appears at least once, and its `shape` equals the component's token;
    - `hiding_the_members_aside_drops_its_ledges`;
    - `a_screen_change_clears_the_ledges`.
- [ ] **Step 2: run** `npm run cargo -- test -p dilla-desktop-ui --test ledges --locked`. Expected: FAIL.
- [ ] **Step 3: implement** `ledge.rs`, then the registrations.
- [ ] **Step 4: verify.** Run:
  - `npm run cargo -- test -p dilla-desktop-ui --locked`;
  - `npm run cargo -- test -p dilla-desktop --features automation --test effects --locked`;
  - `--test a11y`, `--test component_layout` and `--test voice`, plus the parity suites, against the same suites on
    `origin/main` on the same machine.

  Expected: PASS, and no golden moves.
- [ ] **Step 5: commit.** Subject: "ui: ledges and occluders on the real components".

---

### Task A4: The layer: winter drawn, frames, pauses, reduced motion and the budget  [after A1–A3]

**Files:**
- Create: `effects/layer.rs`.
- Modify:
  - `effects/mod.rs`;
  - `dilla-desktop/src/app.rs`: an `effects_layer: Option<Entity<EffectsLayer>>` field, the root's last child after
    `top` (`app.rs` render, about line 2043), and `effects::wake` on activation, input and the presence poll;
  - `screens/voice/mod.rs`: `own_media_shown_full`, plus `effects::wake` when the stage's focused or full-screen tile
    changes;
  - `dilla-desktop/src/lib.rs`: `effects::install`;
  - `tests/effects.rs` and `tests/a11y.rs`.

**Interfaces:**
- Consumes: A1 `Field`, `Piles` and `EffectsRng`; A2 `mode`, `pause_reason`, `FrameBudget`, `scene_for` and
  `EffectsGate`; A3 `ledge::{open, close, visible}`.
- Produces:

```rust
// effects/mod.rs
pub fn install(cx: &mut App);                    // EffectsGate::Auto global + session budget flag
pub fn today(cx: &App) -> jiff::civil::Date;     // jiff::Zoned::now().date() (Phase B: the sounds `seasonal::today`)
pub fn scene(cx: &App) -> Option<Scene>;          // gate::scene_for(gate, today, cfg!(any(test, feature = "test-hooks")))
pub fn mode(cx: &App) -> rules::Mode;            // rules::mode(scene, cx.reduce_motion())
pub fn child(slot: &mut Option<Entity<EffectsLayer>>, window: &mut Window, cx: &mut App) -> Option<AnyElement>;
pub fn wake(window: WindowId, cx: &mut App);
#[cfg(any(test, feature = "test-hooks"))] pub fn set_gate(gate: EffectsGate, cx: &mut App); // refreshes main windows

// effects/layer.rs
pub const EFFECTS_PRIORITY: usize = usize::MAX;
pub struct EffectsLayer { /* field, piles, ledges: Vec<LedgeRect>, loose: Vec<Piece>, outline: Vec<(f32,f32)>,
   rng: EffectsRng, inactive_since, last_frame, budget, frames: u64 */ } // superseded 2026-12-18: the 30 s inactive pause was dropped
impl Render for EffectsLayer {}                  // deferred(canvas(..).absolute().inset_0()).with_priority(EFFECTS_PRIORITY)
#[cfg(any(test, feature = "test-hooks"))] pub fn frames(window: WindowId, cx: &App) -> Option<u64>;
#[cfg(any(test, feature = "test-hooks"))] pub fn heights(window: WindowId, cx: &App) -> Vec<(LedgeKind, Vec<f32>)>;
#[cfg(any(test, feature = "test-hooks"))] pub fn seed(window: WindowId, seed: u64, cx: &mut App);
// screens/voice/mod.rs
pub fn own_media_shown_full(window: WindowId, cx: &App) -> bool;
```

- **Paint, per frame:**
  1. `ledge::visible` gives the ledges, and `Piles::sync` updates the piles from them.
  2. If Moving and not paused, `Field::step` runs.
  3. Each non-empty pile is one `paint_path`, filled with a linear gradient from white at 96 % (top) to `#C4D8EC` at
     92 % (edge).
  4. The pile's glow (`#8CC4F0` at 35 %, blur 5 in the reference) has no path blur in GPUI. It is approximated by
     the same outline drawn twice under the pile, offset outward by 1.5 px and 3 px, at 18 % and 9 % alpha. It is
     tuned by eye against `png/winter.png`.
  5. Each flake is one `paint_quad`: a round quad of radius r, white, at its alpha.
  6. A frame is requested only while Moving and not paused.
- The scene is read in paint (spec §2), so it changes at midnight with no timer.
- **Still:** removed 2026-12-18. Reduce motion gives Off: no layer, no piles, no frame request.
- **Paused:** the piles are drawn still, with no flakes and no frame. `wake` resumes the layer, with its state kept.
- **Budget:** it measures intervals between consecutive running frames, excluding the first frame after a start or a
  resume. On halving, `set_target(WINTER_FLAKES / 2)` holds for the session.
- **The flake count** is 130 per main window, as the spec gives it. It does not scale with window size, because the
  spec gives none.

- [ ] **Step 1: write the failing tests** in `tests/effects.rs`, each with `set_gate(On(2026-12-24))` unless stated:
  - `tests_never_snow_by_the_real_clock`: with no gate, `frames(w) == None`.
  - `outside_winter_nothing_exists`: `On(2026-11-30)` gives no layer.
  - `gate_off_creates_no_layer_and_no_frames`: after 1 s on the executor, no frame was requested.
  - `reduced_motion_draws_still_piles_and_requests_no_frames`: piles equal `0.4 × cap`, there are no flakes, and the
    frame count stops after the first draw.
  - `a_click_under_a_flake_and_a_pile_presses_the_button`: seeded; a full pile and a flake sit over a button. Click
    there: the handler runs, and the hover style shows under the pile.
  - `effects_never_take_focus`: the Tab order is the same with the layer on and off.
  - `each_pause_stops_frames_and_resume_keeps_piles`, one case per condition:
    - inactive for 30 s; (Superseded 2026-12-18: the 30 s inactive pause was dropped; an inactive window keeps snowing.)
    - low power;
    - own share focused;
    - own camera full screen.
    In each case frames stop and the heights are unchanged. After `wake`, frames resume and the heights are equal.
  - `the_budget_halves_the_flakes`: three intervals of 25 ms give 65 flakes for the session.
  - `the_call_overlay_window_has_no_layer`.
  - `a_quiet_window_allocates_nothing_per_frame`: the capacities of the field, the ledge scratch and the outline
    buffers are unchanged over 300 frames.
  - In `tests/a11y.rs`: `effects_add_no_accessibility_node`: the node count and `Tree::lint` are identical with the
    layer on and off.
- [ ] **Step 2: run** `npm run cargo -- test -p dilla-desktop --features automation --test effects --locked`.
  Expected: FAIL.
- [ ] **Step 3: implement** the glue, the layer, the root child, the `wake` calls and `own_media_shown_full`.
- [ ] **Step 4: verify.**
  - Run Step 2's command, `--test a11y`, `--test voice` and `--test toasts`.
  - Run the parity suites. Nothing may move against `origin/main` on the same machine.
  - Run `npm run cargo -- clippy -p dilla-desktop -p dilla-desktop-ui --locked -- -D warnings`.
- [ ] **Step 5: commit.** Subject: "effects: one layer per main window, winter snow, paused when nobody looks".

---

### Task A5: Shake, moving through the snow, and brush  [after A4]

**Files:**
- Create: `effects/input.rs`.
- Modify: `effects/layer.rs`, `dilla-desktop/src/app.rs` (the existing `observe_window_bounds` at about line 1924
  forwards the origin to `effects::moved`) and `tests/effects.rs`.

**Interfaces:**

```rust
// effects/input.rs
/// From observe_window_bounds: ignored when the size changed or !shake_supported(cx.compositor_name()).
pub fn moved(window: WindowId, origin_x: f32, origin_y: f32, t_ms: f64, cx: &mut App);
/// Registered in the layer's paint: window.on_mouse_event::<MouseMoveEvent>(..), never stops propagation;
/// Moving mode only.
pub fn brush(layer: &mut EffectsLayer, pos: Point<Pixels>, dx: f32);
```

- **On a move:**
  - `Field::shift(−dx, −dy)` keeps the falling pieces in place on the screen.
  - The `ShakeDetector` knock goes to `Piles::knock_all(share, push)`, and the emitted flakes go to `Field::throw`.
  - Knocking snow is not a decoration, so all piles go in one call. The per-item delays arrive in Phase C with
    decorations.
- **Brush:** `push = ±1.2` from the sign of `dx`; `Piles::brush(x, y, push)`.
- **Command:** "Shake it off" moves to Phase B, because it needs a string. See "For Jonas" item 2.

- [ ] **Step 1: write the failing tests.**
  - `three_fast_reversals_clear_the_piles`: on a non-Wayland test platform, feed origins at 2 px/ms with three
    reversals. Each pile keeps less than 5 % of its height.
  - `a_wayland_session_never_knocks_on_move`: with the test platform's compositor name set to "Wayland", the heights
    are unchanged.
  - `a_slow_drag_does_nothing`: 0.3 px/ms.
  - `moving_keeps_falling_snow_in_place_on_screen`.
  - `a_resize_is_not_a_shake`.
  - `brushing_a_pile_takes_80_percent_near_the_pointer`, and the button under the pointer still gets the mouse move.
  - `nothing_reacts_under_reduced_motion`.
- [ ] **Step 2: run** `--test effects`. Expected: FAIL.
- [ ] **Step 3: implement.** If the test platform cannot set a compositor name, inject it through
  `effects::input::moved_with(compositor: &str, ..)` and test that function.
- [ ] **Step 4: verify** with `--test effects`, `--test voice`, `--test shell` and clippy. Expected: PASS.
- [ ] **Step 5: commit.** Subject: "effects: shake the window or brush the snow off".

---

### Task A6: Show it on dilla-mbp, measure, and document  [last]

**Files:**
- Modify: `README.md` ("what works"), `docs/user/getting-started.md` (one paragraph: "In December Dilla snows a
  little").
- Create: the screenshots under `.superpowers/seasonal-effects/shots/`. They are not committed.

- [ ] **Step 1: run it on dilla-mbp.**
  - Run `npm run cargo -- run -p dilla-desktop --locked` from `feat/seasonal-effects` (debug, no `test-hooks`).
  - Expected: the real clock gives winter on 18 Dec 2026, and snow falls and settles.
  - Check on each component:
    - the composer;
    - the voice panel in a call;
    - a link card, an attachment and a code block;
    - a rail icon;
    - message and member avatars;
    - a reaction chip;
    - an open dialog and a select menu.
- [ ] **Step 2: screenshots** next to `png/winter.png` and `png/winter-shaken.png`. Also make a short screen
  recording (macOS ⇧⌘5) of a shake by dragging the title bar back and forth, and one of a brush.
- [ ] **Step 3: CPU.**
  - Open a quiet channel and measure 60 s with the layer on, and then off (`EffectsGate::Off` through a debug build
    run with `DILLA_EFFECTS=off`).
  - Measure with Activity Monitor or `top -l 60 -s 1 -pid <pid> -stats cpu`, and report the mean.
  - **Debug-only env:** `DILLA_EFFECTS=off` is read once in `install` under `cfg!(debug_assertions)`. Add it in this
    step with a unit test `the_debug_env_only_turns_effects_off`.
- [ ] **Step 4: goldens.** The full `--features automation` suite passes on dilla-mbp, with no new failures against
  `origin/main` there. CI on Linux is the final gate.
- [ ] **Step 5: show Jonas.** Send the shots, the recordings and the CPU numbers, and wait for his reaction before
  Phase B.
- [ ] **Step 6: commit** the docs. Subject: "docs: winter snow".

---

# Phase B: calendar, setting, toast, title-bar button, command (after seasonal sounds merges)

Outline only. It is detailed into a plan when seasonal sounds is on `main`.

- **B1: the resolver.**
  - Delete `gate.rs`. Add `effects::scene_for(date) = seasonal::theme_for(date).map(Scene::from)`, or `Winter` within
    1 Dec – 6 Jan. This keeps sounds untouched ("For Jonas" item 1).
  - Use `seasonal::today` and `date_override`, so `DILLA_SEASONAL_DATE` drives both features.
  - Tests:
    - the §2 sequence for 12 Dec – 6 Jan;
    - every sounds vector unchanged;
    - 1 Apr 2029.
  - The test gate becomes "only `date_override` in test builds".
- **B2: `effects_off_through`.**
  - Store `effects.seasonalOffThrough` in `desktop.json` (`SeasonalPrefs`-style, with an `OWNERSHIP.md` row).
  - Runs are taken over `scene_for`.
  - Tests (§11):
    - off on 24 Dec → through 6 Jan;
    - off in November → through 6 Jan;
    - off on 30 Mar 2029 → through 2 Apr;
    - on again.
- **B3: strings (flow 21) and the Settings switch.**
  - The "Seasonal effects" toggle goes beside "Seasonal sounds". Its hint is "off until {date}".
  - The search anchor is `effects-seasonal`.
  - The voice-settings golden is re-blessed.
- **B4: the shared toast.**
  - Extend the sounds toast with the both, effects-only and winter texts. The rule is pure:
    `toast_text(sounds_on, effects_on, scene) -> Option<Key>`. The winter toast shows once per winter.
  - Reduced motion (hides the effects entirely; the seasonal sounds' toast still shows under Reduce motion: it is a sound, not motion, Jonas, 2026-12-18) and the call-sounds gate follow "For Jonas" items 3 and 4.
- **B5: the title-bar seasonal button and the command.**
  - The button is shown only while a scene is active. Its icon matches the scene (Lucide `snowflake` for winter,
    with the icon per holiday in each Phase C slice). It toggles effects like the switch.
  - "Shake it off" in the Ctrl+K palette: a new `Navigate` variant (`screens/search/providers.rs`), shown only while
    the scene is Moving. It sends four knocks of 0.6, 110–120 ms apart, alternating.
  - The title-bar and palette goldens are re-blessed.

# Phase C: one holiday per slice

Outline only. Each slice ships whole and has:
- the scene's `Scene` variant;
- pure seeded tests;
- the drawing;
- a screenshot next to `png/<holiday>.png` and `-shaken.png`;
- a shake recording.

**C0, shared groundwork (first, before any holiday):**
- the flutter, tumble and rise motions with depth `z` (spec §6, one test per motion step);
- lying pieces on ledges: 70 %, the insets, capacity `w ÷ (len × 1.1)`, flattened to 58 %;
- a `Decorations` scheduler. Each item has its own `chance`, `delay ∈ [0, 620] ms`, return timer and **fresh random
  placement, colour, kind, size and tilt on return**. This is where "nothing in unison" is enforced. Tests:
  - `one_knock_puts_out_candles_at_distinct_times`;
  - `at_least_one_stays`;
  - `touching_one_affects_exactly_one`;
  - `each_returns_on_its_own_timer`;
- sitters on avatars of 26 px and up, on the upper rim only;
- the glow helper: a round quad with a box shadow. The spike showed that stacked discs ring, so the spec's
  "two or three stacked circles" option is dropped.

**Slice order** (nearest date first, then cheapest):
1. Christmas (hats, lights)
2. New Year (confetti, streamers, fireworks)
3. Valentine's Day
4. April Fools' (reuses winter, upside down)
5. Easter (eggs: the §11 random tests)
6. Walpurgis Night (bonfire, embers)
7. Midsummer (crowns, growing flowers: the §11 one-by-one tests)
8. Halloween (leaves, pumpkins, webs, spider)
9. Lucia (crowns with candles, the Advent arch: the §11 one-by-one tests)
10. Dilla's birthday (balloons over the header, accepted in §13.1; party hats)

Each slice adds its CPU measurement if it is heavier than winter. The heaviest is likely New Year or Walpurgis Night.

---

## Spec coverage

| Spec | Where |
|---|---|
| §2 calendar, winter | A2 (temporary), B1 |
| §3 setting, toast | B2–B4 |
| §4 layer, drawing | A4; glows in C0 |
| §5 ledges | A3, plus the differences table |
| §6 falling, landing, loose | A1 (drift, pile); C0 (other motions, lying pieces) |
| §7 holidays | winter A1/A4; the rest C1–C10 |
| §8 shake, brush, command, unison | A5 (shake, brush), B5 (command), C0 (unison) |
| §8 Wayland | A2 `shake_supported`, A5 test |
| §9 reduced motion, pauses, budget, CPU, logging, goldens | A2, A4, A6; Global Constraints |
| §10 strings | B3, B4 (prefix per "For Jonas" item 2) |
| §11 tests | A1/A2/A4/A5 (pure, client); B1/B2/B4; C0 and the slices (one by one, random) |
| §13 decisions | 1 → C10; 2 → A2/B1; 3 → B2–B4; 4 → A4; 5 → A5; 6 → the ledge table; 7 → B5; 8 → the phase order |
