//! A section's own search field (README §4, Members and Bans): the nav search's look (32 high, the 13px glyph 10 in,
//! the text 32 in, a focus ring), [`settings::SEARCH_W`] wide, named by its label. The host owns the input and reads its
//! value as it draws.

use gpui::Focusable as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, ElementId, Entity, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, Styled, Window, div, px,
};
use gpui_component::input::{Input, InputState};

use super::nav::side;
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::focus_ring;
use crate::tokens::{color, radius, settings, text};

#[derive(IntoElement)]
pub struct SettingsSearch {
    id: ElementId,
    input: Entity<InputState>,
    label: SharedString,
}

impl SettingsSearch {
    pub fn new(
        id: impl Into<ElementId>,
        input: &Entity<InputState>,
        label: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            input: input.clone(),
            label: label.into(),
        }
    }
}

impl RenderOnce for SettingsSearch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focused = self.input.focus_handle(cx).contains_focused(window, cx);
        div()
            .id(self.id)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .w(settings::SEARCH_W)
            .h(px(side::SEARCH_H))
            .pl(px(side::SEARCH_TEXT_LEFT - 1.0))
            .pr(px(side::SEARCH_PAD_RIGHT - 1.0))
            .rounded(radius::MD)
            .border_1()
            .border_color(color::EDGE)
            .bg(color::SURFACE_2)
            .when(focused, |d| d.shadow(focus_ring()))
            .child(
                div()
                    .absolute()
                    .left(px(side::SEARCH_ICON_LEFT - 1.0))
                    .top(px((side::SEARCH_H - 2.0 - side::SEARCH_ICON) / 2.0))
                    .size(px(side::SEARCH_ICON))
                    .child(
                        Icon::new(IconName::Search)
                            .size(px(side::SEARCH_ICON))
                            .color(color::FG_3),
                    ),
            )
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.input)
                        .aria_label(self.label)
                        .appearance(false)
                        .text_size(text::UI)
                        .px_0()
                        .py_0(),
                ),
            )
    }
}
