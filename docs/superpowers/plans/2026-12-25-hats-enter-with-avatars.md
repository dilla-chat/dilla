# Hats Enter With Their Avatars Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Santa hat, and anything else the seasonal effects draw on a component, fades in with the component it sits on instead of standing at full strength before it.

**Architecture:** GPUI already multiplies nested opacities and has the product at hand while an element prepaints; each ledge records it (`LedgeRect.opacity`), so no screen has to pass anything. The effects layer, which paints after the tree in the same frame, copies it to `Spot`, and hats, lying pieces and piles are painted at it. The rise needs nothing: it is a layout offset (`top`), so a ledge's bounds already carry it.

**Branch:** `fix/hats-enter-with-avatars`, off `fix/winter-followups` at `1c65d1ea1` (PR #313) until that merges, then `main` is merged in. Line numbers are those of `11bcf8bcc`; find the named function if they moved.

## Global Constraints

- A paint-timing fix: no new control, row, string or layout, and no change to any entrance's length or curve. A window at rest looks exactly as before.
- No log line with ids, names or sizes. No new dependency.
- Tests: `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- test -p <crate> --locked <filter>`. A task runs only the tests it names.
- `cargo fmt --all --check` before each commit. Commits name files, never directories: `git commit -s --only <files>`, with the session's attribution lines.
- A change in `core/vendor/gpui-pre` carries a `DILLA PATCH` mark and its text in `core/vendor/README.md`.

## Background

- **Ledge** (`clients/desktop/dilla-desktop-ui/src/ledge.rs`): an invisible child a component adds to say "things may sit on my top edge". It stores a `LedgeRect` per window at prepaint.
- **Effects layer** (`clients/desktop/dilla-desktop/src/screens/effects/layer.rs`): one canvas after the screens. Each frame it reads the ledges, turns them into `Spot`s, steps the simulation (`sim/`) and paints (`paint/`).
- **Layer 0** ledges are in the tree and the effects layer paints what is on them. A ledge of a layer above 0 (a dialog, a popover) has its things painted inside its own paint, where GPUI already applies the host's opacity.
- **The entrance**: on a channel switch the log fades over 140 ms and rises 6 px over 240 ms (`screens/timeline.rs:3076-3081`). Inside it each row fades and rises over 380 ms, the last 20 rows 40 ms apart (`timeline.rs:2122-2131`, `messages/ui.rs:570-606`). A row's strength is the product of the two; the last of 20 rows is whole after 1140 ms.

## Approaches

**(a) The ledge carries its host's opacity each frame. Chosen.** Exact for nested fades and for the stagger, one recording point for every host, and it fixes snow and confetti too. Its price: `Window::element_opacity` is crate-private. The vendored GPUI already has a public reader, `painting_opacity`, for test builds only; this plan compiles it always.

**(b) The layer holds a new hat back until the entrance ends, then fades it in.** Rejected: the layer must still learn when the entrance ends, hats would trail their avatars by up to 1.1 s, and piles and confetti would need the same again.

**(c) Hats are painted inside the avatar's element.** Rejected. Opacity comes free, but the log would clip a hat that rises above it; the call-picture test and the rail and top-bar clip would have to be repeated there; snow piles and lying pieces, painted by the layer, would change order against the hat; knocked-off hats still need the layer; and each wobble or return would redraw the whole message log every frame, where now only the layer moves.

## What has the fault, and what does not

| Case | Today | After |
|---|---|---|
| Message avatars: channel or DM switch, new message, loaded history | hat at full strength at once | fades with its row (Task 2) |
| Snow landing on a fading avatar, card, code block or voice tile | speck at full strength | fades with it (Task 3) |
| New Year confetti lying on the same | same | fades with it (Task 3) |
| Dialogs, popovers, menus | right: painted in the host's paint | must not be faded twice (Task 1) |
| Member list | right: rows have no entrance, hat at once | unchanged |
| Thread pane, DM list, voice stage | no hats: those avatars leave no ledge (stage tiles hold snow only) | unchanged; tiles by Task 3 |
| A row that leaves | right: no exit animation, the hat goes in the same frame | unchanged |
| Reduce motion | right: the whole season is hidden | unchanged; the forced-motion automation path is tested in Task 2 |
| Lights, falling snow, fireworks | sit on no component | unchanged |

The other holidays are stubs. Party hats use `Hats` and get the fix free; any other worn item calls `Pen::fade(spot.opacity)`.

## Review Focus

1. **A dialog's snow while the dialog fades in.** Faded once, not twice. Test in Task 1.
2. **The member list beside a channel switch.** Its hats stay at full strength on every frame, no blink. Test in Task 2.
3. **The pointer, or "Shake it off", meets a hat that is not in yet.** No full-strength hat flies off a faint avatar. Test in Task 2.
4. **Battery saver starts in the middle of an entrance.** The simulation stops, but hats already there still reach full strength. Test in Task 2.
5. **Confetti that lay down while its card was faint.** It reaches full strength although the card never moves again (`Lying` keeps its own copy of the spot). Test in Task 3.

---

### Task 1: A ledge knows how faint its host is

**Files:**
- Modify: `core/vendor/gpui-pre/src/window.rs:4649-4654`
- Modify: `core/vendor/README.md:700-712` (the eighth change)
- Modify: `clients/desktop/dilla-desktop-ui/src/ledge.rs:86-102` (`LedgeRect`), `:477-537` (`ledge_outset`)
- Modify: `clients/desktop/dilla-desktop/src/screens/effects/layer.rs:1734-1747` (the test helper `rect`: `opacity: 1.0`)
- Test: `clients/desktop/dilla-desktop-ui/tests/ledges.rs`

**Interfaces:**
- Produces: `gpui::Window::painting_opacity(&self) -> f32` in every build, callable in prepaint and paint; `LedgeRect.opacity: f32`.

- [ ] **Step 1: Write the failing tests** in `tests/ledges.rs`:

```rust
/// A host fading at `inner` inside a list fading at `outer`, with a ledge of `layer`.
struct Fading {
    outer: f32,
    inner: f32,
    layer: usize,
}

impl Render for Fading {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ledge::begin(window, cx);
        div().size_full().opacity(self.outer).child(
            div()
                .absolute()
                .left(px(10.0))
                .top(px(40.0))
                .w(px(100.0))
                .h(px(30.0))
                .opacity(self.inner)
                .child(ledge::ledge(
                    LedgeKind::Embed,
                    LedgeShape::Rounded(px(6.0)),
                    px(40.0),
                    self.layer,
                )),
        )
    }
}

fn faded(cx: &mut TestAppContext, outer: f32, inner: f32, layer: usize) -> f32 {
    let (view, vcx) = cx.add_window_view(|_, _| Fading { outer, inner, layer });
    vcx.simulate_resize(size(px(1280.0), px(800.0)));
    let id = window_id(vcx);
    vcx.update(|_, cx| ledge::open(id, cx));
    vcx.update(|_, cx| cx.notify(view.entity_id()));
    draw(vcx);
    let got = visible(vcx, id);
    assert_eq!(got.len(), 1, "a faint host's ledge is still there");
    got[0].opacity
}

#[gpui::test]
fn a_ledge_is_as_faint_as_its_host_is_drawn(cx: &mut TestAppContext) {
    assert_eq!(faded(cx, 1.0, 1.0, 0), 1.0);
    assert_eq!(faded(cx, 0.5, 0.5, 0), 0.25, "the list's fade times the row's");
    assert_eq!(faded(cx, 1.0, 0.0, 0), 0.0, "a row that has not started");
}

/// Review focus 1: what sits on a dialog is painted inside the dialog's own fade.
#[gpui::test]
fn an_overlays_ledge_is_not_faded_a_second_time(cx: &mut TestAppContext) {
    assert_eq!(faded(cx, 1.0, 0.5, 1), 1.0);
}

/// A cached view whose parent fades leaves its ledge anew at each step.
struct FadingParent {
    child: Entity<Scene>,
    opacity: f32,
}

impl Render for FadingParent {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ledge::begin(window, cx);
        div().size_full().opacity(self.opacity).child(
            AnyView::from(self.child.clone())
                .cached(gpui::StyleRefinement::default().size_full()),
        )
    }
}

#[gpui::test]
fn a_cached_views_ledge_follows_its_parents_fade(cx: &mut TestAppContext) {
    let child = cx.new(|_| Scene::new(vec![Item::Ledge(10.0, 40.0, 100.0, 30.0, 0)]));
    let (parent, vcx) = cx.add_window_view(|_, _| FadingParent {
        child: child.clone(),
        opacity: 0.25,
    });
    vcx.simulate_resize(size(px(1280.0), px(800.0)));
    let id = window_id(vcx);
    vcx.update(|_, cx| ledge::open(id, cx));
    for opacity in [0.25, 0.75, 1.0] {
        vcx.update(|window, cx| {
            parent.update(cx, |p, cx| {
                p.opacity = opacity;
                cx.notify();
            });
            if opacity == 0.25 {
                // The store has just opened: every view leaves its ledges in it.
                window.refresh();
            }
        });
        draw(vcx);
        assert_eq!(visible(vcx, id)[0].opacity, opacity);
    }
}
```

- [ ] **Step 2: See them fail.** Run: `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- test -p dilla-desktop-ui --locked --test ledges`
  Expected: does not compile, "no field `opacity` on type `LedgeRect`".

- [ ] **Step 3: Implement.**
  - `window.rs`: drop the `#[cfg(any(test, feature = "test-support"))]` over `painting_opacity`; its doc says it is the opacity the element being drawn is drawn at (its own times its ancestors'), for prepaint or paint, read by the text probe and by the client's ledges.
  - `core/vendor/README.md`: take `painting_opacity` out of the "a shipping build has none of this" claim. Say it is in every build, who reads it, and to keep it until upstream makes `element_opacity` public.
  - `LedgeRect`: `/// How strongly the host is drawn, 0 to 1: what the effects layer paints on it is as faint. 1 for a layer above 0, whose things are painted inside the host's own paint.` `pub opacity: f32`.
  - `ledge_outset`, in the prepaint closure: `window.painting_opacity()` for layer 0, `1.0` above it.

- [ ] **Step 4: See them pass.** The command of Step 2; expected: all of `ledges` passes. Then `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- check -p dilla-desktop --locked`; expected: no error. (Test builds turn GPUI's `test-support` on, so only this check shows that a shipping build has the method.)

- [ ] **Step 5: Commit** `core/vendor/gpui-pre/src/window.rs`, `core/vendor/README.md`, `clients/desktop/dilla-desktop-ui/src/ledge.rs`, `clients/desktop/dilla-desktop-ui/tests/ledges.rs`, `clients/desktop/dilla-desktop/src/screens/effects/layer.rs`: "Seasonal effects: a ledge knows how faint its host is drawn".

---

### Task 2: A hat fades in with its avatar

**Files** (under `clients/desktop/dilla-desktop/`):
- Modify: `src/screens/effects/sim/spots.rs:25-38`; `src/screens/effects/layer.rs:188-206` (`fn spot`)
- Modify: `src/screens/effects/sim/hats.rs:37-49` (`WornHat`), `:135-163` (`brush`, `throw`), `:182-202` (`worn`), `:226-239` (`probe`)
- Modify: `src/screens/effects/sim/holidays/mod.rs:219-229` (`DecorProbe`), `sim/holidays/christmas.rs:297-309` (bulbs: `opacity: 1.0`)
- Modify: `src/screens/effects/paint/pen.rs:85-131`, `:205-257`, `:367-403`; `src/screens/effects/paint/christmas.rs:86-91` (`hat`)
- Modify, `opacity: 1.0` in the `Spot` literals: `sim/hats/tests.rs:6`, `sim/lying/tests.rs:5`, `sim/spots/tests.rs:5` and `:65`, `sim/holidays/christmas/tests.rs:20`, `sim/holidays/new_year/tests.rs:293` (all under `src/screens/effects/`)
- Test: `sim/hats/tests.rs`, `paint/pen.rs`, `paint/christmas.rs` (new `mod tests`), `tests/effects_christmas.rs`

**Interfaces:**
- Consumes: `LedgeRect.opacity` (Task 1).
- Produces: `Spot.opacity: f32`; `WornHat.opacity: f32`; `DecorProbe.opacity: f32`; `Pen::fade(&mut self, opacity: f32)`; `#[cfg(test)] Pen::inks(&self) -> Vec<(u32, f32)>`.

- [ ] **Step 1: Write the failing unit tests.**

`sim/hats/tests.rs`:

```rust
/// A new message's hat comes in with it; the hats above stay as they are.
#[test]
fn a_hat_is_as_faint_as_its_avatar() {
    let mut rng = EffectsRng::new(4);
    let mut hats = Hats::new(HAT_RULES);
    let mut spots = row();
    hats.sync(&spots, &mut rng);
    spots.push(Spot {
        opacity: 0.0,
        ..avatar(9, 340.0, 30.0)
    });
    let of = |hats: &Hats, key| hats.worn().find(|h| h.key == key).unwrap().opacity;
    for opacity in [0.0, 0.4, 1.0] {
        spots.last_mut().unwrap().opacity = opacity;
        hats.sync(&spots, &mut rng);
        assert_eq!(of(&hats, 9), opacity);
        assert_eq!(of(&hats, 1), 1.0, "one that was there does not blink");
    }
}

/// Review focus 3: the pointer and a shake throw no hat off an avatar that is still fading in.
#[test]
fn a_hat_still_fading_in_does_not_fly() {
    let mut rng = EffectsRng::new(5);
    let mut bodies = Bodies::new();
    let mut hats = Hats::new(Rules {
        chance: 1.0,
        ..HAT_RULES
    });
    let faint: Vec<Spot> = row().into_iter().map(|s| Spot { opacity: 0.4, ..s }).collect();
    hats.sync(&faint, &mut rng);
    let first = hats.worn().find(|h| h.key == 1).unwrap();
    hats.brush((first.x, first.y), 1.2, &mut bodies, &mut rng);
    assert!(hats.wears(1) && bodies.is_empty(), "the pointer leaves it on");
    hats.knock(1.0, 3.2, &mut rng);
    for _ in 0..40 {
        hats.step(16.7, 1.0, &mut bodies, &mut rng);
    }
    assert!(bodies.is_empty(), "no hat at full strength falls off it");
    // Once the avatar is in, the pointer takes the hat as ever.
    let mut hats = Hats::new(HAT_RULES);
    hats.sync(&faint, &mut rng);
    hats.sync(&row(), &mut rng);
    hats.brush((first.x, first.y), 1.2, &mut bodies, &mut rng);
    assert_eq!(bodies.len(), 1);
}
```

`paint/pen.rs`, in `mod tests`:

```rust
#[test]
fn a_faded_pen_draws_as_faint_as_asked() {
    let mut pen = Pen::new();
    pen.fade(0.02);
    pen.circle(0.0, 0.0, 3.0, 0xFF0000, 1.0);
    assert_eq!(pen.inks(), vec![(0xFF0000, 0.02)], "not raised to a whole alpha step");
    pen.fade(0.0);
    pen.circle(0.0, 0.0, 3.0, 0x00FF00, 1.0);
    pen.stroke(&[Cmd::Move(0.0, 0.0), Cmd::Line(4.0, 0.0)], 1.0, 0x00FF00, 1.0);
    assert_eq!(pen.batches(), 1, "nothing invisible makes a batch");
    pen.fade(1.0);
    pen.circle(0.0, 0.0, 3.0, 0xFF0000, 1.0);
    assert_eq!(pen.inks()[1], (0xFF0000, 1.0), "a batch of its own");
}
```

`paint/christmas.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    /// The whole hat fades as one, and what is drawn after it does not.
    #[test]
    fn every_part_of_a_hat_is_as_faint_as_its_avatar() {
        let mut pen = Pen::new();
        let worn = WornHat {
            key: 1,
            x: 50.0,
            y: 50.0,
            s: 1.0,
            tilt: 0.0,
            wobble: 0.0,
            variant: 0,
            scale: 1.0,
            opacity: 0.5,
        };
        hat(&mut pen, &worn, 0.0);
        // (The shadow's 0.35 is 3 of the pen's 8 steps.)
        let faint = vec![(CAP, 0.5), (FOLD, 0.5), (FUR, 0.5), (BRIM_SHADOW, 0.1875)];
        assert_eq!(pen.inks(), faint);
        pen.circle(0.0, 0.0, 3.0, CAP, 1.0);
        assert_eq!(pen.inks()[4], (CAP, 1.0));
    }
}
```

- [ ] **Step 2: Write the failing app tests** in `tests/effects_christmas.rs`. The fixture `notify/dm-badge` opens `#general` (three messages by three people, so three avatars) and has a read `#loot`.

```rust
use dilla_desktop_ui::motion;
use dilla_desktop_ui::tokens::motion as token;

/// `#general` left for `#loot` and opened again, drawn at the first moment of its entrance.
fn back_to_general<'a>(
    cx: &'a mut TestAppContext,
    reduce: bool,
) -> (&'a mut VisualTestContext, WindowId) {
    let loaded = dilla_desktop::fixture::Fixture::load(&fixture("notify/dm-badge"), None).unwrap();
    let named = |name: &str| {
        let mut all = loaded.state.channels.iter();
        all.find(|c| c.name == name).expect("the channel").id
    };
    let (general, loot) = (named("general"), named("loot"));
    let (app, vcx, id) = snow_with(cx, "notify/dm-badge", dec(24), true, reduce);
    let shell = vcx.update(|_, cx| app.read(cx).shell()).expect("the shell");
    if !vcx.update(|_, cx| dilla_desktop::screens::members::is_open(id, cx)) {
        vcx.update(|_, cx| dilla_desktop::screens::members::toggle_pane(id, cx));
        redraw(vcx, &app);
    }
    frames(vcx, 16, 5);
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.select(loot, cx)));
    vcx.run_until_parked();
    frames(vcx, 16, 40);
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.select(general, cx)));
    vcx.run_until_parked();
    (vcx, id)
}

