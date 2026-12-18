//! `Toggle` (packages/ui/src/Toggle): a switch for one setting. The row around it shows the visible label; with
//! `show_label` the switch shows its own label before the knob. A disabled switch stays focusable and ignores activation.
//! Space and Enter activate it, as the native button does on the web.

use gpui::{
    Animation, AnimationExt, App, ElementId, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::a11y::{Accessible, Role};
use crate::metrics::{OPACITY_MUTED, focus_ring, shadow_knob};
use crate::text::flow_paragraph;
use crate::tokens::{color, motion, radius, text};
use gpui::prelude::FluentBuilder as _;

pub(crate) type ChangeHandler = Box<dyn Fn(bool, &mut Window, &mut App) + 'static>;

/// The track: 36 x 20 with a 1px edge; the knob 16px, 1px in from the inner edge, 16px further right when on.
pub const TRACK_W: f32 = 36.0;
pub const TRACK_H: f32 = 20.0;
pub const KNOB: f32 = 16.0;

/// The knob's left offset from the track's inner edge (`translateX(1rem)` when on).
pub fn knob_left(on: bool) -> f32 {
    if on { 1.0 + 16.0 } else { 1.0 }
}

#[derive(IntoElement)]
pub struct Toggle {
    id: ElementId,
    label: SharedString,
    checked: bool,
    hint: Option<SharedString>,
    description: Option<SharedString>,
    disabled: bool,
    show_label: bool,
    fit: Fit,
    backdrop: gpui::Hsla,
    on_change: Option<ChangeHandler>,
}

/// How the switch's 44 x 24 target sits in its host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fit {
    /// The target as drawn: at least 44 x 24, 4px each side of the track.
    #[default]
    Target,
    /// In a settings row (`.d-settings-row__control .d-toggle__switch { margin: -2px -4px }`): the target reaches into
    /// the row's padding, so the row lays out the 36 x 20 track.
    Row,
    /// In a Voice switch row (`.d-voice-settings__switch-row .d-toggle__switch`): no side padding and no minimum width,
    /// 24px high, so the track is 36 wide.
    Tight,
}

impl Toggle {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, checked: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            checked,
            hint: None,
            description: None,
            disabled: false,
            show_label: false,
            fit: Fit::Target,
            backdrop: color::BG,
            on_change: None,
        }
    }

    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// The switch's accessible description when its text is drawn elsewhere (a settings row's hint): drawn nowhere here.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Shows the label before the knob (named by that visible text).
    pub fn show_label(mut self, show: bool) -> Self {
        self.show_label = show;
        self
    }

    /// The surface the switch sits on, which a disabled switch's dimmed colours are laid over (`--bg`, the page, unless the
    /// host is a card or a dialog).
    pub fn backdrop(mut self, surface: gpui::Hsla) -> Self {
        self.backdrop = surface;
        self
    }

    /// How the switch sits in its host ([`Fit`]).
    pub fn fit(mut self, fit: Fit) -> Self {
        self.fit = fit;
        self
    }

    pub fn on_change(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Box::new(handler));
        self
    }
}

/// What a switch remembers between frames: the state it last drew and, once it has changed, which state it moved to, so
/// the knob's 150 ms run goes on across the frames it takes (a switch first drawn on or off does not animate).
struct Travel {
    drawn: bool,
    moved_to: Option<bool>,
}

