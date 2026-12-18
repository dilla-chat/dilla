//! What reaches the effects layer from the window: where it is while it moves (a shake) and, in the layer's paint, the
//! pointer (a brush). Wayland tells a client nothing about where its window is, so there a shake is not guessed (the
//! brush works); position changes of a window whose size changed are a resize, not a shake.

use std::sync::OnceLock;
use std::time::Instant;

use gpui::{App, WindowId};

use super::layer_of;
use super::sim::rules::shake_supported;

/// Milliseconds on a clock that only goes forward (the shake's speed is measured on it).
pub fn now_ms() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}

/// The window's origin and size, from `observe_window_bounds`.
pub fn moved(window: WindowId, origin: (f32, f32), size: (f32, f32), t_ms: f64, cx: &mut App) {
    let compositor = cx.compositor_name();
    moved_with(compositor, window, origin, size, t_ms, cx);
}

/// [`moved`] on a session of `compositor` (tests name one).
pub fn moved_with(
    compositor: &str,
    window: WindowId,
    origin: (f32, f32),
    size: (f32, f32),
    t_ms: f64,
    cx: &mut App,
) {
    if !shake_supported(compositor) {
        return;
    }
    if let Some(layer) = layer_of(window, cx) {
        layer.update(cx, |l, cx| l.window_moved(origin, size, t_ms, cx));
    }
}
