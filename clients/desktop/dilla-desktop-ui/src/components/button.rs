//! `Button` (packages/ui/src/Button): 32px (22px small) tall, 1px control edge, radius `md`, four variants, a toggle mark.

use gpui::{
    App, ClickEvent, ElementId, FocusHandle, Hsla, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::{OPACITY_DISABLED, focus_ring};
use crate::text::line;
use crate::tokens::{color, font, radius, settings, text};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonVariant {
    #[default]
    Default,
    Accent,
    Danger,
    Ghost,
    /// A dialog's confirm that is neither the accent nor destructive (a confirmation settings asks, Task 21): filled
    /// `--surface-hi`, `--fg`, bold.
    Neutral,
    /// A dialog's action that is not the one it asks for: `--fg` with an edge and no fill.
    Outline,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonSize {
    Sm,
    #[default]
    Md,
    /// In a bar (ChannelHeader.css `.d-channel-header__actions .d-btn`): 28px, 8px across, a 6px gap, `--text-xs`, no
    /// border.
    Bar,
    /// A dialog's footer button (`Dialog.css`): 34px, 14px across (16px for the accent and danger action), `--text-ui`,
    /// no edge, radius `--r-seg`; the action is filled and bold, Cancel is `--fg-chip` on nothing.
    Dialog,
    /// A panel's accent action (`InvitePanel.css` `.d-invite-panel__primary`, Make invite link and Copy): 36px, 14px
    /// across, a 6px gap, `--text-ui` at the display weight, no edge, radius `--r-seg`, a 13px icon.
    Panel,
    /// A list row's small action (`.d-invite-panel__revoke`): 28px of content in its 1px edge, 10px across, `--text-xs` at
    /// the body weight, radius `md`; a danger one is edged in `--danger-edge`.
    Row,
    /// A settings row's button (METRICS.md Buttons): 30px, 12px across, `--text-btn`, a 13px icon and a 7px gap, radius
    /// `md`. Its default is `--surface-2` on `--hairline-2` (hover `--surface-hi`), its ghost `--fg-strong` (hover
    /// `--surface-hi`). The existing `Row` is the invite list's smaller action and stays as it is.
    SettingsRow,
}

/// How wide a [`ButtonSize::SettingsRow`] button with `label` alone is drawn: for a caller that wraps text beside it.
pub(crate) fn settings_row_width(label: &str) -> f32 {
    let border = 2.0;
    crate::text::text_advance(label, f32::from(crate::tokens::text::BTN))
        + 2.0 * f32::from(crate::tokens::settings::BUTTON_PAD_X)
        + border
}

/// The colours of one state, resolved from the variant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Palette {
    pub fg: Hsla,
    pub bg: Hsla,
    pub border: Hsla,
    pub hover_fg: Hsla,
    pub hover_bg: Hsla,
}

/// `Button.css`: default is transparent with `--control-edge`; accent fills with `--accent` (hover `--accent-2`); danger is
/// `--danger` on `--danger-border` (hover `--danger-soft`); ghost is `--fg-2` with no edge (hover `--fg` on `--hover`).
/// A pressed toggle is the accent fill. A disabled accent button is an outline in `--fg-3`.
pub(crate) fn palette(variant: ButtonVariant, pressed: bool, disabled: bool) -> Palette {
    let clear = gpui::transparent_black();
    if pressed {
        return Palette {
            fg: color::ACCENT_INK,
            bg: color::ACCENT,
            border: color::ACCENT,
            hover_fg: color::ACCENT_INK,
            hover_bg: color::ACCENT,
        };
    }
    match variant {
        ButtonVariant::Default | ButtonVariant::Neutral | ButtonVariant::Outline => Palette {
            fg: color::FG,
            bg: clear,
            border: color::CONTROL_EDGE,
            hover_fg: color::FG,
            hover_bg: color::HOVER,
        },
        ButtonVariant::Accent if disabled => Palette {
            fg: color::FG_3,
            bg: clear,
            border: color::HAIRLINE,
            hover_fg: color::FG_3,
            hover_bg: clear,
        },
        ButtonVariant::Accent => Palette {
            fg: color::ACCENT_INK,
            bg: color::ACCENT,
            border: color::ACCENT,
            hover_fg: color::ACCENT_INK,
            hover_bg: color::ACCENT_2,
        },
        ButtonVariant::Danger => Palette {
            fg: color::DANGER,
            bg: clear,
            border: color::DANGER_BORDER,
            hover_fg: color::DANGER,
            hover_bg: color::DANGER_SOFT,
        },
        ButtonVariant::Ghost => Palette {
            fg: color::FG_2,
            bg: clear,
            border: clear,
            hover_fg: color::FG,
            hover_bg: color::HOVER,
        },
    }
}

/// `Dialog.css`'s footer buttons: Cancel (ghost) is `--fg-chip` over the hover fill; the action is the accent fill, or for
/// danger `--danger` with `--danger-ink` text (hover `--danger-hover`); a disabled danger action is `--fg-3` on nothing.
pub(crate) fn dialog_palette(variant: ButtonVariant, disabled: bool) -> Palette {
    let clear = gpui::transparent_black();
    match variant {
        ButtonVariant::Neutral => Palette {
            fg: color::FG,
            bg: color::SURFACE_HI,
            border: clear,
            hover_fg: color::FG,
            hover_bg: color::HOVER_HI,
        },
        ButtonVariant::Outline => Palette {
            fg: color::FG,
            bg: clear,
            border: color::EDGE,
            hover_fg: color::FG,
            hover_bg: color::HOVER,
        },
        ButtonVariant::Ghost | ButtonVariant::Default => Palette {
            fg: color::FG_CHIP,
            bg: clear,
            border: clear,
            hover_fg: color::FG_CHIP,
            hover_bg: color::HOVER,
        },
        ButtonVariant::Danger if disabled => Palette {
            fg: color::FG_3,
            bg: clear,
            border: color::HAIRLINE,
            hover_fg: color::FG_3,
            hover_bg: clear,
        },
        ButtonVariant::Danger => Palette {
            fg: color::DANGER_INK,
            bg: color::DANGER,
            border: color::DANGER,
            hover_fg: color::DANGER_INK,
            hover_bg: color::DANGER_HOVER,
        },
        ButtonVariant::Accent => palette(ButtonVariant::Accent, false, disabled),
    }
}

/// The settings row button's colours (METRICS.md): default `--surface-2` on `--hairline-2`, hover `--surface-hi`; ghost
/// `--fg-strong`, hover `--surface-hi`; accent and danger as everywhere.
pub(crate) fn settings_palette(variant: ButtonVariant, pressed: bool, disabled: bool) -> Palette {
    let base = palette(variant, pressed, disabled);
    if pressed {
        return base;
    }
    match variant {
        ButtonVariant::Default => Palette {
            fg: color::FG,
            bg: color::SURFACE_2,
            border: color::HAIRLINE_2,
            hover_fg: color::FG,
            hover_bg: color::SURFACE_HI,
        },
        ButtonVariant::Ghost => Palette {
            fg: color::FG_STRONG,
            hover_fg: color::FG_STRONG,
            hover_bg: color::SURFACE_HI,
            ..base
        },
        _ => base,
    }
}

pub(crate) type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    icon: Option<IconName>,
    variant: ButtonVariant,
    size: ButtonSize,
    key_hint: Option<SharedString>,
    pressed: Option<bool>,
    expanded: Option<bool>,
    disabled: bool,
    blocked: bool,
    on_click: Option<ClickHandler>,
    focus: Option<FocusHandle>,
    /// The accessible name when the visible label alone does not tell the button apart (`aria-label`).
    name: Option<SharedString>,
    /// `aria-description`.
    description: Option<SharedString>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            variant: ButtonVariant::Default,
            size: ButtonSize::Md,
            key_hint: None,
            pressed: None,
            expanded: None,
            disabled: false,
            blocked: false,
            on_click: None,
            focus: None,
            name: None,
            description: None,
        }
    }

    /// `aria-label`: the name a screen reader reads instead of the visible label (one of many "Revoke" buttons says
    /// which link it revokes).
    pub fn a11y_name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// What a screen reader says after the name: why the button is blocked.
    pub fn described(mut self, text: impl Into<SharedString>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// `aria-disabled="true"`: the button draws at 0.4 opacity in its own colours (not the `:disabled` palette) and stays a
    /// focusable, clickable control, so a press can say why it is blocked (a key dialog's confirm before the key is whole).
    pub fn blocked(mut self, blocked: bool) -> Self {
        self.blocked = blocked;
        self
    }

    /// Tracks `handle` as this button's focus, for a host that moves focus to it (a dialog's Cancel).
    pub fn focus_handle(mut self, handle: &FocusHandle) -> Self {
        self.focus = Some(handle.clone());
        self
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    /// An icon before the label (14px in a bar, as the header's buttons draw theirs).
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    /// A keybind shown after the label, such as `M`.
    pub fn key_hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.key_hint = Some(hint.into());
        self
    }

    /// Makes the button a toggle: pressed draws the accent fill and a `[x]` mark, not pressed `[ ]`.
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = Some(pressed);
        self
    }

    /// Makes the button a disclosure (`aria-expanded`): a chevron before the label, right when closed and down when open,
    /// and no `[ ]`/`[x]` mark, which belongs to a toggle.
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }

    /// The mark a toggle draws before its label.
    fn toggle_mark(&self) -> Option<&'static str> {
        self.pressed.map(|on| if on { "[x]" } else { "[ ]" })
    }

    /// The chevron a disclosure draws before its label.
    fn disclosure_chevron(&self) -> Option<IconName> {
        self.expanded.map(|open| {
            if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            }
        })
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

