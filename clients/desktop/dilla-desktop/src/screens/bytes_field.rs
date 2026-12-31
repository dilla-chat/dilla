//! A field of a few lines whose text has a limit in bytes: a report's note, a removal's reason. How much is used stands at
//! the right of the label, and the field's name says it.

use dilla_desktop_ui::a11y::paragraph;
use dilla_desktop_ui::components::text_field::{Frame, TextField};
use dilla_desktop_ui::text::{line, root_line_height};
use dilla_desktop_ui::tokens::text;
use gpui::{
    App, Entity, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div,
};
use gpui_component::input::TextareaState;

#[derive(IntoElement)]
pub struct BytesField {
    pub id: SharedString,
    pub label: &'static str,
    /// What a screen reader calls the field, with the count.
    pub named: String,
    pub field: Entity<TextareaState>,
    /// How much is used or left; empty while nothing is said of it.
    pub count: String,
    /// The colour of the count: red for a text that is too long.
    pub tone: gpui::Hsla,
    /// The count is not in the field's name: a reader finds it beside the field.
    pub read: bool,
    pub height: f32,
}

impl BytesField {
    /// 13 on 19, with 8 above and below.
    pub const LINE: f32 = 19.0;
    pub const PAD_Y: f32 = 8.0;
    /// The heights of one line and of two, in the field's edge.
    pub const ONE_LINE: f32 = 38.0;
    pub const TWO_LINES: f32 = 58.0;
}

impl RenderOnce for BytesField {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let drawn = line(
            self.count.clone(),
            text::XS,
            root_line_height(text::XS),
            self.tone,
        );
        let count = if self.read && !self.count.is_empty() {
            paragraph(self.count, drawn).into_any_element()
        } else {
            drawn.into_any_element()
        };
        div()
            .relative()
            .w_full()
            .child(
                TextField::multiline(self.id, self.label, &self.field)
                    .named(self.named)
                    .frame(Frame {
                        height: self.height,
                        pad_y: Self::PAD_Y,
                        line: Self::LINE,
                    }),
            )
            .child(div().absolute().top_0().right_0().child(count))
    }
}
