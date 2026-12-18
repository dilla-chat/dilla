//! Connection statistics (2026-12-18, spec `2026-12-18-connection-stats-design.md`): the popover the voice panel's
//! signal bars open. [`model`] is what it shows, as pure functions; the drawing follows in Task 6.

pub mod model;

use dilla_desktop_ui::tokens::color;
use gpui::Hsla;

use model::Tint;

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
