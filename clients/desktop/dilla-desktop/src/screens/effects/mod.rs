//! Seasonal effects (spec `2026-12-18-seasonal-effects-design.md`): the temporary gate, the pure simulation and, per main
//! window, the layer that draws it (`layer.rs`).
//!
//! Test-only hooks (the gate override, the power-mode override, the layer's counters) exist only under
//! `cfg(any(test, feature = "automation", feature = "test-hooks"))`: a release build has no code that reads them.

use std::collections::HashMap;

use gpui::{
    AnyElement, App, AppContext, Entity, Global, IntoElement, WeakEntity, Window, WindowId,
};

pub mod gate;
pub mod input;
pub mod layer;
pub mod sim;

#[cfg(any(test, feature = "automation", feature = "test-hooks"))]
pub mod hooks;

#[cfg(any(test, feature = "automation", feature = "test-hooks"))]
pub use hooks::{force_motion, set_hidden, set_low_power};

use gate::EffectsGate;
pub use layer::{EFFECTS_PRIORITY, EffectsLayer};
use sim::Scene;
use sim::rules::{self, Mode};

impl Global for EffectsGate {}

/// The session's frame budget: set once three slow frames in a row halved the flakes (spec §13); every layer made after
/// it starts with half.
#[derive(Default)]
struct SessionBudget {
    halved: bool,
}

impl Global for SessionBudget {}

/// The layer of each main window, for `wake` and the test hooks.
#[derive(Default)]
struct Layers(HashMap<WindowId, WeakEntity<EffectsLayer>>);

impl Global for Layers {}

/// Sets up the gate (the real clock) and the session's budget. Once per app.
pub fn install(cx: &mut App) {
    cx.set_global(gate_from_env(
        cfg!(debug_assertions),
        std::env::var("DILLA_EFFECTS").ok().as_deref(),
    ));
    cx.set_global(SessionBudget::default());
    cx.set_global(Layers::default());
}

/// The gate a start gives: `DILLA_EFFECTS=off` turns the effects off in a debug build (to measure what they cost); a
/// release build ignores the variable, as does any other value. (Pure, so a test can prove that without building a
/// release.)
pub fn gate_from_env(is_debug: bool, value: Option<&str>) -> EffectsGate {
    if is_debug && value == Some("off") {
        EffectsGate::Off
    } else {
        EffectsGate::Auto
    }
}

/// Today's local date. Phase B takes the sounds' `seasonal::today` instead.
pub fn today(_: &App) -> jiff::civil::Date {
    jiff::Zoned::now().date()
}

/// The scene for `gate` on the day `today()` gives (asked only where the clock can decide). `test_build`: the real clock
/// never turns an effect on.
pub fn scene_at(
    gate: EffectsGate,
    today: impl FnOnce() -> jiff::civil::Date,
    test_build: bool,
) -> Option<Scene> {
    let date = match gate {
        EffectsGate::Off => return None,
        EffectsGate::On(d) => d,
        EffectsGate::Auto if test_build => return None,
        EffectsGate::Auto => today(),
    };
    gate::scene_for(gate, date, test_build)
}

/// The scene drawn now, if any. Read at every draw, so it changes at midnight with no timer.
pub fn scene(cx: &App) -> Option<Scene> {
    let gate = cx.try_global::<EffectsGate>().copied().unwrap_or_default();
    scene_at(gate, || today(cx), cfg!(any(test, feature = "test-hooks")))
}

/// What the layer does now: nothing (no scene, or Reduce motion on), or snow falling.
pub fn mode(cx: &App) -> Mode {
    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    let reduce = cx.reduce_motion() && !hooks::motion_forced(cx);
    #[cfg(not(any(test, feature = "automation", feature = "test-hooks")))]
    let reduce = cx.reduce_motion();
    rules::mode(scene(cx), reduce)
}

pub(crate) fn halved(cx: &App) -> bool {
    cx.try_global::<SessionBudget>().is_some_and(|b| b.halved)
}

pub(crate) fn set_halved(cx: &mut App) {
    cx.default_global::<SessionBudget>().halved = true;
}

fn layer_of(window: WindowId, cx: &App) -> Option<Entity<EffectsLayer>> {
    cx.try_global::<Layers>()?.0.get(&window)?.upgrade()
}

