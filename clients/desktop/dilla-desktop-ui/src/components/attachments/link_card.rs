//! The link preview card (2026-12-16-emoji-and-link-previews-design.md § 5), beside the file card: the host, the title
//! (two lines), the description (three lines) and a square picture on the right, on a surface with a rule on its left.
//! It draws what it is given; `screens::messages::previews` cleans the text and decides which card shows. The whole
//! card is one focusable link; the composer's draft card adds a remove button.

use std::sync::Arc;

use gpui::{
    AnyElement, App, Image, InteractiveElement, IntoElement, MouseButton, ObjectFit, ParentElement,
    Pixels, Point, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use super::OnClick;
use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::focus_ring;
use crate::picture::rounded_picture;
use crate::text::{line, line_height, wrap};
use crate::tokens::{color, preview, radius, text};

/// The title shows at most this many lines, the description this many.
pub const TITLE_LINES: usize = 2;
pub const DESCRIPTION_LINES: usize = 3;
/// The card's padding and the gap between its text and its picture.
const PAD_Y: f32 = 10.0;
const PAD_X: f32 = 12.0;
const GAP: f32 = 12.0;
/// The line height of every line of the card.
const LEADING: f32 = 1.35;
/// The remove button's side.
const DISMISS: f32 = 22.0;

/// What a right-click on the card asks for: where.
pub type OnMenu = std::rc::Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App) + 'static>;

/// What the card is made of. `image` is a picture the caller has already checked (JPEG or WebP).
pub struct LinkCard {
    pub id: SharedString,
    /// The card's name for a screen reader: "Link preview: {title}, {host}".
    pub name: SharedString,
    pub host: SharedString,
    pub title: SharedString,
    pub description: SharedString,
    pub image: Option<Arc<Image>>,
    pub on_open: OnClick,
    pub on_menu: Option<OnMenu>,
    /// The draft card's remove button: its name and what it does.
    pub on_dismiss: Option<(SharedString, OnClick)>,
}

/// The width of the text column of a card with or without a picture.
fn text_width(image: bool) -> f32 {
    let w = f32::from(preview::WIDTH) - f32::from(preview::RULE) - 2.0 * PAD_X;
    if image {
        w - f32::from(preview::IMAGE) - GAP
    } else {
        w
    }
}

/// `text` broken to at most `max` lines of `size` in `width`; a longer text ends its last line with an ellipsis (the
/// last line is returned whole, for [`line`]'s own cut).
fn clamped(text_: &str, size: Pixels, width: f32, max: usize) -> Vec<String> {
    let mut lines = wrap(text_, size, width);
    if lines.len() > max {
        let rest = lines.split_off(max - 1).concat();
        lines.push(rest);
    }
    lines
}

/// How many lines the title and the description take in a card with or without a picture.
pub fn line_counts(title: &str, description: &str, image: bool) -> (usize, usize) {
    let w = text_width(image);
    let n = |t: &str, size, max| {
        if t.is_empty() {
            0
        } else {
            clamped(t, size, w, max).len()
        }
    };
    (
        n(title, text::MD, TITLE_LINES),
        n(description, text::SM, DESCRIPTION_LINES),
    )
}

/// The card's height: its padding around its text, or its picture when that is taller.
pub fn height(title: &str, description: &str, image: bool) -> f32 {
    let (t, d) = line_counts(title, description, image);
    let host = line_height(text::SM, LEADING);
    let body = host
        + t as f32 * line_height(text::MD, LEADING)
        + d as f32 * line_height(text::SM, LEADING);
    let inner = if image {
        body.max(f32::from(preview::IMAGE))
    } else {
        body
    };
    2.0 * PAD_Y + inner
}