/// How strongly the hats on the avatars of `kind` are drawn, from the top of the window down.
fn hat_strengths(vcx: &mut VisualTestContext, id: WindowId, kind: LedgeKind) -> Vec<f32> {
    let hats = decor(vcx, id, "hat");
    let mut rows = visible(vcx, id);
    rows.retain(|l| l.kind == kind);
    rows.sort_by(|a, b| a.bounds.origin.y.total_cmp(&b.bounds.origin.y));
    rows.iter()
        .map(|l| hats.iter().find(|h| h.key == l.key).expect("its hat").opacity)
        .collect()
}

/// The owner's report, Christmas 2026: on a channel switch the hats stood there before the avatars. Review focus 2: the
/// member list, which does not enter, keeps its hats at full strength throughout.
#[gpui::test]
fn hats_fade_in_with_their_avatars_on_a_channel_switch(cx: &mut TestAppContext) {
    let (vcx, id) = back_to_general(cx, false);
    let start = vcx.executor().now();
    // The third row starts 80 ms in and takes 380: all are whole at 460 ms.
    for n in 0..=30 {
        let t = vcx.executor().now() - start;
        let got = hat_strengths(vcx, id, LedgeKind::MessageAvatar);
        assert_eq!(got.len(), 3, "a hat on each avatar at {t:?}");
        for (row, got) in got.iter().enumerate() {
            let delay = token::STAGGER * row as u32;
            let drawn = motion::log_at(t).0
                * motion::rise_after_at(t, delay, token::ENTER, token::EASE_OUT).0;
            assert!((got - drawn).abs() < 1e-3, "row {row} at {t:?}: {got}, its avatar {drawn}");
        }
        if n == 0 {
            assert_eq!(got, vec![0.0; 3], "nothing shows before its avatar");
        }
        if n == 10 {
            assert!(got[0] > got[1] && got[1] > got[2], "row by row: {got:?}");
        }
        let members = hat_strengths(vcx, id, LedgeKind::MemberAvatar);
        assert!(!members.is_empty() && members.iter().all(|o| *o == 1.0), "{members:?}");
        frames(vcx, 16, 1);
    }
    assert_eq!(hat_strengths(vcx, id, LedgeKind::MessageAvatar), vec![1.0; 3]);
}

