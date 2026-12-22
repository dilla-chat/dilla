# Seasonal effects, Phase C (one holiday per slice) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give each of the ten holidays its own effect (spec §7) in the GPUI desktop client, replacing the plain winter
snow that Phase B draws on Lucia, Christmas and New Year, and adding effects on the holidays outside winter.

**Architecture:**
- **C0, the groundwork, builds everything two holidays share, once.** It adds:
  - the three other motions and depth `z`;
  - pieces that lie on ledges;
  - the one-by-one decoration scheduler;
  - knocked-off bodies and short-lived sparks;
  - wide-ledge and avatar-rim placement;
  - a shared piece budget;
  - the drawing pen and the glow;
  - a registry with one stub module per holiday.
- **Each slice C1–C10 fills its own two stub files**, a pure one under `sim/holidays/` and a drawing one under
  `paint/`, and flips that module's `READY` to `true`. `Scene::for_theme` reads `READY`, so a slice turns its holiday on
  without editing a shared file. Until a slice ships, its days behave exactly as today: winter snow inside
  1 Dec – 6 Jan, nothing outside it.
- The layer (`layer.rs`) stays one tree-level canvas under every popup (PR #294). A dialog's or popover's ledge still
  paints what sits on it through the store's pile painter ("Keep piles on dialogs"). C0 widens that painter from "the
  pile" to "everything on that ledge".

**Tech Stack:** Rust 2024, GPUI (`gpui-pre 0.3.12`, vendored in `core/vendor/`; `PathBuilder` fill and stroke, quads
with box shadows, no radial gradients, no blur on paths, no additive blending), crates `dilla-desktop` and
`dilla-desktop-ui`, `jiff::civil::Date`, features `test-hooks`/`automation`, `TestAppContext`.

**Spec:** `docs/superpowers/specs/2026-12-18-seasonal-effects-design.md`. §6 (motions), §7 (holidays), §8 (knocks),
§11 (tests) and §13 (Jonas's decisions, binding). Every number, colour and outline the spec does not spell out comes from
`docs/design/signal/seasonal/seasons.reference.js` (cited below as `ref l.N`). The look is in
`docs/design/signal/seasonal/png/<holiday>.png` and `-shaken.png`, and the drawing spike is in `…/seasonal/spike/`.
Decisions already taken are in `docs/superpowers/plans/2026-12-18-seasonal-effects.md` ("Ledges: differences for Jonas",
"For Jonas: spec contradictions") and in `docs/superpowers/plans/2026-12-19-seasonal-effects-phase-b.md` ("Jonas answers").

**Branch:** `feat/seasonal-phase-c`, which carries `main` at `d6811106b` (PR #294) or later. A PR waits until the previous
desktop release is published, and nothing is released until Jonas says go (see "For Jonas" item 2 for Christmas).

**Order and parallelism:** C0 comes first and alone. Then the slices run in two lanes, one builder each, in the same
worktree, on disjoint files:

| Lane A | Lane B |
|---|---|
| C1 Christmas | C2 New Year |
| C3 Valentine's Day | C4 April Fools' |
| C5 Easter | C6 Walpurgis Night |
| C7 Midsummer | C8 Halloween |
| C9 Lucia | C10 Dilla's birthday (needs C1 and C2 merged) |

Each row of that table may run at once. The order is the outline's (`2026-12-18-seasonal-effects.md` "Phase C"): nearest
date first, then cheapest. Both lanes share only the user docs and the README, and those are edited under the docs
protocol below. Each slice is one PR, or one commit set that can ship alone.

---

## Global Constraints

**Project rules (every task)**
- Log nothing. No `log::`/`tracing::` call is added, and no message content, id, name, path or date reaches a log line, a
  panic message or a test-hook string. Nothing is sent. Phase C stores nothing new.
- Build commands always run as `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- <args> --locked`, written
  below as `cargo! <args>`. On dilla-mbp, `<dg>` is `$HOME/.cache/dg`. Run one cargo command at a time, never `cargo clean`,
  check `df -h` before a build, and after each task run `npm run target:cap` and `bash /home/thim/.cache/dg/prune-dg.sh`
  (Linux only).
- Locally, run only the tests of the files the task touched (the commands are in each task). CI runs the rest after the
  push. Act on the first failing CI job.
- Git:
  - `git add <paths>`, then `git commit -s --only <paths> -F /home/thim/.cache/dg/<task>.msg`;
  - the message ends with the session's `Co-Authored-By` and `Claude-Session` lines;
  - no `--amend`, `rebase`, `stash`, force push, `git add -A` or `--no-verify`; never chain with `&&`.
  - Two builders share the worktree, so a builder never stages a path the other lane owns.
- Strings change only in `clients/desktop/strings/*.ts` plus the flow doc in `docs/design/flows/`, then
  `node scripts/gen-gpui-strings.mjs`. `strings.rs`, `tokens.rs` and `icon_names.rs` are generated: never edit them by hand.
  Only C3 changes a string (For Jonas 10). No slice adds a toast text: the shared toast already reads
  "{theme} sounds and effects are on until {date}." (Phase B).
- No `px(<digit>)` literal under `dilla-desktop/src/screens/` (`no_window_coordinates_in_screens`). Every spec number is a
  named `const` in its holiday module (`sim/` holds plain `f32`).

**Behaviour (spec and Jonas, binding)**
- **Nothing happens in unison** (§8). Every candle, flower, bulb, hat, egg, pumpkin and balloon draws its own chance and
  delay, and runs its own return timer, through `sim::decor::Decors` (C0). By construction:
  - no two decorations go within 1 ms of each other in one knock;
  - one knock never takes every lit or present item of a group: the last one drawn stays.
- Placement, colour, kind, size and tilt are picked at random each time something appears or returns, from the
  `EffectsRng` passed in. The one exception is cobweb spoke lengths, fixed per session.
- `sim/` stays pure: no `gpui`, no clock, no environment. Time comes in as `dt_ms`, capped at `MAX_DT_MS` 50, with
  `k = dt_ms / 16.7`.
- The layer stays one canvas: no element per piece, no pointer events, no focus, no a11y node, and never
  `stop_propagation`. No frame is requested while off, paused or under Reduce motion. While paused, settled things stay
  drawn, still (§13.4): candles, bulbs and the fire stop flickering, and timers do not run.
- Reduce motion hides the season entirely, holiday effects included. Turning it on clears every bit, decoration and spark
  at once, with nothing thrown.
- No shake on Wayland (§13.5): there, brush and "Shake it off" only.
- At most `MAX_PIECES` 900 pieces exist at once: snow, fragments, bits, lying pieces in flight, sparks and bodies together
  (`sim::budget`). Three slow frames halve the falling snow and the falling bits.
- Sizes on avatars scale by `s = w / 36` (the real message avatar is 30 px, so `s = 30/36`; member 28 → `28/36`). A hat or
  crown sits on circle avatars of 26 px and up, on the upper rim only. A count the spec gives "on a 36 px avatar" applies
  at `w >= 30`; the "28 px" count applies below 30 (earlier plan, "For Jonas" item 5: five Lucia candles at 30, three at
  28; Midsummer by the same rule: nine flowers at 30, seven at 28).
- "Wide" means `w >= 200` (§5). Only wide ledges hold eggs, pumpkins and growing flowers.
- No snow, bit or decoration is drawn in the top bar or the server rail. The top bar's bottom edge (`Solids::ceiling`) is
  where lights, webs, the spider and balloons hang. The rail's right edge (`Solids::wall`) is the content's left end
  (`ref` uses x = 64 for it).
- Allocation: our buffers are allocated once (`Vec::with_capacity`, `clear()`). The accepted per-frame allocation is GPUI's
  own `gpui::Path` per **colour batch** (one path per colour, not per piece; alpha quantised to 8 steps), as winter's
  piles already do.
- Goldens never show an effect. A test build has no date, so it has no scene. A golden that moves is a bug, not a
  re-bless.

**Docs protocol (both lanes)**
- The docs step is each slice's last step. It edits `docs/user/getting-started.md` and `README.md` only after
  `git diff --quiet -- docs/user/getting-started.md README.md` succeeds (the other lane has nothing pending there), and it
  commits them at once.
- In `getting-started.md`, under "### In December Dilla snows a little", the first slice to finish adds
  "### Holiday effects" with one intro line ("On some holidays the season brings something of its own. Turn it off like
  the snow."). Each slice adds one bullet there, in calendar order.
- In `README.md`, the first slice adds the row "Holiday effects (unreleased)" after the "Winter snow" row. Each slice adds
  its holiday to it, in calendar order.
- No new screenshot goes in docs: the effects are random.
- `npm run check:docs` and `npm run check:copy` pass.

**Models:** C0 opus. C1 and C4 opus (C1 is the first consumer of C0's API, C4 changes winter's own simulation). The other
slices are sonnet. Reviews of C0, C1 and C4 run on opus, and the other reviews on sonnet. Every slice's parity shots get
one opus look against the PNG.

## Review Focus

1. **Midnight between scenes.** On 23→24 Dec the piles stay and the hats and lights appear. On 26→27 Dec the hats and
   lights go quietly and the snow goes on. On 30→31 Dec every pile is thrown (New Year has no snow) and the confetti
   starts. No frame stalls and nothing leaks.
   - Tests: `a_scene_change_keeps_piles_only_if_both_scenes_pile` (C0),
     `midnight_into_christmas_keeps_the_snow_and_adds_hats` (C1), `midnight_into_new_year_throws_every_pile` (C2).
2. **Clicks through decorations.** A hat over an avatar, a bulb over the channel header, a balloon over the header and a
   pumpkin on the composer must never take a press or a hover.
   - Tests: `a_click_under_a_hat_and_a_bulb_presses` (C1), `a_click_under_a_balloon_presses_the_header` (C10),
     `a_click_under_a_pumpkin_presses_the_composer` (C8).
3. **Decorations on dialogs.** An egg, a pumpkin, a flower or a lying petal on a dialog's wide ledge is painted over that
   dialog and under a popover opened in it, and it falls when the dialog closes.
   - Tests: `a_dialog_paints_what_lies_on_it` (C0, lying pieces), `an_egg_on_a_dialog_is_over_the_dialog` (C5).
4. **The shared budget.** A firework burst, a balloon pop or a shake with hats flying, at a full budget, must not exceed 900
   and must not drop piled snow.
   - Tests: `every_kind_counts_against_900` (C0), `a_burst_never_exceeds_the_budget` (C2).
5. **Pause and Reduce motion with decorations.** Hidden or under battery saver, decorations stay drawn and their timers
   hold. Under Reduce motion everything goes at once.
   - Tests: `paused_decorations_stay_still_and_keep_their_timers` and `reduce_motion_clears_a_holiday_at_once` (C0).

---

## File structure (Phase C)

All paths are under `clients/desktop/dilla-desktop/src/screens/effects/` unless given in full.

| File | Owner | Responsibility |
|---|---|---|
| `sim/mod.rs` | C0 | `Scene` with all 11 variants; re-exports |
| `sim/motion.rs` (+`motion/tests.rs`) | C0 | `Motion`, `BitKind`, `Bit`, `breeze`, `step_bit`, `fall_speed`, `spawn_bit` |
| `sim/bits.rs` (+tests) | C0 | `Bits`: the non-snow pieces in the air, wrap, box rule, loose bits |
| `sim/lying.rs` (+tests) | C0 | `Lying`: pieces lying on ledges (70 %, insets, capacity, flat), sync, knock, brush |
| `sim/decor.rs` (+tests) | C0 | `Decors`: per-item chance, delay, return; `nearest` |
| `sim/bodies.rs`, `sim/fx.rs` (+tests) | C0 | Knocked-off decorations falling; sparks, puffs, flashes |
| `sim/spots.rs` (+tests) | C0 | `Spot`, `Role`; `rim_point`, `wears`, `scale`; `place_on_wide` |
| `sim/budget.rs` | C0 | `room(..)`, shared by all piece kinds |
| `sim/hats.rs` (+tests) | C0 | Hats on avatars (Santa, party): `Hats` over `Decors` and `Bodies` |
| `sim/holidays/mod.rs` | C0 | `Recipe`, `ready`, `recipe`, `Extra` (dispatch to each holiday) |
| `sim/holidays/<holiday>.rs` (+`<holiday>/tests.rs`) | C0 stub, slice fills | That holiday's pure state, `READY`, `RECIPE` |
| `paint/mod.rs`, `paint/pen.rs` | C0 | `Pen` (transform, shapes, colour batches), `glow`, `leaf_dab`, `paint_extra` dispatch |
| `paint/<holiday>.rs` | C0 stub, slice fills | That holiday's drawing |
| `season.rs` | C0 | `for_theme` through `holidays::ready`; data-driven tests |
| `mod.rs` | C0 | `icon_of` total |
| `layer.rs` | C0 (C4: `paint_pile` only) | Owns bits, lying, decor state, bodies, fx; scene switch; overlay painter widened |
| `hooks.rs` | C0 | `force_scene` |
| `sim/field.rs`, `sim/pile.rs` | C4 only | Upward snow and hanging piles |
| `clients/desktop/design/icons.ts` + generated | C0 | Five new Lucide 1.57.0 icons |
| `clients/desktop/dilla-desktop/tests/effects_support/mod.rs` | C0 | The app-test helpers moved out of `tests/effects.rs` |
| `clients/desktop/dilla-desktop/tests/effects_<holiday>.rs` | each slice | That holiday's app tests |

---

### Task C0: Shared groundwork

**Model:** opus. **Parallel:** none (everything else waits for it).

**Files:**
- Create: the C0 rows of the table above, including the ten stubs `sim/holidays/{lucia,christmas,new_year,valentines,april_fools,easter,walpurgis,midsummer,halloween,birthday}.rs`
  and `paint/<same>.rs`.
- Modify:
  - `sim/mod.rs`, `season.rs`, `mod.rs` (`icon_of`, `pub mod paint`), `layer.rs`, `hooks.rs`, `sim/field.rs`;
  - `sim/field.rs` changes in two ways only: `Field::room` subtracts `others`, and the flake target is set by the recipe;
  - `clients/desktop/dilla-desktop/tests/effects.rs` (helpers move out; `mod effects_support;`).
- Modify: `clients/desktop/design/icons.ts`, then run `node scripts/gen-gpui-tokens.mjs`. That regenerates
  `dilla-desktop-ui/src/icon_names.rs` and adds `assets/icons/{tree-pine,egg,flower,ghost,cake}.svg`.

**Interfaces (produced; the slices use exactly these):**

```rust
// sim/mod.rs
pub enum Scene { Winter, Lucia, Christmas, NewYear, Valentines, AprilFools, Easter, Walpurgis, Midsummer, Halloween, Birthday }

// sim/motion.rs
pub enum Motion { Drift, Flutter, Tumble, Rise }
pub struct BitKind { pub weight: u8, pub shape: u8, pub dir: f32 /* +1 falls, -1 rises */, pub size: (f32, f32),
    pub colors: u8, pub alpha: (f32, f32), pub settles: bool, pub motion: Motion, pub slow: f32, pub sway: f32,
    pub boxed: bool /* obeys the box rule (For Jonas 4) */ }
pub struct Bit { pub x: f32, pub y: f32, pub r: f32, pub z: f32, pub vx: f32, pub vy: f32, pub dx: f32, pub phase: f32,
    pub s: f32, pub rot: f32, pub rot0: f32, pub spin: f32, pub vs: f32, pub vr: f32, pub kind: u8, pub color: u8,
    pub alpha: f32, pub loose: bool, pub age: f32 }
pub fn breeze(t_ms: f64) -> f32;                       // 0.25 + 0.2 * sin(t * 0.0004)
pub fn fall_speed(r: f32, slow: f32, z: f32, rng: &mut EffectsRng) -> f32; // (0.35 + min(r,2.5)*0.38 + u*0.25)*slow*z
pub fn step_bit(b: &mut Bit, kind: &BitKind, t_ms: f64, k: f32);
pub fn spawn_bit(kinds: &[BitKind], w: f32, h: f32, anywhere: bool, rng: &mut EffectsRng) -> Bit;

// sim/spots.rs
pub enum Role { Avatar, Composer, VoicePanel, Other }
pub struct Spot { pub key: u64, pub x: f32, pub top: f32, pub w: f32, pub outline: Outline, pub role: Role, pub layer: usize }
impl Spot { pub fn wide(&self) -> bool; pub fn wears(&self) -> bool /* Avatar && Circle && w >= 26 */;
    pub fn scale(&self) -> f32 /* w / 36 */; pub fn rim_point(&self, angle: f32, d: f32) -> (f32, f32);
    pub fn dip_at(&self, px: f32) -> f32 /* ref l.204 */ }
pub fn place_on_wide(spots: &[Spot], taken: &[(u64, f32)], min_gap: f32, margin: f32, rng: &mut EffectsRng) -> Option<(u64, f32)>;

// sim/lying.rs
pub struct Lying; // keyed by spot key, like Piles
impl Lying { pub fn land(&mut self, b: &Bit, prev_y: f32, spots: &[Spot], refuse: impl Fn(u64) -> bool, rng: &mut EffectsRng) -> bool;
    pub fn sync(&mut self, spots: &[Spot], room: usize, out: &mut Vec<Bit>);
    pub fn knock(&mut self, part: f32, push: f32, rng: &mut EffectsRng, out: &mut Vec<Bit>);
    pub fn brush(&mut self, x: f32, y: f32, push: f32, rng: &mut EffectsRng, out: &mut Vec<Bit>);
    pub fn on(&self, key: u64) -> &[Lie]; pub fn len(&self) -> usize; pub fn clear(&mut self) }
pub struct Lie { pub x: f32 /* from the spot's left */, pub r: f32, pub kind: u8, pub color: u8, pub rot: f32, pub flip: bool }

// sim/decor.rs
pub struct Rules { pub chance: f32, pub delay: (f32, f32), pub back: (f32, f32), pub pop_in_ms: f32 }
pub enum Phase { On, Going { in_ms: f32, push: f32 }, Off { back_in_ms: f32 }, Back { age_ms: f32 } }
pub enum Event { Gone { i: usize, push: f32 }, Back { i: usize } }
pub struct Decors; // Vec<(Phase, wobble)>
impl Decors { pub fn new(n: usize, rules: Rules) -> Self; pub fn resize(&mut self, n: usize);
    pub fn knock(&mut self, part: f32, push: f32, rng: &mut EffectsRng) -> usize; // wobble = 1 for every On item
    pub fn touch(&mut self, i: usize, push: f32, rng: &mut EffectsRng) -> bool;   // goes now
    pub fn step(&mut self, dt_ms: f32, k: f32, rng: &mut EffectsRng, out: &mut Vec<Event>);
    pub fn phase(&self, i: usize) -> Phase; pub fn wobble(&self, i: usize) -> f32; pub fn len(&self) -> usize;
    pub fn pop_scale(&self, i: usize) -> f32 } // ref l.418: 0.3 + 0.7 * (1 - (1 - age/pop)^3) while Back
pub fn nearest(points: impl Iterator<Item = (usize, f32, f32)>, at: (f32, f32), reach: impl Fn(f32, f32) -> bool) -> Option<usize>;

// sim/bodies.rs, sim/fx.rs
pub struct Body { pub x: f32, pub y: f32, pub vx: f32, pub vy: f32, pub rot: f32, pub vr: f32, pub item: u32 }
pub struct Bodies; impl Bodies { pub fn throw(&mut self, x: f32, y: f32, rot: f32, dir: f32, item: u32, rng: &mut EffectsRng) -> bool;
    pub fn step(&mut self, k: f32, h: f32); pub fn iter(&self) -> impl Iterator<Item = &Body>; pub fn len(&self) -> usize; pub fn clear(&mut self) }
pub struct Spark { pub x: f32, pub y: f32, pub px: f32, pub py: f32, pub vx: f32, pub vy: f32, pub g: f32, pub drag: f32,
    pub life: f32, pub max: f32, pub r: f32, pub color: u8, pub trail: bool, pub flash: bool, pub tag: u8 }
pub struct Fx; impl Fx { pub fn push(&mut self, s: Spark) -> bool; pub fn step(&mut self, dt_ms: f32, k: f32, ended: &mut Vec<Spark>);
    pub fn iter(&self) -> impl Iterator<Item = &Spark>; pub fn len(&self) -> usize; pub fn clear(&mut self) }

// sim/hats.rs (Christmas and the birthday)
pub struct Hats; impl Hats { pub fn new(rules: Rules) -> Self; pub fn sync(&mut self, spots: &[Spot], rng: &mut EffectsRng);
    pub fn knock(..); pub fn brush(&mut self, at: (f32, f32), push: f32, bodies: &mut Bodies, rng: &mut EffectsRng);
    pub fn step(&mut self, dt_ms: f32, k: f32, bodies: &mut Bodies, rng: &mut EffectsRng);
    pub fn worn(&self) -> impl Iterator<Item = WornHat>; pub fn wears(&self, key: u64) -> bool }
pub struct WornHat { pub key: u64, pub x: f32, pub y: f32, pub s: f32, pub tilt: f32, pub wobble: f32, pub variant: u8, pub scale: f32 }

// sim/budget.rs
pub fn room(used: &[usize]) -> usize; // MAX_PIECES - sum, saturating

// sim/holidays/mod.rs
pub struct Recipe { pub snow: usize, pub piles: bool, pub up: bool /* April Fools' only; the layer reads it from C4 */, pub bits: &'static [BitKind], pub bit_count: usize }
pub fn ready(scene: Scene) -> bool;          // Winter true; else <module>::READY
pub fn recipe(scene: Scene) -> &'static Recipe;
pub enum Extra { None, Lucia(lucia::State), Christmas(christmas::State), /* … one per holiday */ }
pub struct World<'a> { pub w: f32, pub h: f32, pub ceiling: f32, pub wall: f32, pub spots: &'a [Spot], pub t_ms: f64 }
impl Extra { pub fn new(scene: Scene, rng: &mut EffectsRng) -> Self;
    pub fn step(&mut self, dt_ms: f32, k: f32, world: &World, parts: &mut Parts, rng: &mut EffectsRng);
    pub fn knock(&mut self, part: f32, push: f32, world: &World, parts: &mut Parts, rng: &mut EffectsRng);
    pub fn brush(&mut self, at: (f32, f32), push: f32, world: &World, parts: &mut Parts, rng: &mut EffectsRng);
    pub fn moved(&mut self, dx: f32, dy: f32);
    pub fn refuses(&self, key: u64) -> bool; // an avatar wearing a hat or crown takes no lying piece
    pub fn moving(&self) -> bool;             // needs frames even with nothing in the air
    pub fn source(&self, world: &World) -> Option<Source>; // where risers start (Walpurgis embers)
    #[cfg(any(test, feature = "test-hooks"))] pub fn probe(&self, world: &World, out: &mut Vec<DecorProbe>) }
pub struct Parts<'a> { pub bits: &'a mut Bits, pub fx: &'a mut Fx, pub bodies: &'a mut Bodies, pub room: usize }
pub struct DecorProbe { pub what: &'static str, pub i: usize, pub key: u64, pub at: (f32, f32), pub on: bool }

// Each stub module sim/holidays/<h>.rs:
pub const READY: bool = false;
pub const RECIPE: Recipe = /* the spec's counts and kinds, data only (filled by C0 from §7 and ref THEMES l.6-28) */;
#[derive(Default)] pub struct State;   // methods matching Extra's, all no-ops

// paint/pen.rs
pub struct Pen; // reused scratch; batches by (colour, alpha step)
impl Pen { pub fn at(&mut self, x: f32, y: f32, rot: f32, sx: f32, sy: f32); pub fn ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, rot: f32, color: u32, alpha: f32);
    pub fn circle(..); pub fn rect(..); pub fn poly(&mut self, pts: &[(f32, f32)], color: u32, alpha: f32);
    pub fn bezier_shape(&mut self, cmds: &[Cmd], color: u32, alpha: f32); pub fn stroke(&mut self, cmds: &[Cmd], width: f32, color: u32, alpha: f32);
    pub fn flush(&mut self, window: &mut Window) }
pub enum Cmd { Move(f32, f32), Line(f32, f32), Quad(f32, f32, f32, f32), Cubic(f32, f32, f32, f32, f32, f32), Close }
pub fn glow(window: &mut Window, x: f32, y: f32, r: f32, color: u32, alpha: f32); // round quad + box shadow, metrics::css_blur
pub fn leaf_dab(pen: &mut Pen, x: f32, y: f32, r: f32, angle: f32, color: u32); // ref l.143
pub fn paint_extra(extra: &Extra, world: &World, pen: &mut Pen, window: &mut Window, t_ms: f64);
pub fn paint_on(extra: &Extra, key: u64, world: &World, pen: &mut Pen, window: &mut Window, t_ms: f64);

// hooks.rs (test-hooks only)
pub fn force_scene(scene: Option<Scene>, cx: &mut App); // bypasses the calendar and `ready`; refreshes windows
// layer.rs probes (test-hooks only)
pub fn scene(window: WindowId, cx: &App) -> Option<Scene>;
pub fn bits(window: WindowId, cx: &App) -> Vec<(f32, f32, u8)>;   // (x, y, kind) of bits in the air
pub fn lying(window: WindowId, cx: &App) -> Vec<(ledge::LedgeKind, usize)>;
pub fn decor(window: WindowId, cx: &App) -> Vec<DecorProbe>;
pub fn parts(window: WindowId, cx: &App) -> [usize; 5]; // snow+frags, bits, fx, bodies, lying in flight
```

**Rules C0 decides:**
- **Motions, from spec §6 verbatim.**
  - Drift: `dx = breeze + 0.35 × sin(t × 0.0012 × s + phase)`.
  - Flutter: `a = t × 0.0021 × s + phase`; `dx = 0.6 × breeze + cos(a) × 1.25 × sway`; `dy = vy × (0.5 + 0.5 × |cos a|)`;
    `rot = rot0 + sin(a) × 0.85`.
  - Tumble: `dx = breeze + sin(t × 0.003 × s + phase) × 0.55`; `spin += vs × k`; `rot += 0.01 × k`. The back shows while
    `cos(spin) < 0`.
  - Rise: `dx = 0.5 × breeze + sin(t × 0.0016 × s + phase) × 0.5`; `rot = sin(…) × 0.2`.
  - Spawn: `s` in [0.5, 1.1], `z` in [0.72, 1.2], `r = size × z`, alpha × `(0.75 + 0.25 z)`, `vs = ±[0.12, 0.3]`,
    `rot0` in [-0.5, 0.5] (`ref l.267`).
  - Loose bits: gravity 0.14 a frame, drag 0.985, tumbling (`vr`, `vs`); they never land.
- **Wrap.** A falling bit that leaves the window below (`y > h + 40`) or sideways (more than 60 px out) is re-spawned at
  the top (`y` in [-42, -12]) at a random x in [-40, w + 40]. A rising bit is re-spawned at the bottom (`y` in
  [h + 12, h + 42]). Loose bits are removed.
- **The box rule for bits** (For Jonas 4, recommended (a)). A falling `boxed` bit that enters a solid box (`Solids`) from
  a side or from below fades out in place over 300 ms and is replaced at the top. Risers and sparks are not boxed. A loose
  bit ends when it meets any box.
- **Lying** (§6).
  - A settling bit that crosses a spot's top (the spot's `dip_at` outline) in one step of at most 12 px lies down there
    with chance 0.7, but only at least 6 px in from the ends (22 % of `w` on a circle).
  - Capacity: `max(1, floor(w / (2r × 1.1)))`.
  - Drawn at 58 % height, with `rot` in [-0.45, 0.45], plus π half the time, plus π/2 for leaf shapes (`ref l.293`).
  - An avatar that `Extra::refuses` takes none.
  - `sync`: a spot that moved (more than 0.05 px, as `pile.rs::same_place`) or went away drops what it holds as loose
    bits (`vx = push × [0.4, 1.4] ± 0.8`, `vy = -[0.8, 2.6]`), within `room`. Past the room the pieces are dropped quietly
    (they are not snow, so the never-lost rule does not apply). The spot starts empty.
  - `knock(part)` takes each piece with chance `part`.
  - `brush` takes each piece within 16 px of x with chance 0.8 (§8.2), within 26 px above / 22 px below the top.
- **Decors.**
  - `knock` draws per On item `chance × part`. Each chosen item gets its own delay in `rules.delay`, redrawn (up to 8
    times, then nudged +1 ms) while within 1 ms of another delay of this knock.
  - If every On item was chosen, the one drawn last is un-chosen.
  - An item that goes emits `Event::Gone` and starts `Off` with a fresh `back` in `rules.back`. When the time is up it
    emits `Event::Back`; the holiday re-picks its look there.
  - `Back` lasts `pop_in_ms`, then the item is On again.
  - `touch` makes exactly one item go now.
  - Wobble decays ×`0.96^k` (`ref l.323`).
- **Scene switch** (the layer, at a frame whose scene differs from the last one, with the mode still Moving):
  - the falling snow's target becomes `recipe.snow`;
  - if the old scene piled and the new one does not, every pile is knocked with share 1.0 into `reflow_loose`, as a view
    change does;
  - bits, lying pieces, sparks, bodies and the old `Extra` are cleared quietly;
  - `Extra::new(new)` is built.
- **Budget.** `Field::room()` becomes `MAX_PIECES - (field + frags + bits + fx + bodies)`. `Bits`, `Fx` and `Bodies` refuse
  a push past it (they return `false`), and the budget halving sets `bit_count / 2` too.
- **The overlay painter** (`layer.rs::paint_overlay_pile`) becomes `paint_overlay_ledge(key)`. It paints the pile, then
  that spot's lying pieces, then `paint::paint_on(extra, key, …)`. The tree-level pass skips those spots as it skips
  their piles. Paint order at tree level: piles → lying → `paint_extra` (ledge decorations, lights, webs, fire) → bits →
  bodies → fx → snow and fragments. Everything is clipped below the ceiling, and nothing is drawn while `blank`.
- **Window moves.** Bits shift like flakes. `Extra::moved(dx, dy)` gets the move (lights swing, balloons lag).
- **Frames** run while `Extra::moving()`, or while bits, fx or bodies exist, besides winter's own reasons.
- **Icons:**
  - `icon_of` covers every scene: Winter and April Fools' `Snowflake`, Lucia `Crown`, Christmas `TreePine`, New Year
    `Sparkles`, Valentine's `Heart`, Easter `Egg`, Walpurgis `Flame`, Midsummer `Flower`, Halloween `Ghost`, birthday
    `Cake` (For Jonas 1).
  - Vendor `tree-pine`, `egg`, `flower`, `ghost` and `cake` from Lucide **1.57.0**, with their SHA-256 lines. If one is
    missing at that tag, use the nearest existing icon and say so in the report.

- [ ] **Step 1: write the failing tests (pure).**
  - `sim/motion/tests.rs`, with `k = 1`, `t = 0`, `s = 1`, so `breeze = 0.25`:
    - `drift_moves_by_breeze_and_sway`: phase 0 gives `dx = 0.25`; phase π/2 gives `dx = 0.25 + 0.35`.
    - `flutter_swings_wide_and_slows_at_each_end`: phase 0, sway 1 gives `dx = 1.40`, `dy = vy` and `rot = rot0`. Phase π/2
      gives `dx = 0.15`, `dy = 0.5 vy` and `rot = rot0 + 0.85`.
    - `tumble_sways_and_shows_its_back`: phase π/2 gives `dx = 0.80`; `spin` grows by `vs`; the back shows iff
      `cos(spin) < 0`.
    - `rise_goes_up`: `dir = -1` gives `y` falling; phase π/2 gives `dx = 0.625`.
    - `depth_scales_size_and_speed_not_snow`: over 1000 seeded spawns `z` is within [0.72, 1.2], `r / size` equals `z`,
      and for `r = 2.0`, `slow = 1`, `fall_speed` is within [0.7992, 1.632].
    - `a_long_frame_moves_as_50_ms`: `dt` of 100 and of 50 give the same step.
    - `a_bit_that_leaves_comes_back_on_its_far_side`: below the window it comes back at the top; a riser above it comes
      back at the bottom; a loose one is removed.
  - `sim/bits/tests.rs`:
    - `a_boxed_bit_that_hits_a_side_fades_in_300_ms`.
    - `a_riser_passes_through_boxes`.
    - `the_target_count_stays_in_the_air`.
  - `sim/lying/tests.rs`:
    - `a_crossing_piece_lies_down_70_percent_of_the_time`: 10 000 seeded crossings give a share within [0.68, 0.72].
    - `insets_are_6_px_and_22_percent_on_a_circle`.
    - `a_ledge_holds_width_over_len_times_1_1`: `w = 200`, `r = 5` gives 18.
    - `a_lying_piece_lies_flat_along_the_edge`.
    - `an_avatar_that_refuses_takes_none`.
    - `a_loose_piece_never_lands` (§11).
    - `a_ledge_that_moves_or_disappears_drops_what_it_holds` (§11): every piece becomes loose with `vy < 0`, and
      `on(key)` is empty.
    - `brushing_takes_80_percent_within_16_px`: 1000 seeded brushes take a share within [0.77, 0.83], and nothing past
      16 px.
  - `sim/decor/tests.rs` (§11's one-by-one checks, generic; `Rules { chance: 0.4, delay: (0, 620), back: (1800, 6000), .. }`,
    40 items, seeds 0..64):
    - `one_knock_sends_items_at_distinct_times_within_the_delay`: every pairwise gap of `Gone` times ≥ 1 ms, all ≤ 620 ms.
    - `at_least_one_stays`: also with `chance: 1.0` and `part: 1.0`, at least one is On after 700 ms.
    - `touching_one_affects_exactly_one`.
    - `each_returns_on_its_own_timer`: the `Back` times are pairwise distinct and within `back` after its own `Gone`.
    - `a_paused_decor_keeps_its_timers`: no `step` means no change.
  - `sim/spots/tests.rs`:
    - `hats_sit_only_on_round_avatars_of_26_px_and_up`: 30 → yes, 28 → yes, 24 → no, a rounded 30 → no.
    - `scale_is_width_over_36`.
    - `wide_placement_keeps_28_px_apart_and_18_px_from_the_ends`: 500 seeds.
    - `placement_is_weighted_by_width`: spots 200 and 600 wide give shares within [0.2, 0.3] and [0.7, 0.8].
    - `only_wide_spots_are_used`.
  - `sim/hats/tests.rs`:
    - `every_wearing_avatar_gets_one_hat`.
    - `a_hat_follows_its_avatar_when_it_scrolls` (For Jonas 6, recommended (b)).
    - `a_knocked_hat_falls_as_a_body_and_comes_back`.
  - `sim/bodies/tests.rs`, `fx/tests.rs`:
    - `a_body_falls_with_gravity_0_2_and_leaves_below`.
    - `a_spark_lives_its_life_and_ends`.
  - `sim/budget.rs`, `every_kind_counts_against_900`: with 800 snow, a `Fx::push` of 200 takes 100; a `Bodies::throw` at 900
    returns false.
  - `season.rs` (replaces `only_winter_has_a_scene` and `holidays_inside_winter_keep_their_sounds_and_snow`):
    - `a_theme_has_its_own_scene_once_ready`: for every theme, `for_theme(t).is_some() == ready(scene_of(t))`.
    - `winter_days_snow_until_their_holiday_is_ready`: for each day from 2027-12-01 to 2028-01-06, `scene_for(day)` is the
      winning theme's scene if `ready`, else `Winter`.
    - `outside_winter_a_holiday_waits_for_its_slice`: for every theme outside winter, on its first day, `scene_for` is
      `None` exactly while its scene is not `ready` (so the test needs no edit when a slice ships).
  - `sim/holidays/mod.rs`:
    - `a_scene_change_keeps_piles_only_if_both_scenes_pile`: Winter→Christmas keeps; Christmas→NewYear throws.
    - `every_recipe_fits_the_budget`: `snow + bit_count <= 900 / 2`.
- [ ] **Step 2: write the failing app tests.**
  - Move `fixture`, `app`, `redraw`, `snow`, `snow_with`, `frames`, `pending`, `count`, `heights` and `paused` into
    `tests/effects_support/mod.rs` as `pub`, add `pub fn holiday(cx, name, scene: Scene, date) -> (…)`, which calls
    `hooks::force_scene` and then opens the fixture as `snow` does, and use them from `tests/effects.rs`.
  - In `tests/effects.rs`, under a forced Valentine's scene (its recipe has no snow; the stub draws nothing, and the
    probes see the bits):
    - `a_forced_holiday_has_its_bits_and_no_snow`: after 60 frames, `parts[1] == 34` and `parts[0] == 0`.
    - `a_dialog_paints_what_lies_on_it`: lying pieces on a dialog's ledge; `paint_order` shows `Pile { kind: Dialog,
      layer: >0 }` after that dialog's occluder and before a popover's mark.
    - `paused_decorations_stay_still_and_keep_their_timers`: `set_hidden(true)`, 40 frames, and the `decor` and `lying`
      probes are unchanged.
    - `reduce_motion_clears_a_holiday_at_once`: every part is 0 and no layer is left.
    - `the_layer_takes_no_pointer_events_with_bits`: the existing click test, with bits in the air.
    - `every_scene_has_a_vendored_icon`: `icon_of` for every scene resolves to an existing asset.
- [ ] **Step 3: run and see them fail.**
  - `cargo! test -p dilla-desktop --lib effects::` fails to compile (no `motion` module).
- [ ] **Step 4: implement**, in this order:
  - the pure modules;
  - the ten stubs, with their `RECIPE` data from §7 and `ref` THEMES (counts, sizes, colours as palette indices, motions,
    `slow`, `sway`);
  - `season.rs`;
  - the layer integration;
  - the pen and the glow;
  - the probes, `force_scene` and the icons.
  - The glow is a round quad with `BoxShadow { blur: metrics::css_blur(r), .. }`. The spike showed that stacked discs
    ring (Phase A plan, "Drawing spike").
- [ ] **Step 5: verify.**
  - `cargo! test -p dilla-desktop --lib effects::` passes.
  - `cargo! test -p dilla-desktop --features automation --test effects` passes, with every Phase A and B test unchanged.
  - `cargo! clippy -p dilla-desktop --features automation --tests -- -D warnings` passes.
  - `node --test scripts/gen-gpui-tokens.test.mjs` passes.
  - `git grep -n 'px([0-9]' -- clients/desktop/dilla-desktop/src/screens/effects` prints nothing.
- [ ] **Step 6: commit.** Message: "effects: Phase C groundwork (motions, lying pieces, one-by-one decorations, budget,
  holiday registry)". Push. CI is the gate.

---

### Task C1: Christmas (Santa hats, string of lights; 24–26 Dec)

**Model:** opus. **Parallel:** with C2.

**Files:**
- Fill: `sim/holidays/christmas.rs` and `christmas/tests.rs`, and `paint/christmas.rs`.
- Create: `tests/effects_christmas.rs`.
- Docs: under the docs protocol.

**Interfaces:**
- Consumes: C0's `Hats`, `Decors`, `Rules`, `Spot`, `World`, `Parts`, `Pen`, `glow`.
- Produces: `christmas::{READY = true, RECIPE, State}`. `RECIPE` is `{ snow: 140, piles: true, bits: &[], bit_count: 0 }`.

**What it removes from the winter fallback:** 24, 25 and 26 Dec draw `Scene::Christmas` (140 flakes, hats, lights)
instead of plain winter. The title-bar icon becomes `TreePine` on those days. 23 Dec and 27 Dec stay `Winter`.

**Values:**
- **Hats** (`ref SIT.santa` l.109, placement l.212 and l.261):
  - a hat on every `wears()` avatar, `s = w / 36`, about 22 px × `s` wide;
  - the anchor is `rim_point(-1.92 + tilt × 0.6, 0.86 R)`, with `tilt` in [-0.2, 0.2] per hat;
  - drawn rotated `-0.3 + tilt × 0.5 + sin(t × 0.02 + v) × 0.35 × wobble`;
  - red cap `#D8283A`, fold `#A81B2B`, white brim and pompom, a brim shadow `rgba(160,190,220,.35)`.
  - Rules: `{ chance: 0.45, delay: (60, 620), back: (2600, 6200), pop_in_ms: 320 }`. A hat comes back with a new tilt.
  - A brush knocks off the hat whose anchor satisfies `|dx| < 13` and `-24 < dy < 8` (`ref l.566`).
- **Lights** (`ref lights` l.440):
  - the wire is `#3A4450`, 1.2 px, from `x = wall`, in spans of 150 px to the right edge, at `y0 = ceiling`, each span a
    quadratic with its control at `y0 + 26` (the spec's 26 px sag);
  - five bulbs a span at `u = j / 6`, at `by = y0 + 52 u (1 − u)`;
  - colours cycle `BULBS` (red, amber, green, blue, pink);
  - a bulb is a dark cap 3.4 × 3 `#2A3038`, an 8 px teardrop and a highlight ellipse, with a glow of radius 20 and alpha
    `0.34 × tw`;
  - `ph = floor(t / 900) % 3`; a bulb is bright (`tw = 1`) when `(i + ph) % 3 == 0`, otherwise
    `tw = 0.42 + 0.12 sin(t × 0.004 + i)`; a dark bulb has `tw = 0.06`.
- **Swing:**
  - `swingV += (−swing × 0.02 − swingV × 0.035) k`, then `swing += swingV k`;
  - a window move adds `swingV −= dx × 0.004`, and a knock adds `swingV += push × 0.05 × part`;
  - the wire's middle moves `swing × 20` and the bulbs `swing × 8 u (1−u)` (`ref l.441-447`).
- **Bulbs:** rules `{ chance: 0.3, delay: (0, 600), back: (300, 1400) }`. A brush within 9 px puts a bulb out for
  900–2200 ms.

- [ ] **Step 1: failing pure tests** (`christmas/tests.rs`):
  - `christmas_is_24_to_26_december`: `scene_for` gives `Winter` on 2026-12-23, `Christmas` on 24, 25 and 26, and
    `Winter` on 27.
  - `every_avatar_of_26_px_and_up_wears_a_hat`: spots of 30, 28 and 24 px give two hats, with `s` 30/36 and 28/36.
  - `one_knock_sends_hats_at_distinct_times_within_60_to_620_ms`, and `at_least_one_hat_stays`.
  - `a_hat_comes_back_after_2_6_to_6_2_s_with_a_new_tilt`.
  - `brushing_knocks_off_exactly_the_hat_under_the_pointer`.
  - `the_bright_bulbs_move_on_every_900_ms`: at t = 0 the bright ones are 0, 3, 6, …; at t = 900 they are 2, 5, 8, ….
  - `bulbs_hang_from_the_wall_to_the_right_edge`: `w = 1200`, `wall = 72` gives 8 spans and 40 bulbs; the first wire
    starts at x = 72 and y = ceiling.
  - `a_bulb_within_9_px_goes_dark_for_0_9_to_2_2_s`.
  - `a_shake_swings_the_wire_and_it_settles`: after a knock `|swing| > 0`, and after 5 s `|swing| < 0.01`.
- [ ] **Step 2: failing app tests** (`tests/effects_christmas.rs`):
  - `midnight_into_christmas_keeps_the_snow_and_adds_hats`: date 2026-12-23, fill a pile, set the date to 12-24, run one
    frame; `snow_total` is unchanged, and `decor` lists a hat per message avatar.
  - `midnight_after_christmas_takes_hats_and_lights_away`: 12-26 → 12-27; there are no hats and no bulbs, and the snow goes
    on.
  - `a_click_under_a_hat_and_a_bulb_presses`.
  - `shake_it_off_sends_some_hats_not_all`: after the command and 700 ms, some hats are Off and at least one is On.
  - `the_seasonal_button_shows_the_tree_on_christmas`.
- [ ] **Step 3: run them and see them fail:**
  - `cargo! test -p dilla-desktop --lib effects::sim::holidays::christmas`;
  - `cargo! test -p dilla-desktop --features automation --test effects_christmas`.
- [ ] **Step 4: implement** the state and the drawing, then `READY = true`.
- [ ] **Step 5: verify.** Step 3's commands pass.
- [ ] **Step 6: parity.**
  - Run `DILLA_SEASONAL_DATE=2026-12-24 cargo! run -p dilla-desktop` (debug).
  - Shoot the settled app next to `png/christmas.png`, and half a second into a shake next to `png/christmas-shaken.png`.
    Save to `.superpowers/seasonal-effects/shots/christmas*.png` (not committed).
  - Record a shake on dilla-mbp (⇧⌘5) or on Linux under X11 (`env -u WAYLAND_DISPLAY`), and a brush over a hat and a bulb.
  - CPU: none. Christmas is winter plus static drawing.
- [ ] **Step 7: docs.**
  - The bullet: "**Christmas** (24–26 December): Santa hats on avatars and a string of lights under the top bar. Shake
    the window and some hats fly off; they come back by themselves."
  - Add Christmas to the README "Holiday effects" row.
- [ ] **Step 8: commit.** Messages: "effects: Christmas hats and lights" and "docs: Christmas effects". Push.

---

### Task C2: New Year (confetti, streamers, fireworks; 31 Dec – 1 Jan)

**Model:** sonnet. **Parallel:** with C1.

**Files:**
- Fill: `sim/holidays/new_year.rs` and `new_year/tests.rs`, and `paint/new_year.rs`.
- Create: `tests/effects_new_year.rs`.
- Docs: under the docs protocol.

**Interfaces:**
- Produces: `new_year::{READY, RECIPE, State}`, plus these, which C10 reuses:
  - `pub fn confetti_kind(colors: u8) -> BitKind`: weight 8, size (2.6, 4.2), tumble, slow 0.75, settles, boxed;
  - `pub fn paint::new_year::confetti(pen, bit: &Bit, palette: &[(u32, u32)], flat: bool)`.
- `RECIPE`: `{ snow: 0, piles: false, bits: [confetti ×8 weight, streamer ×1 weight], bit_count: 54 }`.

**What it removes from the winter fallback:** 31 Dec and 1 Jan no longer snow. Confetti and fireworks take over, and the
piles from 30 Dec are thrown at midnight (C0's scene switch). The icon is `Sparkles`. The "Winter snow" docs paragraph and
the README row get "except on New Year's Eve and New Year's Day".

**Values:**
- Confetti colours: `#F2C14E`/`#FFE9A8`, `#C9CED6`/`#FFFFFF`, `#5AA8E6`/`#B8DCF7`, `#E8B93A`/`#FFF1C2`. A rectangle is
  `2r × 1.1r`, scaled in y by `|cos spin| × 0.9 + 0.1`; the back colour shows while `cos spin < 0` (`ref l.37`).
- **Streamer** (`ref l.38`), weight 1:
  - size (3.2, 4.4), tumble, slow 0.6, does not settle, not boxed;
  - 17 points `x = sin(j × 0.75 + t × 0.004 + phase) × r`, `y = (j − 8) × 2.6` (42 px);
  - stroke 1.7 px in colour 0, plus a 0.7 px highlight offset −0.4 in colour 1.
- **Fireworks** (`ref l.316, l.337`):
  - The first rocket comes after 500 ms, then one every 900–2400 ms.
  - A rocket starts at `x` in [0.14 w, 0.86 w] and `y = h + 4`, with `vx` ±0.5, `vy = −[7.5, 9.5]`, gravity 0.11, a life
    of 620–820 ms and a trail.
  - It ends in a burst: a 260 ms flash of r 46, then 64 sparks at angle `i/n × τ ± 0.05`, speed
    `(i odd ? 1 : 0.62) × [3.4, 4.2]`, g 0.03, drag 0.955, life 900–1300 ms, every fifth one in the light colour.
  - A **willow** comes with chance 1/3 (spec, not ref's 0.35): 46 sparks, speed × 0.8, g 0.06, drag 0.972, life × 1.4.
  - Colours: one of the five pairs in `ref l.338`. No sound.
  - A burst at a low budget sends as many sparks as `room` allows, the flash first.
- Shake and brush: `Lying::knock` / `brush` throw the confetti back up.

- [ ] **Step 1: failing pure tests:**
  - `new_year_is_31_december_and_1_january`: 12-30 `Winter`; 12-31 and 01-01 `NewYear`; 01-02 `Winter`.
  - `one_in_nine_is_a_streamer`: of 9000 seeded spawns, a share within [0.10, 0.122].
  - `streamers_never_land`.
  - `confetti_shows_its_lighter_back_when_flipped`.
  - `a_rocket_every_0_9_to_2_4_s_from_14_to_86_percent`.
  - `a_burst_is_a_flash_and_64_sparks_in_two_rings`: the two speed groups' ratio is 0.62.
  - `one_burst_in_three_is_a_willow`: 3000 seeds give a share within [0.30, 0.37].
  - `a_burst_never_exceeds_the_budget`: with room 20, at most 20 sparks.
  - `a_shake_throws_lying_confetti_back_up`.
- [ ] **Step 2: failing app tests:**
  - `midnight_into_new_year_throws_every_pile`: 12-30 with a pile, then 12-31; `snow_total` falls to 0 within 8 s, no flake
    is spawned, and confetti is in the air.
  - `fireworks_draw_nothing_in_the_top_bar`.
  - `the_seasonal_button_shows_sparkles`.
- [ ] **Step 3: run and see them fail** (`--lib effects::sim::holidays::new_year`; `--test effects_new_year`).
- [ ] **Step 4: implement**, then `READY = true`.
- [ ] **Step 5: verify** with Step 3's commands.
- [ ] **Step 6: parity**, as C1, with `DILLA_SEASONAL_DATE=2026-12-31`, against `png/new-year.png` and `-shaken.png`.
  - **CPU** (heavier than winter): 60 s on a quiet channel with the scene on and with it off, `top -b -d 1 -n 60 -p <pid>`
    on Linux, and report the mean. Only if Jonas wants it (For Jonas 8).
- [ ] **Step 7: docs.**
  - The bullet: "**New Year** (31 December – 1 January): confetti and silent fireworks instead of snow."
  - Edit the winter paragraph and the README row as above.
- [ ] **Step 8: commit.** Messages: "effects: New Year confetti and fireworks" and "docs: New Year effects".

---

### Task C3: Valentine's Day (rose petals, hearts; 14 Feb)

**Model:** sonnet. **Parallel:** with C4.

**Files:**
- Fill: `sim/holidays/valentines.rs` and its tests, and `paint/valentines.rs`.
- Create: `tests/effects_valentines.rs`.
- Modify (only this slice): `clients/desktop/strings/effects.ts` (`effects.row.hint`), `strings.flow22.test.ts`, the
  flow 22 doc's `## Copy`, and the generated `strings.rs` (For Jonas 10).

**What it removes from the winter fallback:** nothing (14 Feb is outside winter). The day newly gets an effect:
- the title-bar button (`Heart`);
- "Shake it off";
- the shared toast reads "Valentine's Day sounds and effects are on today." where it read "…sounds are on today.";
- the switch's run already covers the day (`has_theme`).

**Values:**
- **Petals** (`SHAPES.rose`, `ref l.51`): weight 5, size 4.6–6.8, flutter, slow 0.55, sway 1, settle, boxed. Colours
  `#C2304F`/`#E8607C`, `#D94A6A`/`#F28CA3`, `#A32043`/`#D4486A`, `#F08AA2`/`#FBC4D0`; highlight at 55 %.
- **Hearts** (`ref l.46`): weight 1, size 4.2–6.4, rise, slow 0.5, no settle, not boxed. Colours `#FF6E8E`/`#FFC2D0` and
  `#FF8FA8`/`#FFD9E1`; the glow is `glow(r × 1.2, colour 0, 0.5)` under the heart (blur 8).
- A pointer within `r + 7` of a heart pops it: seven sparks at `j / 7 × τ`, speed 1.6, drag 0.94, life 520 ms, r 1.5,
  glowing. Spawning another heart is a normal wrap.
- 34 pieces in all.

- [ ] **Step 1: failing pure tests:**
  - `valentines_is_14_february` (13th `None`, 14th `Valentines`, 15th `None`).
  - `petals_are_five_in_six`.
  - `hearts_rise_and_never_land`.
  - `touching_a_heart_pops_it_into_seven_sparks`.
  - `a_heart_just_out_of_reach_stays` (at `r + 7.1`).
  - `petals_land_and_a_shake_swirls_them_off`.
- [ ] **Step 2: failing app tests:**
  - `brushing_a_heart_pops_it_and_the_button_under_it_still_hovers`.
  - `the_effects_row_hint_names_holidays` (the C3 string).
  - Strings: `node --test clients/desktop/strings/strings.flow22.test.ts` asserts the new hint.
- [ ] **Step 3–5:** run them and see them fail; implement and set `READY`; run
  `node scripts/gen-gpui-strings.mjs --check` and `npm run check:copy`; run the tests again and see them pass.
- [ ] **Step 6: parity** with `DILLA_SEASONAL_DATE=2027-02-14` against `png/valentines*.png`. CPU: none.
- [ ] **Step 7: docs.**
  - The bullet: "**Valentine's Day** (14 February): rose petals fall and settle; hearts rise, and pop when the pointer
    touches them."
  - The README row gets the holiday.
- [ ] **Step 8: commit.** "effects: Valentine's petals and hearts"; "docs: Valentine's effects".

---

### Task C4: April Fools' Day (winter, upside down; 1 Apr)

**Model:** opus. **Parallel:** with C3.

**Files:**
- Fill: `sim/holidays/april_fools.rs` and its tests, and `paint/april_fools.rs` (no decorations: the stub's paint stays
  empty).
- Modify (only this slice):
  - `sim/field.rs`: a `Dir::{Down, Up}` on `Field`. Up spawns at the bottom, rises, gives loose gravity −0.14, and makes
    the top bar's bottom edge an exit for loose pieces;
  - `sim/pile.rs`: `LedgeGeom.bottom: f32` and `room_below: f32`; with `Dir::Up`, piles hang under `bottom` and the
    outline is mirrored;
  - their `tests.rs` files;
  - `layer.rs::geom`, which fills `bottom` and `room_below`, and `layer.rs::paint_pile`, which mirrors the gradient.
- Create: `tests/effects_april_fools.rs`.

**What it removes from the winter fallback:** nothing (outside winter). 1 April gets the button (`Snowflake`), the command
and the effects half of the toast. On 1 Apr 2029 the scene is April Fools', between Easter's days.

**Values:**
- `RECIPE`: `{ snow: 130, piles: true, up: true, .. }`. The layer passes `recipe.up` to `Field` and `Piles` as `Dir::Up`
  (C0 added the field; every other recipe has `up: false`).
- Everything else is winter's: the spread (0.1, 0.2, 0.34, 0.2, 0.1), the 10 px / 42 % taper, the gradient (mirrored: the
  white is at the hanging tip).
- The box rule is mirrored:
  - a flake that rises into a box's bottom (or its corner band, 5 px) settles;
  - one that hits a side lower than that breaks into fragments that drift up;
  - loose pieces end on bottom contact.
- `room_below`: For Jonas 7, recommended (a): the free space down to the ledge's clip bottom, capped by the kind's
  `max`.

- [ ] **Step 1: failing pure tests:**
  - `april_fools_is_1_april_even_inside_easter` (2027-04-01 and 2029-04-01 `AprilFools`; on 2029-03-31 `scene_for` is Easter's scene if it is `ready`, else `None`).
  - `the_snow_rises_from_the_bottom`.
  - `a_rising_flake_settles_under_a_bottom_edge_over_five_columns`.
  - `the_hanging_pile_respects_the_tapered_maximum`.
  - `knocked_snow_falls_upward_and_leaves_at_the_top`.
  - `a_rising_flake_that_hits_a_side_breaks`.
  - `a_hanging_pile_never_exceeds_its_room_below`.
- [ ] **Step 2: failing app tests:**
  - `a_hanging_pile_is_painted_under_the_composer`.
  - `nothing_hangs_into_the_rail_or_out_of_the_top_bar`.
- [ ] **Step 3: run** `cargo! test -p dilla-desktop --lib effects::sim` (all of `sim`, because winter's files change) and
  `--test effects_april_fools --test effects`. Expected: FAIL.
- [ ] **Step 4: implement.** `Dir::Down` must be bit for bit today's code path: every existing `field` and `pile` test
  passes unchanged.
- [ ] **Step 5: verify** with Step 3's commands. The whole `--test effects` suite passes, so winter is untouched.
- [ ] **Step 6: parity** with `DILLA_SEASONAL_DATE=2027-04-01` against `png/april-fools*.png`. CPU: none (winter's cost).
- [ ] **Step 7: docs.**
  - The bullet: "**April Fools' Day** (1 April): it snows upwards, and the snow gathers under things."
  - The README row gets the holiday.
- [ ] **Step 8: commit.** "effects: April Fools' snow rises"; "docs: April Fools' effects".

---

### Task C5: Easter (feathers, painted eggs; Good Friday – Easter Monday)

**Model:** sonnet. **Parallel:** with C6.

**Files:**
- Fill: `sim/holidays/easter.rs` and its tests, and `paint/easter.rs`.
- Create: `tests/effects_easter.rs`.
- Docs: under the docs protocol.

**What it removes from the winter fallback:** nothing. Easter's four days newly get an effect, the button (`Egg`) and
the effects half of the toast.

**Values:**
- **Feathers** (`ref l.71`): 16, size 5.5–8, flutter, slow 0.34, sway 1.7, settle, boxed. Colours `#FFE27A`/`#FFF6C9`,
  `#FFF1B0`/`#FFFFFF`, `#F7F3E6`/`#FFFFFF`, `#FFD16A`/`#FFEDB5`. A quill `rgba(255,255,255,.85)`, barbs
  `rgba(120,90,20,.35)`.
- **Eggs** (`SIT.egg`, `ref l.86`; placement l.216):
  - `6 + rng(0..4)` per window, each placed by `place_on_wide(min_gap 28, margin 18)`; an egg that finds no place tries
    again after 700 ms;
  - each egg picks its own colour (`EGGS`, five pairs), pattern (zigzag, dots, three stripes), scale (1.15–1.65 of
    10 × 14) and tilt (±14°, 0.244 rad);
  - shadow, shading and highlight as in `ref`. The pattern is clipped to the egg: draw the pattern paths intersected by
    hand (the spike's `egg-sheet.png` shows them drawn as paths).
- Shake:
  - every egg wobbles;
  - rules `{ chance: 0.45, delay: (60, 620), back: (2600, 6200), pop_in_ms: 320 }`;
  - an egg that goes is a tumbling `Body`;
  - its `Back` re-places it with a new colour, pattern, size and tilt.
- Brush: the one egg with `|dx| < 13` and `-24 < dy < 8`.

- [ ] **Step 1: failing pure tests** (spec §11, random):
  - `easter_is_good_friday_to_easter_monday`: 2027-03-25 `None`, 26–29 `Easter`, 30 `None`; 2029-03-30 to 04-02
    `Easter` except 04-01.
  - `six_to_nine_eggs_per_window`.
  - `two_seeds_give_different_egg_sets`: place, colour and pattern differ.
  - `a_returning_egg_differs_from_the_one_that_left`: place, and at least one of colour, pattern, size or tilt.
  - `no_two_eggs_on_a_ledge_within_28_px`: 200 seeds, after 20 shakes.
  - `eggs_sit_only_on_wide_ledges`.
  - `one_knock_rolls_eggs_off_at_distinct_times_and_some_stay`.
  - `brushing_rolls_off_exactly_one_egg`.
  - `with_no_wide_ledge_an_egg_tries_again_after_700_ms`.
  - `feathers_land`.
- [ ] **Step 2: failing app tests:**
  - `an_egg_on_a_dialog_is_over_the_dialog` (Review Focus 3): open a dialog, force an egg's place on it; the paint order
    puts the egg's spot after the dialog's occluder; closing the dialog makes it a body.
- [ ] **Steps 3–5:** run and see them fail, implement and set `READY`, run and see them pass
  (`--lib effects::sim::holidays::easter`, `--test effects_easter`).
- [ ] **Step 6: parity** with `DILLA_SEASONAL_DATE=2027-03-28` against `png/easter*.png`. CPU: none.
- [ ] **Step 7: docs.**
  - The bullet: "**Easter** (Good Friday to Easter Monday): feathers drift down and painted eggs sit on the message box
    and cards; shake them off and new ones turn up elsewhere."
- [ ] **Step 8: commit.** "effects: Easter feathers and eggs"; "docs: Easter effects".

---

### Task C6: Walpurgis Night (bonfire, embers; 30 Apr)

**Model:** sonnet. **Parallel:** with C5.

**Files:**
- Fill: `sim/holidays/walpurgis.rs` and its tests, and `paint/walpurgis.rs`.
- Create: `tests/effects_walpurgis.rs`.

**What it removes from the winter fallback:** nothing. 30 April newly gets an effect and the `Flame` button.

**Values:**
- **Fire place:** centred on the `VoicePanel` spot, standing on its top. With no voice panel (not in a call), it is
  centred on the `Composer`, and with neither there is no fire (For Jonas 5, recommended (a)).
- **Bonfire** (`ref fire` l.489, spike `bonfire-core.png`):
  - everything is drawn scaled by `Z = 1.7` about the fire's foot;
  - two crossed logs `#5A3A22`, 4.5 px, with a highlight `#7A5230` (58 px wide after `Z`);
  - five tongues, drawn three times: `rgba(255,84,40,.6)` at 100 %, `rgba(255,150,50,.72)` at 74 % and
    `rgba(255,232,150,.9)` at 44 %. The middle one is 30 × `Z` (about 50 px) high. Draw them back to front with plain
    alpha (§4);
  - each tongue's height and lean on its own sine;
  - plus the spike's pale core tongue on top;
  - big = `1 + flare × 0.7`, where `flare` is at most 1.6, so at most about 2.1 × (spec §7).
- **Glow:** `glow(x, y − 10, 300, #FFAA3C, 0.2 + 0.05 sin(t × 0.006) + 0.03 sin(t × 0.017) + flare × 0.25)`.
- **Embers** (`ref l.80`):
  - 46, r 0.9–2, rise, slow 1.5, not boxed;
  - 70 % start at the fire (`x ± 16`, `y − 8`), through `Extra::source`, and the rest at the bottom;
  - a tail of `r` width, 2.5 × the velocity, at 50 %;
  - alpha falls linearly to 0 between 24 % and 12 % of the height from the top, and the ember is re-spawned at 12 %.
- **Shake:** `flare = min(1.6, flare + part)`, decaying ×`0.975^k`. 30 sparks at the fire: x ±14, y −6…−26,
  `vx = push × [0.2, 1] ± 1.4`, `vy = −[2, 6]`, g 0.02, drag 0.975, life 600–1500 ms, trail.

- [ ] **Step 1: failing pure tests:**
  - `walpurgis_is_30_april`.
  - `the_fire_stands_centred_on_the_voice_panel`.
  - `without_a_voice_panel_the_fire_is_on_the_composer`.
  - `with_neither_there_is_no_fire_and_embers_rise_from_the_bottom`.
  - `seventy_percent_of_embers_start_at_the_fire`.
  - `embers_are_gone_by_12_percent_from_the_top`.
  - `a_shake_flares_the_fire_to_at_most_2_1_and_it_decays`: after 1000 ms, `flare ≤ 0.25 ×` its peak.
  - `a_shake_sends_30_sparks_within_the_budget`.
- [ ] **Step 2: failing app test:** `the_fire_follows_the_voice_panel_into_a_call`.
- [ ] **Steps 3–5:** as C5 (`walpurgis`).
- [ ] **Step 6: parity** with `DILLA_SEASONAL_DATE=2027-04-30`, in a call and out of one, against `png/valborg*.png`
  and the spike's `compare-valborg.png`. Show Jonas the white-hot centre the missing additive blending costs.
  - **CPU**, as C2 (the 300 px glow is the heaviest quad), if Jonas wants it.
- [ ] **Step 7: docs.**
  - The bullet: "**Walpurgis Night** (30 April): a bonfire on the call panel (or the message box) and embers rising from
    it. Shake the window and it flares."
- [ ] **Step 8: commit.** "effects: Walpurgis Night bonfire and embers"; "docs: Walpurgis Night effects".

---

### Task C7: Midsummer (petals, birch leaves, flower crowns, growing flowers)

**Model:** sonnet. **Parallel:** with C8.

**Files:**
- Fill: `sim/holidays/midsummer.rs` and its tests, and `paint/midsummer.rs`.
- Create: `tests/effects_midsummer.rs`.

**What it removes from the winter fallback:** nothing. Midsummer Eve and the day after newly get an effect and the
`Flower` button.

**Values:**
- **Petals** (`ref l.55`): weight 3 of 5, size 2.6–3.8, five colours, flutter, slow 0.5, sway 0.9, settle.
- **Birch leaves** (`ref l.56`): weight 2, size 3.8–5.2, three greens with veins, flutter, slow 0.6, sway 1.2, settle.
  30 in all.
- **Crown** (`ref crown` l.364, `blooms` l.245):
  - leaf dabs: `2n + 1` from −2.75 rad over 2.36 rad, r `3 s`, `#4FA35A`/`#7CCB7A`;
  - `n` flowers (`n = 9` at `w >= 30`, 7 below), at `−2.62 + i/(n−1) × 2.1 ± 0.07`, `d` in [0.3, 1.9], r `[2.2, 3.1] × s`.
- **Growing flowers** on wide spots: `floor(w / 15)` of them, at `10 + (j + [0.1, 0.9]) × (w − 20)/n`, on a stem 4.5–11.5 px
  tall with a lean of ±1.4 and a sway of `sin(t × 0.0015 + ph) × 0.6`; 40 % have a leaf.
- **Kinds** (`ref flower` l.137): daisy, cornflower, clover, buttercup, r 2.2–3.3. A flower grows `g` 0→1 over its
  `rate` of 2.8–7 s.
- **Shedding:**
  - four petals of its colour fly off as loose bits; the head is gone and the stem shows a green bud; it regrows as a
    newly picked kind with a new rate;
  - a full flower is one with `g >= 0.6`;
  - rules `{ chance: 0.42, delay: (0, 620), back: (2800, 7000) }` (regrowth is the `back`);
  - brush: the one flower with `|dx| < 6` and `|dy| < 12`.
- Crowned avatars refuse lying pieces. A crown and its flowers follow their avatar (For Jonas 6).

- [ ] **Step 1: failing pure tests** (§11, one by one):
  - `midsummer_is_the_eve_and_the_day_after`: 2027-06-25/26 and 2028-06-23/24.
  - `one_knock_sheds_flowers_at_distinct_times_within_620_ms`.
  - `at_least_one_flower_stays`.
  - `touching_one_flower_sheds_exactly_one`.
  - `each_flower_regrows_at_its_own_time_as_a_new_kind`: it regrows within 2.8–7 s, and its kind is redrawn.
  - `a_wide_ledge_grows_one_flower_per_15_px`.
  - `nine_crown_flowers_at_30_px_seven_at_28`.
  - `a_crowned_avatar_takes_no_lying_piece`.
- [ ] **Step 2: failing app test:** `a_dialog_grows_flowers_over_its_box`.
- [ ] **Steps 3–5:** as C5 (`midsummer`).
- [ ] **Step 6: parity** with `DILLA_SEASONAL_DATE=2027-06-25` against `png/midsommar*.png`. CPU: none.
- [ ] **Step 7: docs.**
  - The bullet: "**Midsummer** (Midsummer Eve and the day after): petals and birch leaves, flower crowns on avatars and
    flowers growing on the message box; knock one and it grows back as another kind."
- [ ] **Step 8: commit.** "effects: Midsummer flowers and crowns"; "docs: Midsummer effects".

---

### Task C8: Halloween (maple leaves, jack-o'-lanterns, cobwebs, spider; 31 Oct)

**Model:** sonnet. **Parallel:** with C7.

**Files:**
- Fill: `sim/holidays/halloween.rs` and its tests, and `paint/halloween.rs`.
- Create: `tests/effects_halloween.rs`.

**What it removes from the winter fallback:** nothing. 31 October newly gets an effect and the `Ghost` button.

**Values:**
- **Maple leaves** (`ref l.62`): 26, size 5–7.5, five colours with dark veins, flutter, slow 0.62, sway 1.5, settle.
- **Pumpkins** (`SIT.pumpkin` l.98):
  - 3 or 4, placed by `place_on_wide(28, 18)`; scale 1.15–1.75 of 18 × 14, tilt ±0.07, one of three faces;
  - five ribs `#C9601A`/`#E07A22`/`#F28F2E`, a stem `#5E7A32`, and a mouth;
  - the carving is `rgba(255,214,110, 0.75 + 0.25 fl)`, with
    `fl = 0.72 + 0.28 sin(t × 0.011 + 2v) sin(t × 0.023 + v)`;
  - a halo of `glow(26 s, #FFAA3C, 0.3 fl)`.
  - Rules `{ 0.45, (60, 620), (2600, 6200), 320 }`. A pumpkin comes back elsewhere with a new face and size.
- **Webs** (`ref webs` l.457):
  - in the corners at `(wall, ceiling)` and `(w, ceiling)`, with R `92 × 0.8` (73.6) and `92 × 1.15` (105.8);
  - seven spokes over a quarter circle, five rings of sagging threads;
  - spoke lengths `R × (0.78 + ws[i] × 0.42)` with `ws`, 20 numbers drawn **once per session** (kept across shakes);
  - growth `web += dt / 9000`, at most 1.
- **Spider** (`ref l.472`):
  - light grey, 13 px, at `x = u w` with `u` in [0.42, 0.9], on a thread from the ceiling;
  - length `(78 + 14 sin(t × 0.0009)) × len × web`, so 64–92 px;
  - `len` eases to 1 (`0.02 k`) and pulls up while hidden (`0.2 k`).
- **Shake:**
  - pumpkins per their rules;
  - `web −= part × 1.3` (then it regrows);
  - the spider hides for 1800 ms and comes back at a new `u`.
- **Brush:**
  - the one pumpkin under the pointer;
  - within 16 px of the spider, it hides for 2600 ms.

- [ ] **Step 1: failing pure tests:**
  - `halloween_is_31_october`.
  - `three_or_four_pumpkins_on_wide_ledges`.
  - `a_returning_pumpkin_is_elsewhere_with_a_new_face_or_size`.
  - `the_webs_grow_over_9_s`: 0.5 at 4.5 s, 1 at 9 s.
  - `spoke_lengths_last_the_session`: equal after a shake and regrowth.
  - `the_spider_hangs_64_to_92_px_between_42_and_90_percent`.
  - `brushing_near_the_spider_sends_it_up_for_2_6_s`.
  - `a_shake_sweeps_the_webs_and_moves_the_spider`.
- [ ] **Step 2: failing app tests:**
  - `a_click_under_a_pumpkin_presses_the_composer` (Review Focus 2).
  - `webs_start_at_the_rail_not_in_it`.
- [ ] **Steps 3–5:** as C5 (`halloween`).
- [ ] **Step 6: parity** with `DILLA_SEASONAL_DATE=2027-10-31` against `png/halloween*.png`. CPU: none.
- [ ] **Step 7: docs.**
  - The bullet: "**Halloween** (31 October): autumn leaves, glowing jack-o'-lanterns, cobwebs in the corners and a
    spider that ducks away from the pointer."
- [ ] **Step 8: commit.** "effects: Halloween leaves, pumpkins, webs and spider"; "docs: Halloween effects".

---

### Task C9: Lucia (crowns with candles, Advent arch; 13 Dec)

**Model:** sonnet. **Parallel:** with C10.

**Files:**
- Fill: `sim/holidays/lucia.rs` and its tests, and `paint/lucia.rs`.
- Create: `tests/effects_lucia.rs`.

**What it removes from the winter fallback:** 13 December draws `Scene::Lucia` (80 flakes, crowns and the arch) instead of
plain winter (130). The icon is `Crown`. 12 and 14 Dec stay `Winter`.

**Values:**
- `RECIPE`: `{ snow: 80, piles: true }`.
- **Crown** (`ref crown` l.364, `candles` l.234):
  - 13 leaf dabs from −2.6 over 2.06 rad, r `3.2 s`, `#2F7D4A`/`#3F9A5E`;
  - berries `#D8283A`, r `1.1 s`, at −2.35, −1.57 and −0.8;
  - candles at `w >= 30`: `[-2.3, -1.94, -1.57, -1.2, -0.84]`; below 30: `[-2.1, -1.57, -1.04]`;
  - candle height `(7.5 − |a + 1.57| × 1.6) × s`, at `rim_point(a, 0.6)`.
- **Candle** (`ref candle`, `flame` l.126):
  - a 2.5 px stick `#F6F2E4` with a darker right side of 0.9 px, and a wick of 0.6 × 1.4;
  - a 4.2 px flame `#FF9A3D` with a core `#FFF3C4`;
  - flicker `1 + 0.16 sin(t × 0.021 + 2.1 seed) + 0.08 sin(t × 0.047 + seed)`, lean `0.5 sin(t × 0.013 + 1.7 seed)`;
  - halo `glow(h × 4.2, #FFAA46, 0.2)`.
- **Arch** (`ref arch` l.482, `archCandles` l.238):
  - on the `Composer` spot, at `x = right − 86`; with no composer, no arch;
  - a 58 px wooden base and a 15 px triangular arch;
  - seven candles at `x + i × 7.6` (i = −3…3), `y = top − 15 + |i| × 4 + 0.5`, h 6.
- **Out** (`ref snuff` l.240):
  - four puffs `#5C636E`, r 1–1.9, `vy = −[0.3, 0.8]`, life 600–1300 ms, as `Fx`;
  - out for 1800–6000 ms, then it relights.
  - Rules `{ chance: 0.4, delay: (0, 620), back: (1800, 6000), pop_in_ms: 0 }`.
  - Brush: the one candle with `|dx| < 4.5` and `cy − h − 12 < y < cy + 4`.
- Crowned avatars refuse lying pieces (there are none: snow piles still form, as in `ref`).

- [ ] **Step 1: failing pure tests** (§11, one by one):
  - `lucia_is_13_december`: 12 Dec `Winter`, 13 Dec `Lucia`, 14 Dec `Winter`.
  - `after_one_knock_of_0_6_candles_go_out_at_distinct_times_within_620_ms`.
  - `at_least_one_candle_stays_lit`.
  - `touching_one_candle_puts_out_exactly_one`.
  - `each_candle_relights_at_its_own_time`, within 1.8–6 s.
  - `five_candles_at_30_px_three_at_28`.
  - `the_arch_stands_86_px_from_the_composers_right_end`.
  - `no_composer_no_arch`.
  - `a_candle_going_out_leaves_four_puffs`.
- [ ] **Step 2: failing app test:** `midnight_into_lucia_keeps_the_piles_and_lights_the_crowns` (12-12 → 12-13).
- [ ] **Steps 3–5:** as C5 (`lucia`).
- [ ] **Step 6: parity** with `DILLA_SEASONAL_DATE=2027-12-13` against `png/lucia*.png` and the spike's
  `compare-lucia.png` and `crown-36.png` (at 30 px). CPU: none.
- [ ] **Step 7: docs.**
  - The bullet: "**Lucia** (13 December): lighter snow, candle crowns on avatars and an Advent candle arch on the message
    box; each candle goes out on its own and relights."
- [ ] **Step 8: commit.** "effects: Lucia crowns and Advent arch"; "docs: Lucia effects".

---

### Task C10: Dilla's birthday (confetti, balloons, party hats; 23 Sep)

**Model:** sonnet. **Parallel:** with C9. It needs C1 and C2 merged: it reuses `paint::new_year::confetti` and
`new_year::confetti_kind`, and draws on C0's `Hats` the way C1 does.

**Files:**
- Fill: `sim/holidays/birthday.rs` and its tests, and `paint/birthday.rs`.
- Create: `tests/effects_birthday.rs`.

**What it removes from the winter fallback:** nothing. 23 September newly gets an effect and the `Cake` button.

**Values:**
- **Confetti:** `confetti_kind(5)`, 44 pieces, in `#5AA8E6`/`#B8DCF7`, `#58D06E`/`#B5F0BF`, `#F2C14E`/`#FFE9A8`,
  `#FF6E8E`/`#FFC2D0` and `#B58CFF`/`#E0D0FF`.
- **Balloons** (`stepBalloons` l.342, `drawBalloons` l.504):
  - at most 10; one every 700–1500 ms from `y = h + 30`, at x in [wall + 26, w − 30];
  - r 11–14.5, a colour from `BALLOONS`, with a knot, a shaded side, a highlight and a 36 px wavy string;
  - motion: `vy += (−1.5 − vy) × 0.03 k`; `vx ×= 0.95^k`; `x += (vx + sin(t × 0.0011 + ph) × 0.12) k`;
  - two passes push apart pairs closer than `(ra + rb) × 0.86` (with dy × 0.85);
  - each is held at `y >= ceiling + 1.12 r` (a rising one bounces with `vy × −0.2`) and at x in [wall + r, w − r].
  - Over the channel header, as accepted in §13.1.
  - A window move gives `vx −= dx × 0.12`.
- **Party hats** (`SIT.party` l.117): a striped cone 17 px × `s`, a pompom `#FFE27A`, a white brim, a tilt, and a
  colourway from `BALLOONS`. On `Hats` with rules `{ 0.45, (60, 620), (2600, 6200), 320 }`; a hat comes back in a new
  colourway.
- **Shake:** each balloon gets `vx += push × [0.6, 1.6]` and `vy += [2, 5] × part`, and pops with chance `part × 0.2`
  after 0–500 ms (its own delay, through `Decors`).
- **Brush:** a balloon within `r + 5` pops into 16 confetti pieces (loose, `v` 1.5–4, 60 % in its colour) with a 160 ms
  flash of `1.5 r`. The next one rises no sooner than 900 ms later.

- [ ] **Step 1: failing pure tests:**
  - `the_birthday_is_23_september`.
  - `at_most_10_balloons_one_every_0_7_to_1_5_s`.
  - `balloons_gather_under_the_top_bar_and_keep_apart`: after 30 s every balloon has `y >= ceiling + 1.12 r`, and no pair
    is closer than `0.86 × (ra + rb) − 0.5`.
  - `touching_a_balloon_pops_it_into_16_confetti`.
  - `a_shake_pops_some_balloons_one_by_one`.
  - `party_hats_come_back_in_a_new_colourway`.
- [ ] **Step 2: failing app tests:**
  - `a_click_under_a_balloon_presses_the_header` (Review Focus 2).
  - `balloons_never_enter_the_top_bar_or_the_rail`.
- [ ] **Steps 3–5:** as C5 (`birthday`).
- [ ] **Step 6: parity** with `DILLA_SEASONAL_DATE=2027-09-23` against `png/birthday*.png`. CPU: none.
- [ ] **Step 7: docs.**
  - The bullet: "**Dilla's birthday** (23 September): confetti, party hats and balloons that gather under the top bar;
    touch one and it pops."
- [ ] **Step 8: commit.** "effects: Dilla's birthday balloons and hats"; "docs: birthday effects".

---

## Spec coverage

| Spec | Task |
|---|---|
| §2 calendar; each holiday's days | C0 (`season.rs`, data-driven), each slice's date test |
| §4 drawing with GPUI: glows, layered fire, two-tone shapes | C0 (`Pen`, `glow`), C6, every slice's paint |
| §5 wide ledges, avatars ≥ 26 px, sitting above the edge, moved ledges drop | C0 (`Spot`, `Lying::sync`), For Jonas 3 and 6 |
| §6 depth, fall speed, four motions, landing 70 %, insets, capacity, flattened, loose | C0 |
| §7 the ten holidays | C1–C10 |
| §8 knock share and push, brush 26/22/16 px and 80 %, command, nothing in unison | C0 (`Decors`), each slice's knock and brush |
| §9 Reduce motion, pauses, 900 budget, halving, CPU | C0 (Review Focus 4 and 5); C2 and C6 CPU (For Jonas 8) |
| §11 motion steps, landing, capacity, loose never lands, ledge drops | C0 |
| §11 Lucia and Midsummer one by one; Easter random | C9, C7, C5 |
| §13.1 balloons over the header; §13.6/12 real shapes, s = 30/36; §13.7 icon per holiday | C10; Global Constraints; C0 (For Jonas 1) |

## Self-review notes

- The type names used across tasks are checked against C0's Interfaces: `Spot`, `Role`, `Decors`, `Rules`, `Event`,
  `Hats`, `WornHat`, `Bodies`, `Fx`, `Spark`, `Bits`, `BitKind`, `Lying`, `Recipe`, `Extra`, `World`, `Parts`, `Pen`,
  `glow`, `place_on_wide`, `force_scene`, `confetti_kind`.
- Shared files after C0:
  - only C4 touches `field.rs`, `pile.rs` and `layer.rs::paint_pile`;
  - only C3 touches strings;
  - both lanes touch the user docs and README, under the docs protocol.
- The plan does not restate `ref` drawing code. Each value the spec fixes is copied, and the rest point at `ref` lines.

---

## For Jonas

Each item is open, has options and a recommendation, and the plan proceeds with the recommendation unless you say
otherwise.

1. **The title-bar icon per holiday** (§13.7).
   - Recommended: Christmas `tree-pine`, New Year `sparkles`, Valentine's `heart`, April Fools' `snowflake`, Easter
     `egg`, Walpurgis `flame`, Midsummer `flower`, Halloween `ghost`, Lucia `crown`, birthday `cake` (five new Lucide icons,
     the rest already vendored).
   - Alternative: `snowflake` for every holiday inside winter.
2. **Christmas is in two days.**
   - (a) If C0 and C1 are green on 23 Dec, release a desktop alpha with them so hats and lights show 24–26 Dec, and do the
     same for C2 by 30 Dec.
   - (b) Merge, but release on the normal schedule (Christmas and New Year 2026 keep plain snow).
   - Recommended: (a), only with your go.
3. **Hats and crowns are taller than the room above an avatar.**
   - Avatars report 6 px of room. A Santa hat at 30 px reaches about 10 px above the rim, and Lucia's tallest candle and
     flame about 13 px, so they overlap the row above's bottom padding.
   - (a) Draw them at the prototype's size (they may touch the last line of the message above).
   - (b) Scale each down to fit 6 px.
   - (c) Clip at the room.
   - Recommended: (a). It is what the PNGs show, and it is a few days a year.
4. **Do boxes stop leaves, petals and confetti, as they stop snow?**
   - (a) Yes for falling pieces: one that meets a box's side or bottom fades out in place in 300 ms. Rising hearts and
     embers, and fireworks, pass in front.
   - (b) No: everything but snow passes in front of boxes.
   - Recommended: (a). It is consistent with §1 "boxes are solid".
5. **The Walpurgis bonfire outside a call** (the voice panel exists only in a call).
   - (a) Stand it on the composer.
   - (b) No fire outside a call; embers rise from the bottom.
   - Recommended: (a).
6. **Scrolling and worn things.** §5 says everything on a ledge that moves falls. In the timeline every scroll moves every
   avatar and card.
   - (a) As written: hats, crowns, flowers, eggs and lying pieces all fall on each scroll, and come back on their timers.
   - (b) Worn and rooted things (hats, crowns, crown and ledge flowers) follow their ledge. Lying pieces, eggs and
     pumpkins fall as written.
   - Recommended: (b). Otherwise a scroll empties every avatar.
7. **April Fools' hanging piles.** Ledges report room above, not below.
   - (a) Hang up to the kind's maximum, limited by the ledge's clip bottom (a few px may overlap the next row for one
     day).
   - (b) Add a measured `room_below` per kind in `ledge.rs` (touches every opt-in component).
   - Recommended: (a).
8. **CPU measurement.** Phase B recorded "no CPU measurement work"; spec §9 asks for one, for the heaviest effect.
   - (a) Measure New Year and Walpurgis Night only, 60 s on Linux, on and off.
   - (b) Skip.
   - Recommended: (a). It takes minutes.
9. **Christmas lights over the channel header.** The wire sags 26 px below the top bar, over the header and the sidebar's
   top, as in the PNG.
   - (a) Accept, as you accepted the balloons (§13.1).
   - (b) Halve the sag.
   - Recommended: (a).
10. **The Seasonal effects row hint** is "Winter: 1 December – 6 January." (your Phase B answer). It stops being true
    when C3 ships the first holiday outside winter.
    - (a) The spec's "Snow in December, and something small on holidays." (without "Never covers what you read", since
      hats overlap a rim).
    - (b) Keep it.
    - Recommended: (a), changed in C3.
11. **Per-holiday toast lines.** The prototype has its own lines ("Christmas lights and hats are out until 26 Dec.").
    - (a) Keep the shipped shared toast ("Christmas sounds and effects are on until 26 Dec.").
    - (b) Add one line per holiday (ten new strings).
    - Recommended: (a). Spec §3 and Phase B already shipped it.

## Jonas answers (2026-12-22) — these override the recommendations above

- **2: (a).** Early alpha: C0 + C1 with the after-reset batch (PR #294) released by 23 Dec; C2 in a second alpha by 30 Dec.
  C3–C10 follow on the normal schedule.
- **3: (b) Scale to fit.** Every worn item (hat, crown, Lucia candles and flame, party hat, flower crown) is drawn at
  `min(s, room / natural_height)` so its top never rises more than the avatar's reported room (6 px) above the rim.
  Test in C0 `sim/spots.rs`: `a_worn_item_never_rises_above_the_room` (Santa hat on a 30 px avatar, room 6 → top at
  most 6 px above the rim; on a 36 px avatar with room 20 → drawn at `s = 1`, unscaled).
- **4: (a).** Falling pieces land on boxes; hearts, embers and fireworks pass in front.
- **6: (b).** Worn and rooted things follow their ledge; lying pieces, eggs and pumpkins fall.
- **1, 5, 7, 8, 9, 10, 11:** not asked; the recommendation stands as a controller ruling.
- **3, revised by Jonas after seeing the Christmas shot (2026-12-22): (a) design size.** Scaled to fit, the hats were
  unreadable red specks. Worn items are drawn at the design's size (`s = w / 36`), covering the top of the avatar and
  rising into the row above as the PNGs show. `a_worn_item_never_rises_above_the_room` is replaced by a test pinning
  design size.
