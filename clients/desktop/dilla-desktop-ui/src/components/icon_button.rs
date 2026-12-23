//! `IconButton` (packages/ui/src/IconButton): a square icon control, 26, 28, 32, 40 or 44px, with a tooltip that names it.
//! A toggle draws the accent glyph and a 2px bar under it (R27), never colour alone.

use gpui::{
    App, ClickEvent, ElementId, Hsla, InteractiveElement, IntoElement, ParentElement, Pixels,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use super::button::ClickHandler;
use super::tooltip::{SHOW_DELAY, tooltip};
use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::{OPACITY_DISABLED, focus_ring};
use crate::tokens::{color, radius, settings, stats};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IconButtonSize {
    /// The connection statistics header's Copy and Close (`stats::ICON_BUTTON`).
    S26,
    S28,
    /// A settings row's icon button (METRICS.md): 30px with a 14px glyph.
    S30,
    #[default]
    S32,
    S40,
    S44,
}

impl IconButtonSize {
    /// The box in CSS px.
    pub fn side(self) -> Pixels {
        match self {
            Self::S26 => stats::ICON_BUTTON,
            Self::S28 => px(28.0),
            Self::S30 => settings::ICON_BUTTON,
            Self::S32 => px(32.0),
            Self::S40 => px(40.0),
            Self::S44 => px(44.0),
        }
    }

    /// The glyph (`GLYPH` in IconButton.tsx).
    pub fn glyph(self) -> Pixels {
        match self {
            Self::S26 => stats::ICON_BUTTON_GLYPH,
            Self::S28 => px(15.0),
            Self::S30 => settings::ICON_BUTTON_GLYPH,
            Self::S32 => px(18.0),
            Self::S40 | Self::S44 => px(20.0),
        }
    }
}

#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    icon: IconName,
    label: SharedString,
    size: IconButtonSize,
    pressed: Option<bool>,
    pressed_mark: bool,
    keys: Vec<String>,
    tooltip: bool,
    disabled: bool,
    danger: bool,
    danger_hover: bool,
    tab_stop: bool,
    on_click: Option<ClickHandler>,
}

