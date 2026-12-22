//! Seasonal effects (spec `2026-12-18-seasonal-effects-design.md`): the scene the shared seasonal calendar gives today
//! (`season.rs`), the pure simulation and, per main window, the layer that draws it (`layer.rs`).
//!
//! Test-only hooks (the date override, the power-mode override, the layer's counters) exist only under
//! `cfg(any(test, feature = "automation", feature = "test-hooks"))`: a release build has no code that reads them.

use std::collections::HashMap;

use gpui::{
    AnyElement, App, AppContext, Entity, Global, IntoElement, WeakEntity, Window, WindowId,
};

pub mod input;
pub mod layer;
pub mod paint;
pub mod prefs;
pub mod season;
pub mod sim;

#[cfg(any(test, feature = "automation", feature = "test-hooks"))]
pub mod hooks;

#[cfg(any(test, feature = "automation", feature = "test-hooks"))]
pub use hooks::{force_motion, force_scene, set_date, set_hidden, set_low_power};

use dilla_desktop_ui::IconName;
use jiff::civil::Date;
pub use layer::EffectsLayer;
use sim::Scene;
use sim::rules::{self, Mode};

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

/// Sets up the session's budget and the layer list. Once per app.
pub fn install(cx: &mut App) {
    cx.set_global(SessionBudget::default());
    cx.set_global(Layers::default());
}

/// The calendar's scene on the seasonal date (`seasonal::active_date`: the override, else none in a test build, else
/// today). It ignores the switch and Reduce motion.
pub fn season(cx: &App) -> Option<Scene> {
    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    if let Some(scene) = hooks::forced_scene(cx) {
        return Some(scene);
    }
    crate::seasonal::active_date(cx).and_then(season::scene_for)
}

/// The scene drawn now, if any: the season's, while the switch is on. Read at every draw, so it changes at midnight
/// (and when the switch's last off day has passed) with no timer.
pub fn scene(cx: &App) -> Option<Scene> {
    season(cx).filter(|_| prefs::is_on(cx))
}

/// Whether Reduce motion hides the effects (an automation session may force motion, see `hooks::force_motion`).
pub fn reduced(cx: &App) -> bool {
    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    if hooks::motion_forced(cx) {
        return false;
    }
    cx.reduce_motion()
}

/// Whether effects show on `day`: the switch is on that day, Reduce motion does not hide them, and the calendar has a
/// scene.
pub fn effects_on_at(day: Date, cx: &App) -> bool {
    prefs::is_on_at(day, cx) && !reduced(cx) && season::scene_for(day).is_some()
}

/// What the layer does now: nothing (no scene, the switch off, or Reduce motion on), or snow falling.
pub fn mode(cx: &App) -> Mode {
    rules::mode(scene(cx), reduced(cx))
}

/// The title-bar button: the season's scene and whether the switch is on, shown for the whole season (on or off) and hidden
/// under Reduce motion.
pub fn button(cx: &App) -> Option<(Scene, bool)> {
    season(cx)
        .filter(|_| !reduced(cx))
        .map(|s| (s, prefs::is_on(cx)))
}

/// The button's glyph for `scene` (For Jonas 1): April Fools' keeps winter's snowflake.
pub fn icon_of(scene: Scene) -> IconName {
    match scene {
        Scene::Winter | Scene::AprilFools => IconName::Snowflake,
        Scene::Lucia => IconName::Crown,
        Scene::Christmas => IconName::TreePine,
        Scene::NewYear => IconName::Sparkles,
        Scene::Valentines => IconName::Heart,
        Scene::Easter => IconName::Egg,
        Scene::Walpurgis => IconName::Flame,
        Scene::Midsummer => IconName::Flower,
        Scene::Halloween => IconName::Ghost,
        Scene::Birthday => IconName::Cake,
    }
}

/// Whether "Shake it off" is offered in `window`: it has a layer, the snow is moving and nothing pauses it (battery saver, a
/// hidden window), as a paused layer ignores the command.
pub fn can_shake(window: WindowId, cx: &App) -> bool {
    mode(cx) == Mode::Moving && layer_of(window, cx).is_some_and(|l| l.read(cx).reacts())
}

/// "Shake it off": four knocks of `window`'s snow ([`sim::shake::COMMAND`]), the window itself still. A paused layer does
/// nothing.
pub fn shake_off(window: WindowId, cx: &mut App) {
    if let Some(layer) = layer_of(window, cx) {
        layer.update(cx, |l, cx| l.command(cx));
    }
}

/// The conversation or view the window shows, as the shell last drew it (a hash: never read as an id, never logged).
#[derive(Default)]
struct ViewKey(Option<u64>);

/// The shell tells the layer which view it draws (the server, the channel or DM, the Home, DM or Activity view). Two views
/// with the same layout keep every ledge's key and geometry, so the piles would stay; a change of this key sheds them.
pub fn note_view(window: WindowId, key: u64, cx: &mut App) {
    crate::per_window::get_mut::<ViewKey>(window, cx).0 = Some(key);
}

fn view_of(window: WindowId, cx: &App) -> Option<u64> {
    crate::per_window::get::<ViewKey>(window, cx)?.0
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
            // The cached parts draw again too: the season's top-bar button goes with the layer.
            let root = window.current_view();
            window.defer(cx, move |window, cx| {
                cx.notify(root);
                window.refresh();
            });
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

/// How many windows have a layer (tests).
#[cfg(any(test, feature = "automation", feature = "test-hooks"))]
pub fn layers_len(cx: &App) -> usize {
    cx.try_global::<Layers>().map_or(0, |l| l.0.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Replaces the gate's `scene_at_never_reads_the_clock_in_a_test_build`: with no override a test build has no
    /// seasonal date, so the scene (and the layer's mode) never come from the real clock, whatever the real day.
    #[gpui::test]
    fn a_test_build_never_resolves_the_scene_by_the_real_clock(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            assert_eq!(crate::seasonal::date_override(cx), None);
            assert_eq!(crate::seasonal::active_date(cx), None);
            assert_eq!(season(cx), None);
            assert_eq!(scene(cx), None);
            assert_eq!(mode(cx), Mode::Off);
            // The same seam with a date: the calendar decides (20 December: plain winter; 24-26 are Christmas).
            set_date(Some(jiff::civil::date(2026, 12, 20)), cx);
            assert_eq!(scene(cx), Some(Scene::Winter));
            set_date(None, cx);
            assert_eq!(scene(cx), None);
        });
    }

    /// `effects_on_at` (B4's check): the switch on that day, no Reduce motion, and a scene on the calendar.
    #[gpui::test]
    fn effects_on_at_needs_the_switch_motion_and_a_scene(cx: &mut gpui::TestAppContext) {
        use jiff::civil::date;
        cx.update(|cx| {
            cx.set_reduce_motion(false);
            set_date(Some(date(2026, 12, 24)), cx);
            assert!(effects_on_at(date(2026, 12, 24), cx));
            assert!(!effects_on_at(date(2026, 11, 30), cx), "no scene");
            prefs::turn_off(cx).unwrap();
            assert!(!effects_on_at(date(2026, 12, 24), cx), "switched off");
            assert!(effects_on_at(date(2027, 12, 24), cx), "next winter");
            prefs::turn_on(cx).unwrap();
            cx.set_reduce_motion(true);
            assert!(reduced(cx));
            assert!(!effects_on_at(date(2026, 12, 24), cx), "Reduce motion");
            hooks::force_motion(cx);
            assert!(!reduced(cx));
            assert!(effects_on_at(date(2026, 12, 24), cx));
        });
    }
}