/// Review focus 4: battery saver stops the simulation, not the avatars; their hats come in with them all the same.
#[gpui::test]
fn hats_finish_fading_in_under_battery_saver(cx: &mut TestAppContext) {
    let (vcx, id) = back_to_general(cx, false);
    frames(vcx, 16, 5);
    assert!(hat_strengths(vcx, id, LedgeKind::MessageAvatar)[2] < 1.0);
    vcx.update(|_, cx| effects::set_low_power(true, cx));
    frames(vcx, 16, 30);
    assert_eq!(paused(vcx, id), Some(PauseReason::BatterySaver));
    assert_eq!(hat_strengths(vcx, id, LedgeKind::MessageAvatar), vec![1.0; 3]);
}

/// Reduce motion hides the season. Where automation forces it on anyway nothing enters, so hats are whole at once.
#[gpui::test]
fn with_reduced_motion_hats_are_whole_at_once(cx: &mut TestAppContext) {
    cx.update(effects::force_motion);
    let (vcx, id) = back_to_general(cx, true);
    assert_eq!(hat_strengths(vcx, id, LedgeKind::MessageAvatar), vec![1.0; 3]);
}
```

- [ ] **Step 3: See them fail.** Run: `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- test -p dilla-desktop --locked --features automation --lib effects::`
  Expected: does not compile, "struct `Spot` has no field named `opacity`".

- [ ] **Step 4: Implement.**
  - `Spot.opacity`: how strongly its host is drawn, set in `layer.rs` `fn spot` from the `LedgeRect`. `Hats::sync` and `follow` already copy the whole spot every frame, so `worn` and `probe` only read it.
  - `Hats::brush` skips a hat whose spot's opacity is below 1; `Hats::throw` throws no body for one.
  - `Pen::fade(opacity)`: shapes from now on are drawn at `opacity` times their own alpha, until the next `fade` or `flush` (both `new` and `flush` leave it at 1). It is part of a `Batch`'s identity beside `alpha`, and multiplies the colour's alpha in `flush` **after** the 8-step rounding, so a fade is smooth and never jumps to 1/8. At 0 or less, `fill_points` and `stroke` add no batch.
  - `Pen::inks`: each batch's colour and the alpha `flush` paints it at, in order; `flush` and `inks` share that arithmetic.
  - `hat` fades the pen to `h.opacity` first and back to 1 last.

- [ ] **Step 5: See them pass.** First `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- test -p dilla-desktop --locked --features automation --lib effects::`, then the same with `--test effects_christmas` and no filter. Expected: all pass, the older hat tests included.

- [ ] **Step 6: Commit** the files listed above, by name: "Santa hats fade in with their avatars on a channel switch".

---

### Task 3: Snow and confetti fade in with what they lie on

**Files** (under `clients/desktop/dilla-desktop/src/screens/effects/`):
- Modify: `sim/lying.rs:217-250` (`sync`)
- Modify: `paint/mod.rs:80-122` (`paint_lying`)
- Modify: `layer.rs:303-376` (`fill_stops`, `paint_pile`), `:1125`, `:1262-1275` (its callers)
- Test: `sim/lying/tests.rs`, `paint/mod.rs`, `layer.rs` (each file's `mod tests`)

**Interfaces:**
- Consumes: `LedgeRect.opacity`, `Spot.opacity`, `Pen::fade`, `Pen::inks`.
- Produces:
  - `paint/mod.rs`: `fn lay<'a>(extra: &Extra, lying: impl Iterator<Item = (&'a Spot, &'a [Lie])>, kinds: &[BitKind], world: &World, pen: &mut Pen, t_ms: f64)`: `paint_lying` without its flush.
  - `layer.rs`: `struct PileInks { glow: [Hsla; 2], top: Hsla, edge: Hsla }`; `fn pile_inks(min_y: f32, max_y: f32, edge_y: f32, ledge_max: f32, opacity: f32) -> PileInks`; `fn opacity_of(ledges: &[LedgeRect], key: u64) -> f32`; `paint_pile` gains a last parameter `opacity: f32`.

