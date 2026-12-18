//! Connection statistics (2026-12-18, spec `2026-12-18-connection-stats-design.md`): the popover the voice panel's
//! signal bars open. [`model`] is what it shows, as pure functions; the drawing follows in Task 6.

pub mod model;

use dilla_desktop_ui::tokens::color;
use gpui::{App, Hsla, Window, WindowId};

use model::Tint;

/// The statistics popover's state, one per window (in its [`super::VoiceUi`]). Task 7 adds its fields.
#[derive(Default)]
pub struct StatsUi {
    /// The popover is open (the bars button reads `expanded`).
    pub open: bool,
}

/// The bars' press: opens the statistics, or closes them. Task 7 gives it the open and close rules (focus, the 1 s
/// reads, exclusivity with the picker and "Your share").
pub fn toggle(w: WindowId, _window: &mut Window, cx: &mut App) {
    let ui = super::ui_mut(w, cx);
    ui.stats.open = !ui.stats.open;
    cx.refresh_windows();
}

/// Whether `w`'s statistics are open.
pub fn is_open(w: WindowId, cx: &App) -> bool {
    super::ui_of(w, cx).is_some_and(|ui| ui.stats.open)
}

/// A value's colour: the text colour, or `OK`, `WARN` or `DANGER`.
pub fn tint_color(tint: Tint) -> Hsla {
    match tint {
        Tint::Normal => color::FG,
        Tint::Ok => color::OK,
        Tint::Warn => color::WARN,
        Tint::Danger => color::DANGER,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tints_map_to_their_colours() {
        let got = [Tint::Normal, Tint::Ok, Tint::Warn, Tint::Danger].map(tint_color);
        assert_eq!(got, [color::FG, color::OK, color::WARN, color::DANGER]);
    }
}
