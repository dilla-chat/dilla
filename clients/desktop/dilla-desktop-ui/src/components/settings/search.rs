//! A section's own search field (README §4, Members and Bans): the nav search's look (32 high, the 13px glyph 10 in,
//! the text 32 in, a focus ring), [`settings::SEARCH_W`] wide, named by its label. The host owns the input and reads its
//! value as it draws.

use gpui::Focusable as _;
use gpui::{
    App, ElementId, Entity, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window,
    div, px,
};
use gpui_component::input::{Input, InputState};

use super::nav::{search_frame, side};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::tokens::{color, settings, text};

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
        search_frame(self.id, focused)
            .flex_none()
            .w(settings::SEARCH_W)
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