- [ ] **Step 1: Write the failing tests.**

`sim/lying/tests.rs`:

```rust
/// Review focus 5: a card that came in without moving again keeps its confetti, and the confetti comes in with it.
#[test]
fn what_lies_on_a_fading_ledge_comes_in_with_it() {
    let mut rng = EffectsRng::new(6);
    let mut lying = Lying::new();
    let faint = Spot {
        opacity: 0.2,
        ..wide()
    };
    for i in 0..30 {
        let b = piece(20.0 + i as f32 * 5.0, 101.0, 3.0);
        lying.land(&b, 99.0, &[faint], |_| false, &mut rng);
    }
    let n = lying.len();
    assert!(n > 0, "something lies there");
    for (opacity, hold) in [(0.6, true), (1.0, false)] {
        let mut out = Vec::new();
        let now = Spot {
            opacity,
            ..wide()
        };
        lying.sync(&[now], 100, hold, &mut out, &mut rng);
        assert_eq!(lying.iter().next().unwrap().0.opacity, opacity);
        assert!(out.is_empty() && lying.len() == n, "a fade shakes nothing off");
    }
}
```

`paint/mod.rs`, in `mod tests`:

```rust
#[test]
fn confetti_is_as_faint_as_the_card_it_lies_on() {
    use super::super::sim::holidays::{new_year, recipe};
    use super::super::sim::{EffectsRng, Outline, Role, Scene};
    let extra = Extra::NewYear(new_year::State::new(&mut EffectsRng::new(1)));
    let spot = |key, opacity| Spot {
        key,
        x: 0.0,
        top: 100.0 * key as f32,
        w: 200.0,
        room: 40.0,
        outline: Outline::Rounded(8.0),
        role: Role::Other,
        layer: 0,
        opacity,
    };
    let spots = [spot(1, 0.25), spot(2, 1.0)];
    let lie = [Lie {
        x: 50.0,
        r: 3.0,
        kind: 0,
        color: 0,
        rot: 0.0,
        flip: false,
    }];
    let world = World {
        w: 1200.0,
        h: 800.0,
        ceiling: 0.0,
        wall: 0.0,
        spots: &spots,
        t_ms: 0.0,
        ended: &[],
    };
    let mut pen = Pen::new();
    lay(
        &extra,
        spots.iter().map(|s| (s, &lie[..])),
        recipe(Scene::NewYear).bits,
        &world,
        &mut pen,
        0.0,
    );
    let alphas: Vec<f32> = pen.inks().iter().map(|(_, a)| *a).collect();
    assert_eq!(alphas, vec![0.25, 1.0]);
}
```

