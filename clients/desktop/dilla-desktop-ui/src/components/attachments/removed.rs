//! What stands in a message for its files that are not shown: a slim dashed place that holds nothing. It cannot be pressed
//! or focused; the message's row says it, or the place itself while the files are being checked.

use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, div, px,
};

use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::text::line;
use crate::tokens::{color, radius, text};

pub const HEIGHT: f32 = 32.0;
const PAD_X: f32 = 12.0;
const GLYPH: f32 = 13.0;
const GAP: f32 = 8.0;
const LINE: f32 = 16.0;

/// `words` after `icon` in the dashed box, and its width: at most `max`, where the words are cut. `status`: a screen reader
/// finds it as a status. It is not read out by itself: after a start every message with files has one at once.
pub fn placeholder(
    icon: IconName,
    words: impl Into<SharedString>,
    status: bool,
    max: f32,
) -> (AnyElement, f32) {
    let words = words.into();
    let own = 2.0 + 2.0 * PAD_X + GLYPH + GAP + super::player::mono_w(&words, text::XS);
    let width = own.min(max);
    let place = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(GAP))
        .w(px(width))
        .h(px(HEIGHT))
        .px(px(PAD_X))
        .border_1()
        .border_dashed()
        .border_color(color::LINE_STRONG)
        .rounded(radius::LG)
        .child(Icon::new(icon).size(px(GLYPH)).color(color::FG_3))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(line(words.clone(), text::XS, LINE, color::FG_3).ellipsis()),
        );
    let place = if status {
        let id = gpui::ElementId::Name(words.clone());
        place.id(id).a11y(Role::Status, words).into_any_element()
    } else {
        place.into_any_element()
    };
    (place, width)
}
