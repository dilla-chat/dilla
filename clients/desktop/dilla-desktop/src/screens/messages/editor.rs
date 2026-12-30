//! The inline editor that replaces a row's body while its message is edited (packages/ui `MessageEditor`,
//! MessageEditor.css): a bordered field (1px `--hairline-2`, 8px corners, `--surface`, 5px 12px padding, 13px text on 20px
//! lines, at most 10rem of lines), 4px below it the foot: the hint (10.5px `--fg-3`), the counter near the budget and
//! Cancel and Save. Enter saves, Shift+Enter breaks the line, Escape cancels.

use gpui::{
    AnyElement, App, Focusable as _, InteractiveElement as _, IntoElement, ParentElement, Styled,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{Enter, Textarea, TextareaState};

use dilla_desktop_ui::components::button::{Button, ButtonVariant};
use dilla_desktop_ui::text::line;
use dilla_desktop_ui::tokens::{color, font, radius, text};

use super::ui::{EDIT_MAX, MessageUi};
use crate::screens::messages::css::len;
use crate::strings::{t, tf};

const LINE: f32 = 20.0;
const PAD_Y: f32 = 5.0;
const PAD_X: f32 = 12.0;
/// `min-height: 1.875rem` and `max-height: 10rem`, both on the content box.
const MIN_FIELD: f32 = 30.0;
const MAX_FIELD: f32 = 160.0;
/// A foot button's height (`Button`'s Md size).
const FOOT: f32 = 32.0;
const GAP: f32 = 4.0;
/// The focused field's `--accent-soft` ring: `box-shadow: 0 0 0 3px`.
const FOCUS_RING: f32 = 3.0;

/// The field's height for `lines` lines of text: the content box (clamped) plus padding and the 1px edge.
pub fn field_height(lines: usize) -> f32 {
    // `box-sizing: border-box` (the 5px padding and the 1px edge are inside the 30px minimum and the 10rem maximum).
    (lines as f32 * LINE + 2.0 * PAD_Y + 2.0).clamp(MIN_FIELD, MAX_FIELD)
}

/// The width the field gives its text, for a row body `body_w` wide: less `.d-message-editor__input`'s `0.3125rem 0.75rem`
/// padding on each side (MessageEditor.css:2). The 1px edge is not taken off as well: the field's text box
/// was 2px narrower than the web's, which broke a word one line early (messages/edit-b).
pub fn content_width(body_w: f32) -> f32 {
    body_w - 2.0 * PAD_X
}

/// The editor's height: the field, the gap, the foot.
pub fn height(lines: usize) -> f32 {
    field_height(lines) + GAP + FOOT
}

/// The counter shows when at most a tenth of the budget is left (`maxLength / 10`).
pub fn counter_visible(remaining: i64) -> bool {
    remaining <= (EDIT_MAX / 10) as i64
}

/// The rows of the text being edited in a field `width` px wide (the textarea grows with its soft-wrapped lines,
/// `field-sizing: content`): each hard line takes as many rows as the pre-wrap breaks it into at its glyphs' widths.
pub fn lines_of(value: &str, width: f32) -> usize {
    let inner = content_width(width);
    dilla_desktop_ui::text::wrap(value, text::INPUT, inner)
        .len()
        .max(1)
}

/// An open editor, as it is drawn.
pub struct Open {
    pub input: gpui::Entity<TextareaState>,
    /// [`super::ui::Editing::used`].
    pub used: usize,
    /// The message was deleted: the foot says so in place of the hint, and Save is off.
    pub gone: bool,
}

/// The editor of the row `key`, `width` wide, as an element of height [`height`].
pub fn editor(
    key: &str,
    Open { input, used, gone }: &Open,
    ui: &gpui::Entity<MessageUi>,
    width: f32,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let value = input.read(cx).value();
    let lines = lines_of(&value, width);
    let used = *used as i64;
    let remaining = EDIT_MAX as i64 - used;
    let refused = *gone || value.trim().is_empty() || remaining < 0;
    // `--hairline-2`; focused, the accent edge and a 3px `--accent-soft` ring (`.d-message-editor__input:focus`).
    let focused = input.read(cx).focus_handle(cx).is_focused(window);
    let field = div()
        .w_full()
        .h(px(field_height(lines)))
        .px(px(PAD_X))
        .py(px(PAD_Y))
        .bg(color::SURFACE)
        .border_1()
        .border_color(if focused {
            color::ACCENT
        } else {
            color::HAIRLINE_2
        })
        .when(focused, |d| {
            d.shadow(dilla_desktop_ui::metrics::spread_ring(
                color::ACCENT_SOFT,
                FOCUS_RING,
            ))
        })
        .rounded(radius::LG)
        .text_size(text::INPUT)
        .line_height(px(LINE))
        .font_family(font::MONO)
        .text_color(color::FG)
        // The typed text's line boxes for the R13 mask (automation build only), over the field's text box.
        .child(crate::screens::composer::typed_text(
            div()
                .absolute()
                .left(px(PAD_X))
                .top(px(PAD_Y))
                .w(px(content_width(width)))
                .h(px(lines as f32 * LINE)),
            &value,
            LINE,
        ))
        .child(super::textarea_origin(
            // The textarea's own size sets 14px text; the field's 13px on 20px lines are set on it, which wins.
            Textarea::new(input)
                .aria_label(crate::strings::t("shell.edit.label"))
                .appearance(false)
                .text_size(text::INPUT)
                .line_height(px(LINE))
                .w(px(content_width(width) + super::TEXTAREA_WRAP_EXTRA))
                // Its own 8px above and below the lines take room in its box too, or the last line is cut.
                .h(px(
                    field_height(lines) - 2.0 * PAD_Y - 2.0 + 2.0 * super::TEXTAREA_PAD_Y
                )),
        ));
    let edit_id = |what| gpui::SharedString::from(format!("message-edit-{what}-{key}"));
    let mut foot = div()
        .flex()
        .items_center()
        .gap(len(8.))
        .h(px(FOOT))
        .child(line(
            t(if *gone {
                "shell.message.deleted"
            } else {
                "shell.edit.hint"
            }),
            text::META,
            dilla_desktop_ui::text::root_line_height(text::META),
            color::FG_3,
        ));
    if counter_visible(remaining) {
        let label = if remaining < 0 {
            tf("shell.composer.over", &[("n", &(-remaining).to_string())])
        } else {
            tf("shell.composer.remaining", &[("n", &remaining.to_string())])
        };
        let tone = if remaining < 0 {
            color::DANGER
        } else {
            color::FG_3
        };
        foot = foot.child(line(
            label,
            text::XS,
            dilla_desktop_ui::text::root_line_height(text::XS),
            tone,
        ));
    }
    let (cancel, cancelled) = (ui.clone(), key.to_owned());
    let (save, saved) = (ui.clone(), key.to_owned());
    foot = foot.child(
        div()
            .flex()
            .gap(len(8.))
            .ml_auto()
            .child(
                Button::new(edit_id("cancel"), t("shell.edit.cancel"))
                    .variant(ButtonVariant::Ghost)
                    .on_click(move |_, _, cx| {
                        cancel.update(cx, |ui, cx| ui.cancel_edit(&cancelled, cx))
                    }),
            )
            .child(
                Button::new(edit_id("save"), t("shell.edit.save"))
                    .variant(ButtonVariant::Accent)
                    .disabled(refused)
                    .on_click(move |_, _, cx| save.update(cx, |ui, cx| ui.save_edit(&saved, cx))),
            ),
    );
    let (escape, escaped) = (ui.clone(), key.to_owned());
    crate::tracked_box(
        "message-editor",
        div()
            // The textarea propagates a plain Enter so its owner can save; swallowing it stops GPUI typing "\n".
            .on_action(|_: &Enter, _, _| {})
            .on_key_down(move |event, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    escape.update(cx, |ui, cx| ui.cancel_edit(&escaped, cx));
                }
            })
            .w(px(width))
            .flex()
            .flex_col()
            .gap(px(GAP))
            .child(field)
            .child(foot),
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_field_is_30px_of_content_plus_padding_and_edge_and_grows_to_10rem() {
        assert_eq!(field_height(1), 32.0);
        assert_eq!(field_height(5), 112.0);
        assert_eq!(field_height(50), 160.0);
        assert_eq!(height(1), 32.0 + 4.0 + 32.0);
    }

    #[test]
    fn the_counter_shows_within_a_tenth_of_the_budget() {
        assert!(!counter_visible(401));
        assert!(counter_visible(400));
        assert!(counter_visible(-3));
    }

    #[test]
    fn editor_content_width() {
        // The body's width less the input's 0.75rem of padding on both sides.
        assert_eq!(content_width(400.0), 376.0);
        assert_eq!(content_width(100.0), 100.0 - 24.0);
    }

    #[test]
    fn lines_are_the_hard_breaks() {
        assert_eq!(lines_of("", 400.0), 1);
        assert_eq!(lines_of("a\nb\n", 400.0), 3);
        // 400px less the padding is 48 columns of 7.8px: a 100-character line takes three rows.
        assert_eq!(lines_of(&"x".repeat(100), 400.0), 3);
    }
}