impl RenderOnce for Toggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let on = self.checked;
        let travel = window.use_keyed_state((self.id.clone(), "travel"), cx, |_, _| Travel {
            drawn: on,
            moved_to: None,
        });
        if travel.read(cx).drawn != on {
            travel.update(cx, |t, _| {
                t.drawn = on;
                t.moved_to = Some(on);
            });
        }
        let animate = !cx.reduce_motion() && travel.read(cx).moved_to == Some(on);
        // A disabled switch is dimmed as one group (`.d-toggle__switch[aria-disabled="true"] { opacity: var(--opacity-muted) }`):
        // the knob is 0.8 of white over the page, not over the track beneath it. GPUI's element opacity dims each quad on
        // its own, so the colours are laid over the page here and drawn solid ([`Toggle::backdrop`]).
        let dimmed = |c: gpui::Hsla| {
            if self.disabled {
                self.backdrop.blend(c.opacity(OPACITY_MUTED))
            } else {
                c
            }
        };
        let track = div()
            .debug_selector(|| "toggle-track".to_owned())
            .relative()
            .flex_none()
            .w(px(TRACK_W))
            .h(px(TRACK_H))
            .rounded(radius::PILL)
            .border_1()
            // The edge is the fill's own colour (`--accent` on, `--control-edge` off, which is `--track-off`): a dimmed track
            // leaves it out and the fill shows to the rim, instead of the edge drawn over the fill a second time.
            .border_color(if self.disabled {
                gpui::transparent_black()
            } else if on {
                color::ACCENT
            } else {
                color::CONTROL_EDGE
            })
            .bg(dimmed(if on { color::ACCENT } else { color::TRACK_OFF }))
            .child({
                let knob = div()
                    .debug_selector(|| "toggle-knob".to_owned())
                    .absolute()
                    // `top: 1px; left: 1px` in the track's padding box (inside its 1px edge), then 1rem across when on.
                    .top(px(1.0))
                    .left(px(knob_left(on)))
                    .size(px(KNOB))
                    .rounded(radius::PILL)
                    .bg(dimmed(color::KNOB))
                    .shadow(shadow_knob());
                if animate {
                    // The knob travels from where the other state put it, on `--duration-knob` and `--ease-out`.
                    let (from, to) = (knob_left(!on), knob_left(on));
                    knob.with_animation(
                        (self.id.clone(), if on { "to-on" } else { "to-off" }),
                        Animation::new(motion::KNOB)
                            .with_easing(|t| crate::motion::cubic_bezier(motion::EASE_OUT, t)),
                        move |knob, delta| knob.left(px(from + (to - from) * delta)),
                    )
                    .into_any_element()
                } else {
                    knob.into_any_element()
                }
            });
        let disabled = self.disabled;
        let on_change = self.on_change;
        // `role="switch" aria-checked`, named by its label (shown or not) and described by its hint.
        let mut switch = div()
            .id(self.id.clone())
            .a11y(Role::Switch, self.label.clone())
            .toggled(on)
            .when_some(self.hint.clone().or(self.description.clone()), |s, hint| {
                s.aria_description(hint)
            })
            .flex()
            .items_center()
            .justify_center()
            .min_h(px(24.0))
            .rounded(radius::MD)
            .tab_index(0)
            .focus_visible(|s| s.shadow(focus_ring()))
            .child(track);
        switch = match self.fit {
            Fit::Target => switch.min_w(px(44.0)).px(px(4.0)),
            Fit::Row => switch.min_w(px(44.0)).px(px(4.0)).mx(px(-4.0)).my(px(-2.0)),
            Fit::Tight => switch,
        };
        switch = if disabled {
            switch.cursor_not_allowed().node_props(|n| n.set_disabled())
        } else {
            switch.cursor_pointer()
        };
        if let Some(handler) = on_change {
            let handler = std::rc::Rc::new(handler);
            let on_click = handler.clone();
            switch = switch.on_click(move |_, window, cx| {
                if !disabled {
                    on_click(!on, window, cx);
                }
            });
        }
        // The label and the hint are flex items of text (`.d-toggle` is inline-flex): when the row is too narrow they shrink,
        // down to their longest word, and wrap, as the web's do (a private-channel switch in the channel editor).
        let mut root = div().flex().items_center().gap(px(8.0)).min_w_0();
        if self.show_label {
            root = root.child(flow_paragraph(
                self.label,
                text::SM,
                crate::text::root_line_height(text::SM),
                color::FG_2,
            ));
        }
        root = root.child(switch);
        if let Some(hint) = self.hint {
            root = root.child(flow_paragraph(
                hint,
                text::SM,
                crate::text::root_line_height(text::SM),
                color::FG_3,
            ));
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_knob_travels_one_rem() {
        assert_eq!(knob_left(true) - knob_left(false), 16.0);
        assert_eq!((TRACK_W, TRACK_H, KNOB), (36.0, 20.0, 16.0));
    }
}