impl IconButton {
    pub fn new(id: impl Into<ElementId>, icon: IconName, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            icon,
            label: label.into(),
            size: IconButtonSize::S32,
            pressed: None,
            pressed_mark: true,
            keys: Vec::new(),
            tooltip: true,
            disabled: false,
            danger: false,
            danger_hover: false,
            tab_stop: true,
            on_click: None,
        }
    }

    pub fn size(mut self, size: IconButtonSize) -> Self {
        self.size = size;
        self
    }

    /// Makes the button a toggle.
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = Some(pressed);
        self
    }

    /// Whether a pressed toggle draws its 2px accent bar under the glyph (the default). The voice panel's noise button
    /// turns it off: its pressed state is the accent glyph alone (voice panel spec: "no fill"); it still reports pressed
    /// to a reader.
    pub fn pressed_mark(mut self, mark: bool) -> Self {
        self.pressed_mark = mark;
        self
    }

    /// The chord shown in the tooltip.
    pub fn keys(mut self, keys: &[&str]) -> Self {
        self.keys = keys.iter().map(|k| (*k).to_owned()).collect();
        self
    }

    /// False for a control whose label is visible beside it.
    pub fn tooltip(mut self, tooltip: bool) -> Self {
        self.tooltip = tooltip;
        self
    }

    /// A leave (VoiceDock.css `.d-voice-dock__leave`): the `--danger` glyph, the `--danger` fill under the pointer.
    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }

    /// A delete button in a settings row: `--fg-2` at rest, `--danger` on `--danger-soft` under the pointer.
    pub fn danger_hover(mut self) -> Self {
        self.danger_hover = true;
        self
    }

    /// Whether Tab reaches the button (the default). A hover toolbar that is not shown turns it off, so the keyboard
    /// walks past it until its row holds the focus; a press still works.
    pub fn tab_stop(mut self, tab_stop: bool) -> Self {
        self.tab_stop = tab_stop;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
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

/// The fill and text colour under the pointer: a settings-row delete `--danger` on `--danger-soft`, a leave
/// `--danger-ink` on `--danger`, any other button `--fg` on `--hover`.
fn hover_colors(danger: bool, danger_hover: bool) -> (Hsla, Hsla) {
    if danger_hover {
        (color::DANGER_SOFT, color::DANGER)
    } else if danger {
        (color::DANGER, color::DANGER_INK)
    } else {
        (color::HOVER, color::FG)
    }
}

/// The hover group every icon button marks itself with, so its glyph turns with its fill: GPUI paints an svg only in
/// its own colour, so the button's hover text colour never reaches the glyph.
const GROUP: &str = "icon-button";

/// The glyph: always its rest colour (an svg without one paints nothing: the voice panel's leave vanished at rest and
/// showed a plain red square under the pointer, 2026-12-23), and the hover's text colour while the pointer is over an
/// enabled button.
fn glyph(icon: IconName, size: Pixels, rest: Hsla, hover: Option<Hsla>) -> Icon {
    let glyph = Icon::new(icon).size(size).color(rest);
    match hover {
        Some(color) => glyph.group_hover_color(GROUP, color),
        None => glyph,
    }
}

/// The glyph's colour under the pointer: the hover's text colour for the two danger kinds, whose fill turns (a leave
/// `--danger-ink` on `--danger`, a settings delete `--danger` on `--danger-soft`); none for any other button or a disabled
/// one, whose glyph keeps its rest colour as before, so a pressed toggle keeps its accent under the pointer (the noise
/// button shows its state by that alone).
fn hover_glyph(danger: bool, danger_hover: bool, disabled: bool) -> Option<Hsla> {
    ((danger || danger_hover) && !disabled).then(|| hover_colors(danger, danger_hover).1)
}

impl RenderOnce for IconButton {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let pressed = self.pressed == Some(true);
        let (danger, danger_hover) = (self.danger, self.danger_hover);
        let fg = if pressed {
            color::ACCENT
        } else if self.danger {
            color::DANGER
        } else {
            color::FG_2
        };
        let mut button = div()
            .id(self.id)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(self.size.side())
            .rounded(radius::MD)
            .text_color(fg)
            .a11y(Role::Button, self.label.clone())
            .group(GROUP)
            .child(glyph(
                self.icon,
                self.size.glyph(),
                fg,
                hover_glyph(danger, danger_hover, self.disabled),
            ));
        if let Some(on) = self.pressed {
            button = button.toggled(on);
        }
        if !self.keys.is_empty() {
            button = button.aria_keyshortcuts(self.keys.join(" "));
        }
        if pressed && self.pressed_mark {
            button = button.child(
                div()
                    .debug_selector(|| "icon-button-pressed-mark".to_owned())
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(2.0))
                    .bg(color::ACCENT),
            );
        }
        if self.disabled {
            return button
                .opacity(OPACITY_DISABLED)
                .cursor_not_allowed()
                .node_props(|n| n.set_disabled());
        }
        let refs: Vec<&str> = self.keys.iter().map(String::as_str).collect();
        let mut button = button
            .cursor_pointer()
            .hover(move |s| {
                let (bg, fg) = hover_colors(danger, danger_hover);
                s.bg(bg).text_color(fg)
            })
            .focus_visible(|s| s.shadow(focus_ring()));
        if self.tab_stop {
            button = button.tab_index(0);
        }
        if self.tooltip {
            button = button
                .tooltip(tooltip(self.label, &refs))
                .tooltip_show_delay(SHOW_DELAY);
        }
        match self.on_click {
            Some(handler) => button.on_click(handler),
            None => button,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_glyphs_match_icon_button_tsx() {
        let sizes = [
            (IconButtonSize::S28, 28.0, 15.0),
            (IconButtonSize::S30, 30.0, 14.0),
            (IconButtonSize::S32, 32.0, 18.0),
            (IconButtonSize::S40, 40.0, 20.0),
            (IconButtonSize::S44, 44.0, 20.0),
        ];
        for (size, side, glyph) in sizes {
            assert_eq!((size.side(), size.glyph()), (px(side), px(glyph)));
        }
    }

    /// Connection statistics (2026-12-18): the popover header's Copy and Close are 26px with a 14px glyph.
    #[test]
    fn s26_is_26_square_with_a_14_glyph() {
        assert_eq!(IconButtonSize::S26.side(), px(26.0));
        assert_eq!(IconButtonSize::S26.glyph(), px(14.0));
    }

    /// A pressed toggle draws its 2px bar unless `pressed_mark(false)` drops it; an unpressed one draws none.
    #[gpui::test]
    fn pressed_mark_false_drops_the_bar(cx: &mut gpui::TestAppContext) {
        use gpui::{Context, Render};
        struct Host(bool, bool);
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().child(
                    IconButton::new("b", IconName::Video, "camera")
                        .pressed(self.0)
                        .pressed_mark(self.1),
                )
            }
        }
        for (pressed, mark, drawn) in [
            (true, true, true),
            (true, false, false),
            (false, true, false),
        ] {
            let (_, vcx) = cx.add_window_view(move |_, _| Host(pressed, mark));
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            assert_eq!(
                vcx.debug_bounds("icon-button-pressed-mark").is_some(),
                drawn,
                "pressed {pressed}, mark {mark}"
            );
        }
    }

    /// 2026-12-22/23 (Jonas): the voice panel's leave was a plain red square under the pointer, then not drawn at all.
    /// Every kind's glyph paints (an svg without its own colour draws nothing), and its hover colour differs from the
    /// hover fill.
    #[test]
    fn a_glyph_always_paints_and_never_matches_its_hover_fill() {
        for (danger, danger_hover) in [(false, false), (true, false), (false, true)] {
            let (bg, fg) = hover_colors(danger, danger_hover);
            assert_ne!(bg, fg, "danger {danger}, danger_hover {danger_hover}");
            let rest = if danger { color::DANGER } else { color::FG_2 };
            assert!(
                glyph(IconName::PhoneOff, px(16.0), rest, Some(fg)).paints(),
                "danger {danger}, danger_hover {danger_hover}"
            );
            assert!(glyph(IconName::PhoneOff, px(16.0), rest, None).paints());
        }
        // The danger kinds turn under the pointer; any other glyph (a pressed toggle's accent) and a disabled one keep
        // their rest colour.
        assert_eq!(hover_glyph(true, false, false), Some(color::DANGER_INK));
        assert_eq!(hover_glyph(false, true, false), Some(color::DANGER));
        assert_eq!(hover_glyph(false, false, false), None);
        assert_eq!(hover_glyph(true, false, true), None);
    }
}
