//! `ShareBadge`: a screen share tile's quality (`1080p60`, `1080p60 · now 720p15`), in the pill a tile's caption is
//! drawn in (CallTile.css `[data-stage] .d-call-tile__caption` and the focused tile's caption): the tile scrim, the
//! caption's height, padding and radius, a line of JetBrains Mono. It has no colour of its own, takes no focus and is
//! not a node of the accessibility tree: the tile's accessible name says it.

use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, RenderOnce, Styled, Window, div, px,
};

use crate::text::{line, root_line_height};
use crate::tokens::{color, font, radius, text};
use crate::{Icon, IconName};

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
        // In a narrow tile (a film-strip tile, a DM card) the badge shrinks to the room it is given: its words are cut
        // at their end, so the setting stays and "· now …" goes first.
        div()
            .debug_selector(move || selector.clone())
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .h(px(c.h))
            .px(px(c.pad_x))
            .rounded(c.radius)
            .bg(c.scrim)
            .child(
                div().min_w_0().overflow_hidden().child(
                    line(self.text, c.size, root_line_height(c.size), color::FG_2)
                        .weight(font::WEIGHT_BODY)
                        .ellipsis(),
                ),
            )
    }
}

/// The eye's size in a [`WatchCount`]: the caption's glyph (CallTile.css's 12px), 13px on the focused tile's chip.
fn eye(look: BadgeLook) -> f32 {
    match look {
        BadgeLook::Tile => 12.0,
        BadgeLook::Focused => 13.0,
    }
}

/// The gap between the eye and its count, and between a [`WatchCount`] and the badge beside it.
pub const WATCH_GAP: f32 = 4.0;

/// `WatchCount`: how many people watch a screen share (share quality badge Task 3), an eye and the count in the badge's
/// chip ([`ShareBadge`]'s, beside it). It has no colour of its own. A ghost ([`WatchCount::ghost`]) is laid out but not
/// painted: the room the drawn count takes, kept where the count itself is drawn by another layer.
#[derive(IntoElement)]
pub struct WatchCount {
    id: String,
    count: usize,
    look: BadgeLook,
    ghost: bool,
}

impl WatchCount {
    pub fn new(id: impl Into<String>, count: usize, look: BadgeLook) -> Self {
        Self {
            id: id.into(),
            count,
            look,
            ghost: false,
        }
    }

    /// Laid out, never painted.
    pub fn ghost(mut self) -> Self {
        self.ghost = true;
        self
    }
}

impl RenderOnce for WatchCount {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let c = chip(self.look);
        let selector = self.id;
        let root = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(WATCH_GAP))
            .h(px(c.h))
            .px(px(c.pad_x))
            .rounded(c.radius);
        let number = line(
            self.count.to_string(),
            c.size,
            root_line_height(c.size),
            color::FG_2,
        )
        .weight(font::WEIGHT_BODY);
        if self.ghost {
            // Fix round 1: an empty box of the count's measured width. Hidden (`visibility: hidden`): its children are
            // laid out, so it takes their room, and gpui paints nothing inside it.
            return root
                .invisible()
                .child(div().size(px(eye(self.look))))
                .child(number);
        }
        root.debug_selector(move || selector.clone())
            .bg(c.scrim)
            .child(
                Icon::new(IconName::Eye)
                    .size(px(eye(self.look)))
                    .color(color::FG_2),
            )
            .child(number)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{
        Context, InteractiveElement, IntoElement, ParentElement, Render, Styled, Window, div, px,
    };

    use super::{BadgeLook, ShareBadge, chip, eye};
    use crate::tokens::color;

    /// Task 2 follow-up: a badge in a narrow row (a film-strip tile, a DM card) keeps inside it, its words cut; in a
    /// wide one it takes its words' width.
    #[gpui::test]
    fn a_badge_keeps_inside_a_narrow_tile(cx: &mut gpui::TestAppContext) {
        struct Host(f32);
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .p(px(10.0))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .w(px(self.0))
                            .child(ShareBadge::new(
                                "badge",
                                "1080p60 · now 720p15",
                                BadgeLook::Tile,
                            )),
                    )
            }
        }
        let width = |cx: &mut gpui::TestAppContext, row: f32| {
            let (_, vcx) = cx.add_window_view(move |_, _| Host(row));
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            f32::from(vcx.debug_bounds("badge").expect("the badge").size.width)
        };
        let wide = width(cx, 400.0);
        assert!(wide > 80.0 && wide < 400.0, "its words' width: {wide}");
        assert_eq!(width(cx, 80.0), 80.0, "cut to the row");
    }

    /// Fix round 1: the ghost is the drawn count's box, the same width, and paints nothing of its own (hidden).
    #[gpui::test]
    fn the_ghost_keeps_the_count_s_room(cx: &mut gpui::TestAppContext) {
        use super::WatchCount;
        struct Host;
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .p(px(10.0))
                    .flex()
                    .child(WatchCount::new("drawn", 12, BadgeLook::Tile))
                    .child(
                        div()
                            .debug_selector(|| "ghost".into())
                            .child(WatchCount::new("ghost-count", 12, BadgeLook::Tile).ghost()),
                    )
            }
        }
        let (_, vcx) = cx.add_window_view(|_, _| Host);
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let drawn = vcx.debug_bounds("drawn").expect("the count");
        let ghost = vcx.debug_bounds("ghost").expect("the ghost");
        assert_eq!(ghost.size.width, drawn.size.width);
        assert!(
            vcx.debug_bounds("ghost-count").is_none(),
            "the ghost names no drawn count"
        );
    }

    /// The watch count takes the badge's chip, and the caption's glyph size.
    #[test]
    fn the_watch_count_is_the_badges_chip() {
        assert_eq!(eye(BadgeLook::Tile), 12.0);
        assert_eq!(eye(BadgeLook::Focused), 13.0);
    }

    /// The badge takes the caption's chip: no colour of its own.
    #[test]
    fn the_badge_is_the_captions_chip() {
        assert_eq!(chip(BadgeLook::Tile).h, 22.0);
        assert_eq!(chip(BadgeLook::Tile).scrim, color::SCRIM_CAPTION);
        assert_eq!(chip(BadgeLook::Focused).h, 24.0);
        assert_eq!(chip(BadgeLook::Focused).scrim, color::SCRIM_TILE);
    }
}