impl RenderOnce for Button {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let (chevron, mark) = (self.disclosure_chevron(), self.toggle_mark());
        let mut p = palette(self.variant, self.pressed == Some(true), self.disabled);
        let dialog = self.size == ButtonSize::Dialog;
        if dialog {
            p = dialog_palette(self.variant, self.disabled);
        }
        if self.size == ButtonSize::SettingsRow {
            p = settings_palette(self.variant, self.pressed == Some(true), self.disabled);
        }
        let (height, pad, gap, size) = match self.size {
            ButtonSize::Sm => (22.0, 7.0, 8.0, text::XS),
            ButtonSize::Md => (32.0, 12.0, 8.0, text::BTN),
            ButtonSize::Bar => (28.0, 8.0, 6.0, text::XS),
            ButtonSize::Dialog => (
                34.0,
                if matches!(
                    self.variant,
                    ButtonVariant::Accent | ButtonVariant::Danger | ButtonVariant::Neutral
                ) {
                    16.0
                } else {
                    14.0
                },
                6.0,
                text::UI,
            ),
            ButtonSize::Panel => (36.0, 14.0, 6.0, text::UI),
            ButtonSize::Row => (30.0, 10.0, 8.0, text::XS),
            ButtonSize::SettingsRow => (
                f32::from(settings::BUTTON),
                f32::from(settings::BUTTON_PAD_X),
                f32::from(settings::BUTTON_GAP),
                text::BTN,
            ),
        };
        if self.size == ButtonSize::Row && self.variant == ButtonVariant::Danger {
            p.border = color::DANGER_EDGE;
            p.hover_bg = color::DANGER_FAINT;
        }
        let mut base = div()
            .id(self.id)
            .a11y(
                Role::Button,
                self.name.clone().unwrap_or_else(|| self.label.clone()),
            )
            .flex()
            .flex_none()
            .items_center()
            .gap(px(gap))
            .h(px(height))
            .px(px(pad))
            .font_family(font::MONO)
            .text_size(size)
            .font_weight(font::WEIGHT_BTN)
            .text_color(p.fg)
            .bg(p.bg)
            .rounded(if dialog || self.size == ButtonSize::Panel {
                radius::SEG
            } else {
                radius::MD
            });
        if !matches!(
            self.size,
            ButtonSize::Bar | ButtonSize::Dialog | ButtonSize::Panel
        ) || (dialog && self.variant == ButtonVariant::Outline)
        {
            base = base.border_1().border_color(p.border);
        }
        if let Some(icon) = self.icon {
            let glyph = if matches!(self.size, ButtonSize::Panel | ButtonSize::SettingsRow) {
                13.0
            } else {
                14.0
            };
            base = base.child(Icon::new(icon).size(px(glyph)).color(p.fg));
        }
        if let Some(text) = self.description {
            base = base.aria_description(text);
        }
        if let Some(on) = self.pressed {
            base = base.toggled(on);
        }
        if let Some(hint) = &self.key_hint {
            base = base.aria_keyshortcuts(hint.clone());
        }
        if let Some(open) = self.expanded {
            base = base.aria_expanded(open);
        }
        if let Some(chevron) = chevron {
            base = base.child(Icon::new(chevron).size(px(14.0)).color(p.fg));
        }
        if let Some(mark) = mark {
            base = base.child(div().child(mark));
        }
        let weight = if (dialog
            && matches!(
                self.variant,
                ButtonVariant::Accent | ButtonVariant::Danger | ButtonVariant::Neutral
            ))
            || self.size == ButtonSize::Panel
        {
            font::WEIGHT_DISPLAY
        } else if self.size == ButtonSize::SettingsRow && self.variant == ButtonVariant::Accent {
            font::WEIGHT_LABEL
        } else if self.size == ButtonSize::Row {
            font::WEIGHT_BODY
        } else {
            font::WEIGHT_BTN
        };
        base = base.child(
            line(self.label, size, crate::text::root_line_height(size), p.fg).weight(weight),
        );
        if let Some(hint) = self.key_hint {
            base = base.child(
                div()
                    .px(px(4.0))
                    .text_size(text::MICRO)
                    .border_1()
                    .border_b_2()
                    .border_color(p.fg)
                    .rounded(radius::SM)
                    .child(hint),
            );
        }
        if self.disabled {
            return base
                .opacity(OPACITY_DISABLED)
                .cursor_not_allowed()
                .node_props(|n| n.set_disabled());
        }
        if self.blocked {
            // `aria-disabled="true"`: announced as unavailable, still focusable so a press can say why.
            base = base
                .opacity(OPACITY_DISABLED)
                .node_props(|n| n.set_disabled());
        }
        // Focusable, with the accent focus ring (`.d-root :focus-visible`); Enter and Space click it, as GPUI does for any
        // focused element with a click handler.
        base = match &self.focus {
            Some(handle) => base.track_focus(handle).tab_stop(true),
            None => base.tab_index(0),
        };
        base = base
            .cursor_pointer()
            .hover(move |s| s.bg(p.hover_bg).text_color(p.hover_fg))
            .focus_visible(|s| s.shadow(focus_ring()));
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
    fn variants_draw_the_css_colours() {
        let accent = palette(ButtonVariant::Accent, false, false);
        assert_eq!(
            (accent.bg, accent.fg, accent.hover_bg),
            (color::ACCENT, color::ACCENT_INK, color::ACCENT_2)
        );
        let danger = palette(ButtonVariant::Danger, false, false);
        assert_eq!(
            (danger.fg, danger.border, danger.hover_bg),
            (color::DANGER, color::DANGER_BORDER, color::DANGER_SOFT)
        );
        let ghost = palette(ButtonVariant::Ghost, false, false);
        assert_eq!((ghost.fg, ghost.hover_fg), (color::FG_2, color::FG));
        assert_eq!(
            palette(ButtonVariant::Default, false, false).border,
            color::CONTROL_EDGE
        );
    }

    #[test]
    fn pressed_is_the_accent_fill_and_a_disabled_accent_is_an_outline() {
        assert_eq!(palette(ButtonVariant::Ghost, true, false).bg, color::ACCENT);
        let off = palette(ButtonVariant::Accent, false, true);
        assert_eq!((off.fg, off.border), (color::FG_3, color::HAIRLINE));
        assert_eq!(off.bg.a, 0.0);
    }

    #[test]
    fn expanded_is_a_disclosure_with_a_chevron_and_never_a_toggle_mark() {
        let toggle = Button::new("t", "T").pressed(true);
        assert_eq!(toggle.toggle_mark(), Some("[x]"));
        assert_eq!(toggle.disclosure_chevron(), None);
        let open = Button::new("o", "O").expanded(true);
        assert_eq!(open.toggle_mark(), None, "no [ ] or [x] on a disclosure");
        assert_eq!(open.disclosure_chevron(), Some(IconName::ChevronDown));
        let shut = Button::new("s", "S").expanded(false);
        assert_eq!(shut.toggle_mark(), None);
        assert_eq!(shut.disclosure_chevron(), Some(IconName::ChevronRight));
    }
}
