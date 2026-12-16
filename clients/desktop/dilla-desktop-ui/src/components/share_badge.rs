//! `ShareBadge`: a screen share tile's quality (`1080p60`, `1080p60 · now 720p15`), in the pill a tile's caption is
//! drawn in (CallTile.css `[data-stage] .d-call-tile__caption` and the focused tile's caption): the tile scrim, the
//! caption's height, padding and radius, a line of JetBrains Mono. It has no colour of its own, takes no focus and is
//! not a node of the accessibility tree: the tile's accessible name says it.

use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, RenderOnce, Styled, Window, div, px,
};

use crate::text::{line, root_line_height};
use crate::tokens::{color, font, radius, text};

/// The tile a badge sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeLook {
    /// A grid or film-strip tile, and a DM call card: the 22px caption chip, 7px in, `--scrim-caption`.
    Tile,
    /// The focused (or full-screen) tile: its 24px caption, 8px in, `--scrim-tile`.
    Focused,
}

/// A tile's caption chip, as CallTile.css draws it: its height, side padding, text size, radius and scrim.
struct Chip {
    h: f32,
    pad_x: f32,
    size: gpui::Pixels,
    radius: gpui::Pixels,
    scrim: gpui::Hsla,
}

fn chip(look: BadgeLook) -> Chip {
    match look {
        BadgeLook::Tile => Chip {
            h: 22.0,
            pad_x: 7.0,
            size: text::XS,
            radius: radius::ROW,
            scrim: color::SCRIM_CAPTION,
        },
        BadgeLook::Focused => Chip {
            h: 24.0,
            pad_x: 8.0,
            size: text::BTN,
            radius: radius::MD,
            scrim: color::SCRIM_TILE,
        },
    }
}

/// See the module docs.
#[derive(IntoElement)]
pub struct ShareBadge {
    /// The test handle on the drawn badge (`debug_selector`).
    id: String,
    text: String,
    look: BadgeLook,
}

impl ShareBadge {
    pub fn new(id: impl Into<String>, text: impl Into<String>, look: BadgeLook) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            look,
        }
    }
}

impl RenderOnce for ShareBadge {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let c = chip(self.look);
        let selector = self.id;
        div()
            .debug_selector(move || selector.clone())
            .flex_none()
            .flex()
            .items_center()
            .h(px(c.h))
            .px(px(c.pad_x))
            .rounded(c.radius)
            .bg(c.scrim)
            .child(
                line(self.text, c.size, root_line_height(c.size), color::FG_2)
                    .weight(font::WEIGHT_BODY),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{BadgeLook, chip};
    use crate::tokens::color;

    /// The badge takes the caption's chip: no colour of its own.
    #[test]
    fn the_badge_is_the_captions_chip() {
        assert_eq!(chip(BadgeLook::Tile).h, 22.0);
        assert_eq!(chip(BadgeLook::Tile).scrim, color::SCRIM_CAPTION);
        assert_eq!(chip(BadgeLook::Focused).h, 24.0);
        assert_eq!(chip(BadgeLook::Focused).scrim, color::SCRIM_TILE);
    }
}