`layer.rs`, in `mod tests` (`rect` there makes key 1):

```rust
#[test]
fn a_pile_is_as_faint_as_what_it_lies_on() {
    let whole = pile_inks(92.0, 101.0, 100.0, 8.0, 1.0);
    let faint = pile_inks(92.0, 101.0, 100.0, 8.0, 0.25);
    assert!((whole.top.a - 0.96).abs() < 1e-3, "the reference's own strength at rest");
    for (w, f) in [
        (whole.top, faint.top),
        (whole.edge, faint.edge),
        (whole.glow[0], faint.glow[0]),
        (whole.glow[1], faint.glow[1]),
    ] {
        assert!((f.a - w.a * 0.25).abs() < 1e-4, "{} of {}", f.a, w.a);
        assert_eq!((f.h, f.s, f.l), (w.h, w.s, w.l), "the same colour");
    }
    let mut ledge = rect(0.0, 200.0, 0.0, 500.0, LedgeShape::Circle);
    ledge.opacity = 0.25;
    assert_eq!(opacity_of(&[ledge], 1), 0.25);
    assert_eq!(opacity_of(&[ledge], 2), 1.0, "a pile whose ledge is not listed");
}
```

- [ ] **Step 2: See them fail.** Run: `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- test -p dilla-desktop --locked --features automation --lib effects::`
  Expected: does not compile, "cannot find function `lay`", "cannot find function `pile_inks`".

