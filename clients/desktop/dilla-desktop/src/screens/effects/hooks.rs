//! Test-only overrides. This module is declared under `cfg(any(test, feature = "automation", feature = "test-hooks"))`
//! in `effects/mod.rs`, and every use of it is gated the same way: a release build contains none of it.

use gpui::{App, Global};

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
