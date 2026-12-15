//! The voice overlay: a watch-only panel over other apps showing who is speaking (spec
//! `docs/superpowers/specs/2026-12-15-voice-overlay-design.md`).

use gpui::Global;

/// Whether this session can draw over other windows. Settings › Voice reads it: `Unavailable` carries the strings key of the
/// reason, and the switch is then off and disabled. Where no one set it, the overlay is taken to be available.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverlaySupport {
    #[default]
    Available,
    Unavailable(&'static str),
}

impl Global for OverlaySupport {}

impl OverlaySupport {
    /// The app's value, `Available` while nothing set one.
    pub fn of(cx: &gpui::App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }
}
