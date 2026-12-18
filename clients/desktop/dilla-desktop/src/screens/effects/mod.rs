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
pub mod layer;
pub mod sim;

#[cfg(any(test, feature = "automation", feature = "test-hooks"))]
pub mod hooks;

#[cfg(any(test, feature = "automation", feature = "test-hooks"))]
pub use hooks::set_low_power;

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
    cx.set_global(EffectsGate::Auto);
    cx.set_global(SessionBudget::default());
    cx.set_global(Layers::default());
}

/// Today's local date. Phase B takes the sounds' `seasonal::today` instead.
pub fn today(_: &App) -> jiff::civil::Date {
    jiff::Zoned::now().date()
}

/// The scene drawn now, if any. Read at every draw, so it changes at midnight with no timer.
pub fn scene(cx: &App) -> Option<Scene> {
    let gate = cx.try_global::<EffectsGate>().copied().unwrap_or_default();
    if gate == EffectsGate::Off {
        return None;
    }
    let test_build = cfg!(any(test, feature = "test-hooks"));
    // The clock is read only where it can decide.
    let date = match gate {
        EffectsGate::On(d) => d,
        _ if test_build => return None,
        _ => today(cx),
    };
    gate::scene_for(gate, date, test_build)
}

/// What the layer does now: nothing, still piles, or snow falling.
pub fn mode(cx: &App) -> Mode {
    rules::mode(scene(cx), cx.reduce_motion())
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
        cx.notify(window.current_view());
    }
    slot.clone().map(|l| l.into_any_element())
}

/// The layer of `window` looks again: the window became active, took input, or what pauses it changed. Does nothing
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