- [ ] **Step 3: Implement.**
  - `Lying::sync`: where the place is the same, take over the spot's opacity before `continue`. `same_place` must not compare opacity, or every fading frame would shake the ledge clean.
  - `lay`: `pen.fade(spot.opacity)` per spot, back to 1 at the end; `paint_lying` is `lay` and `pen.flush(window)`.
  - `pile_inks`: `GLOW_RINGS` and `fill_stops`, each `Hsla` through `.opacity(opacity)`; `paint_pile` paints with it.
  - `paint` passes `opacity_of(&self.ledges, key)`; `paint_overlay_ledge` passes `1.0`, since GPUI applies the overlay's fade there.

- [ ] **Step 4: See them pass.** The command of Step 2, then `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- test -p dilla-desktop --locked --features automation --test effects a_dialog`. Expected: all pass.

- [ ] **Step 5: Commit** `sim/lying.rs`, `sim/lying/tests.rs`, `paint/mod.rs`, `layer.rs` (full paths): "Seasonal effects: snow and confetti fade in with what they lie on".

---

## By hand, before merging

The tests read the strength the painters are given, not pixels. In the running app with the seasonal date on 24 December, switch between two channels with twenty or more messages each: no hat is seen before its avatar, and the member list's hats do not flicker. Send a message, and scroll up to load history: each new avatar brings its hat with it. One line goes in the next desktop release note; the user guide describes the hats ("Holiday effects" in `docs/user/getting-started.md`), what it says stays true, and it needs no change.

## Self-review

- **The report is covered:** the log's fade, the row's fade and the stagger (Task 2's app test compares every frame with the entrance's own functions); the rise needed no work; new messages, history, reduced motion and leaving rows are tested or shown right in the table.
- **The class is covered:** hats (Task 2), lying pieces and piles (Task 3), overlays kept out (Task 1).
- **Names agree across tasks:** `painting_opacity`, `LedgeRect.opacity`, `Spot.opacity`, `WornHat.opacity`, `DecorProbe.opacity`, `Pen::fade`, `Pen::inks`, `lay`, `pile_inks`, `opacity_of`.
- **Not verified:** this draft was written by reading only. No test in it has been compiled or run.
