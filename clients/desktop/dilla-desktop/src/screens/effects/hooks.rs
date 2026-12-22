//! Test-only overrides. This module is declared under `cfg(any(test, feature = "automation", feature = "test-hooks"))`
//! in `effects/mod.rs`, and every use of it is gated the same way: a release build contains none of it.

use gpui::{App, Global};
use jiff::civil::Date;

use super::sim::Scene;

use crate::seasonal::DateOverride;

/// Tests and automation: the seasonal date is `date` (no date: nothing seasonal), and the main windows draw again.
pub fn set_date(date: Option<Date>, cx: &mut App) {
    cx.set_global(DateOverride {
        date,
        from_env: false,
    });
    cx.refresh_windows();
}

/// Pins "the OS is in low-power mode" for the layer's pause check (the test platform has no power-mode setter).
pub struct LowPowerOverride(pub bool);

impl Global for LowPowerOverride {}

/// Tests: the layer sees low-power mode as `on`, whatever the platform says.
pub fn set_low_power(on: bool, cx: &mut App) {
    cx.set_global(LowPowerOverride(on));
}

/// The override, if a test set one.
pub fn low_power(cx: &App) -> Option<bool> {
    cx.try_global::<LowPowerOverride>().map(|o| o.0)
}

/// An automation session that pinned a date and opted in to motion (see `automation.rs`) draws the season whatever
/// Reduce motion says (it holds motion reduced for the whole session, and the season is hidden under Reduce motion). A
/// pinned date alone does not.
pub struct ForceMotion;

impl Global for ForceMotion {}

/// Tests and automation: the season is drawn even with Reduce motion on.
pub fn force_motion(cx: &mut App) {
    cx.set_global(ForceMotion);
}

/// Whether [`force_motion`] was called.
pub fn motion_forced(cx: &App) -> bool {
    cx.has_global::<ForceMotion>()
}

/// Pins "the window is hidden" for the layer's pause check (the test platform cannot hide a window).
pub struct HiddenOverride(pub bool);

impl Global for HiddenOverride {}

/// Tests: the layer sees its window as hidden (or not), whatever the platform says.
pub fn set_hidden(on: bool, cx: &mut App) {
    cx.set_global(HiddenOverride(on));
}

/// The override, if a test set one.
pub fn hidden(cx: &App) -> Option<bool> {
    cx.try_global::<HiddenOverride>().map(|o| o.0)
}

/// A scene pinned by a test, whatever the calendar says and whether or not its slice has shipped.
pub struct ForcedScene(pub Scene);

impl Global for ForcedScene {}

/// Tests: the season's scene is `scene` (bypassing the calendar and `holidays::ready`), or the calendar's again with
/// `None`; the main windows draw again.
pub fn force_scene(scene: Option<Scene>, cx: &mut App) {
    match scene {
        Some(s) => cx.set_global(ForcedScene(s)),
        None => {
            if cx.has_global::<ForcedScene>() {
                cx.remove_global::<ForcedScene>();
            }
        }
    }
    cx.refresh_windows();
}

/// The scene a test pinned, if any.
pub fn forced_scene(cx: &App) -> Option<Scene> {
    cx.try_global::<ForcedScene>().map(|f| f.0)
}