/// The card, and its height.
pub fn link_card(card: LinkCard) -> (AnyElement, f32) {
    let has_image = card.image.is_some();
    let h = height(&card.title, &card.description, has_image);
    let w = text_width(has_image);
    let mut column = div().flex_1().min_w_0().flex().flex_col().child(
        line(
            card.host.clone(),
            text::SM,
            line_height(text::SM, LEADING),
            color::FG_3,
        )
        .ellipsis(),
    );
    for l in clamped(&card.title, text::MD, w, TITLE_LINES) {
        if !card.title.is_empty() {
            column = column.child(
                line(l, text::MD, line_height(text::MD, LEADING), color::FG_LINK).ellipsis(),
            );
        }
    }
    for l in clamped(&card.description, text::SM, w, DESCRIPTION_LINES) {
        if !card.description.is_empty() {
            column = column
                .child(line(l, text::SM, line_height(text::SM, LEADING), color::FG_2).ellipsis());
        }
    }
    let side = f32::from(preview::IMAGE);
    let probe = card.id.clone();
    let mut el = div()
        .id(gpui::ElementId::Name(card.id.clone()))
        .debug_selector(move || probe.to_string())
        .relative()
        .flex()
        .flex_none()
        .gap(px(GAP))
        .w(preview::WIDTH)
        .h(px(h))
        .py(px(PAD_Y))
        .pr(px(PAD_X))
        .pl(px(PAD_X + f32::from(preview::RULE)))
        .bg(color::SURFACE_2)
        .rounded(radius::MD)
        .overflow_hidden()
        .a11y(Role::Link, card.name.clone())
        .tab_index(0)
        .cursor_pointer()
        .focus_visible(|s| s.shadow(focus_ring()))
        // The rule down the left edge.
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(preview::RULE)
                .bg(color::HAIRLINE_2),
        )
        .child(column);
    if let Some(image) = card.image {
        el = el.child(
            div()
                .flex_none()
                .size(px(side))
                .rounded(radius::MD)
                .overflow_hidden()
                .child(rounded_picture(
                    image,
                    radius::MD,
                    px(0.0),
                    ObjectFit::Cover,
                )),
        );
    }
    let on_open = card.on_open;
    el = el.on_click(move |e, w, cx| on_open(e, w, cx));
    if let Some(menu) = card.on_menu {
        el = el.on_mouse_down(MouseButton::Right, move |e, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
            menu(e.position, window, cx);
        });
    }
    // The draft card: a group of two siblings, the link and its remove button (a button never sits inside a link).
    let Some((label, on_dismiss)) = card.on_dismiss else {
        return (el.into_any_element(), h);
    };
    let probe = format!("{}-dismiss", card.id);
    let dismiss = div()
        .id(gpui::ElementId::Name(format!("{}-dismiss", card.id).into()))
        .debug_selector(move || probe.clone())
        .absolute()
        .top(px(4.0))
        .right(px(4.0))
        .size(px(DISMISS))
        .flex()
        .items_center()
        .justify_center()
        .rounded(radius::MD)
        .bg(color::SURFACE_2)
        .a11y(Role::Button, label)
        .tab_index(0)
        .cursor_pointer()
        .hover(|s| s.bg(color::SURFACE_HI))
        .focus_visible(|s| s.shadow(focus_ring()))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |e, w, cx| {
            cx.stop_propagation();
            on_dismiss(e, w, cx);
        })
        .child(Icon::new(IconName::X).size(px(12.0)).color(color::FG_2));
    let group = div()
        .id(gpui::ElementId::Name(format!("{}-group", card.id).into()))
        .relative()
        .flex_none()
        .w(preview::WIDTH)
        .h(px(h))
        .a11y(Role::Group, card.name.clone())
        .child(el)
        .child(dismiss);
    (group.into_any_element(), h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_with_a_picture_is_at_least_as_tall_as_it() {
        let h = height("A title", "", true);
        assert!(h >= f32::from(preview::IMAGE) + 2.0 * PAD_Y);
    }

    #[test]
    fn the_title_takes_two_lines_and_the_description_three_at_most() {
        let long = "word ".repeat(200);
        assert_eq!(line_counts(&long, &long, true), (2, 3));
        assert_eq!(line_counts("short", "", false), (1, 0));
    }

    #[test]
    fn a_card_is_never_wider_than_the_token() {
        assert_eq!(f32::from(preview::WIDTH), 432.0);
        assert!(text_width(true) < text_width(false));
    }
}