/// The window's layer element, made when the mode is not `Off` and dropped when it is. `slot` is the `AppView`'s.
///
/// Call it BEFORE the view's `ledge::begin`: it opens the window's ledge store when it makes the layer, and a view
/// that began before the store existed has not registered as an owner. It also asks the window's root to draw again,
/// so every view leaves its ledges anew.
pub fn child(
    slot: &mut Option<Entity<EffectsLayer>>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let id = window.window_handle().window_id();
    if mode(cx) == Mode::Off {
        if slot.take().is_some() {
            cx.default_global::<Layers>().0.remove(&id);
            dilla_desktop_ui::ledge::close(id, cx);
        }
        return None;
    }
    if slot.is_none() {
        dilla_desktop_ui::ledge::open(id, cx);
        let layer = cx.new(|cx| EffectsLayer::new(id, window, cx));
        cx.default_global::<Layers>()
            .0
            .insert(id, layer.downgrade());
        *slot = Some(layer);
        // The root draws again, and with it its cached parts, so that each leaves its ledges in the new store. Not
        // `cx.notify` here: this runs in prepaint, where a notify of the view being drawn does nothing.
        let root = window.current_view();
        window.defer(cx, move |window, cx| {
            cx.notify(root);
            window.refresh();
        });
    }
    slot.clone().map(|l| l.into_any_element())
}

/// The window is gone (or its layer): its store is closed and its entry forgotten, unless a newer layer holds them.
pub(crate) fn forget(window: WindowId, cx: &mut App) {
    if layer_of(window, cx).is_some() {
        return;
    }
    cx.default_global::<Layers>().0.remove(&window);
    dilla_desktop_ui::ledge::close(window, cx);
}

/// The window became the active one, or stopped being it. Activity pauses nothing (an inactive window keeps snowing), so
/// this only gives the layer a look.
pub fn note_active(window: WindowId, _active: bool, cx: &mut App) {
    wake(window, cx);
}

/// The window's frames are shown now, or are not.
pub fn note_visible(window: WindowId, visible: bool, cx: &mut App) {
    if let Some(layer) = layer_of(window, cx) {
        layer.update(cx, |l, _| l.visible = visible);
    }
    wake(window, cx);
}

/// The layer of `window` looks again: the window took input, or what pauses it changed. Does nothing
/// while the layer is running (or has none), so it is cheap enough for every pointer move.
pub fn wake(window: WindowId, cx: &mut App) {
    if let Some(layer) = layer_of(window, cx) {
        layer.update(cx, |l, cx| l.wake(cx));
    }
}

/// Tests: the gate is `gate`, and the main windows draw again.
#[cfg(any(test, feature = "automation", feature = "test-hooks"))]
pub fn set_gate(gate: EffectsGate, cx: &mut App) {
    cx.set_global(gate);
    cx.refresh_windows();
}

/// How many windows have a layer (tests).
#[cfg(any(test, feature = "automation", feature = "test-hooks"))]
pub fn layers_len(cx: &App) -> usize {
    cx.try_global::<Layers>().map_or(0, |l| l.0.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn the_debug_env_only_turns_effects_off() {
        assert_eq!(gate_from_env(true, Some("off")), EffectsGate::Off);
        assert_eq!(
            gate_from_env(false, Some("off")),
            EffectsGate::Auto,
            "a release build ignores it"
        );
        assert_eq!(gate_from_env(true, None), EffectsGate::Auto);
        assert_eq!(
            gate_from_env(true, Some("on")),
            EffectsGate::Auto,
            "it only turns effects off"
        );
        assert_eq!(gate_from_env(true, Some("OFF")), EffectsGate::Auto);
    }

    /// The real clock is not asked, and nothing snows, in a test build on a December day.
    #[test]
    fn scene_at_never_reads_the_clock_in_a_test_build() {
        let dec = date(2026, 12, 18);
        assert_eq!(
            scene_at(EffectsGate::Auto, || panic!("the clock was read"), true),
            None
        );
        assert_eq!(
            scene_at(EffectsGate::Auto, || dec, false),
            Some(Scene::Winter)
        );
        assert_eq!(scene_at(EffectsGate::Auto, || dec, true), None);
        assert_eq!(
            scene_at(
                EffectsGate::On(date(2026, 12, 24)),
                || panic!("no clock"),
                true
            ),
            Some(Scene::Winter)
        );
        assert_eq!(scene_at(EffectsGate::Off, || dec, false), None);
    }
}
