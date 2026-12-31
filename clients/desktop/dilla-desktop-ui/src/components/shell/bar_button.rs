//! The channel header's action button (ChannelHeader.css `.d-channel-header__actions .d-btn`): 28px high, an icon and a
//! label in `--fg-2` at 11px with gap 6px and padding 0 8px; hovered it brightens to `--fg` (no fill); while its aside is
//! open (pressed) it is `--accent` on `--accent-soft`, with no `[x]` mark. The shared `Button` draws a mark and a solid
//! accent fill for a pressed toggle, so the header has its own.

use gpui::{
    App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement, Pixels, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div,
};

use crate::a11y::{Accessible, Role};
use crate::components::button::ClickHandler;
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::focus_ring;
use crate::text::line;
use crate::tokens::{color, font, radius, text};

const HEIGHT: f32 = 28.0;
const PAD: f32 = 8.0;
const GAP: f32 = 6.0;
const GLYPH: f32 = 14.0;
const DOT: f32 = 6.0;
/// The warning's triangle (board E1).
const WARNING: f32 = 12.0;
/// The dot stands this much closer than the gap.
const DOT_CLOSER: f32 = 2.0;

#[derive(IntoElement)]
pub struct BarButton {
    id: ElementId,
    label: SharedString,
    icon: IconName,
    pressed: bool,
    on_click: Option<ClickHandler>,
    /// The accessible name when the shown label is not one (the members button shows only its count).
    a11y_label: Option<SharedString>,
    /// The handle a caller keeps to give the button the focus again (closing the pane it opened).
    focus: Option<gpui::FocusHandle>,
    /// Something behind the button is new.
    dot: bool,
    warns: bool,
}

impl BarButton {
    pub fn new(id: impl Into<ElementId>, icon: IconName, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon,
            pressed: false,
            on_click: None,
            a11y_label: None,
            focus: None,
            dot: false,
            warns: false,
        }
    }

    /// Draws a small triangle at the end, after the dot. It says nothing by itself: the name has to.
    pub fn warns(mut self, warns: bool) -> Self {
        self.warns = warns;
        self
    }

    /// Draws a dot at the end. It says nothing by itself: the name has to.
    pub fn dot(mut self, dot: bool) -> Self {
        self.dot = dot;
        self
    }

    /// The button's own focus handle, so its caller can return the focus to it.
    pub fn focus_handle(mut self, handle: &gpui::FocusHandle) -> Self {
        self.focus = Some(handle.clone());
        self
    }

    /// Names the button for a screen reader in place of its shown label.
    pub fn a11y_label(mut self, label: impl Into<SharedString>) -> Self {
        self.a11y_label = Some(label.into());
        self
    }

    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = pressed;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

/// The colours of the button: `(text, fill)`.
pub fn colours(pressed: bool) -> (gpui::Hsla, gpui::Hsla) {
    if pressed {
        (color::ACCENT, color::ACCENT_SOFT)
    } else {
        (color::FG_2, gpui::transparent_black())
    }
}

impl RenderOnce for BarButton {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let (fg, bg) = colours(self.pressed);
        let hover_fg = if self.pressed {
            color::ACCENT
        } else {
            color::FG
        };
        let base = div()
            .id(self.id)
            .a11y(
                Role::Button,
                self.a11y_label.unwrap_or_else(|| self.label.clone()),
            )
            .toggled(self.pressed)
            .flex()
            .flex_none()
            .items_center()
            .gap(Pixels::from(GAP))
            .h(Pixels::from(HEIGHT))
            .px(Pixels::from(PAD))
            .font_family(font::MONO)
            .text_color(fg)
            .bg(bg)
            .rounded(radius::MD)
            .cursor_pointer()
            .hover(move |s| s.text_color(hover_fg))
            .focus_visible(|s| s.shadow(focus_ring()))
            .child(Icon::new(self.icon).size(Pixels::from(GLYPH)).color(fg))
            .children((!self.label.is_empty()).then(|| {
                line(
                    self.label,
                    text::XS,
                    crate::text::root_line_height(text::XS),
                    fg,
                )
                .weight(font::WEIGHT_BTN)
            }))
            .children(self.dot.then(|| {
                div()
                    .debug_selector(|| "bar-button-dot".to_owned())
                    .flex_none()
                    .ml(-Pixels::from(DOT_CLOSER))
                    .size(Pixels::from(DOT))
                    .rounded_full()
                    .bg(color::ACCENT)
            }))
            .children(self.warns.then(|| {
                div()
                    .debug_selector(|| "bar-button-warning".to_owned())
                    .flex_none()
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .size(Pixels::from(WARNING))
                            .color(color::WARN),
                    )
            }));
        let base = match &self.focus {
            Some(handle) => base.track_focus(handle).tab_stop(true),
            None => base.tab_index(0),
        };
        match self.on_click {
            Some(handler) => base.on_click(handler),
            None => base,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressed_is_accent_on_accent_soft_and_rest_has_no_fill() {
        assert_eq!(colours(true), (color::ACCENT, color::ACCENT_SOFT));
        let (fg, bg) = colours(false);
        assert_eq!(fg, color::FG_2);
        assert_eq!(bg.a, 0.0);
    }
}
