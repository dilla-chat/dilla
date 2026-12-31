//! `Segmented` (packages/ui/src/Segmented): a single choice among a few options, the ARIA radio group with selection
//! following focus. One tab stop, on the checked option (the first when none is checked); the arrows move and select,
//! wrapping, and Home and End go to the ends.

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, BoxShadow, ElementId, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::a11y::{Accessible, Role};
use crate::metrics::{OPACITY_MUTED, focus_ring};
use crate::roving::Roving;
use crate::text::{line, root_line_height};
use crate::tokens::{color, font, radius, settings, text};

type PickHandler = Rc<dyn Fn(&str, &mut Window, &mut App) + 'static>;

/// The index of the option holding the tab stop: the checked one, else the first.
pub fn tab_stop(values: &[&str], value: &str) -> usize {
    values.iter().position(|v| *v == value).unwrap_or(0)
}

/// An extra child of an option, by its value.
type OptionChild = Rc<dyn Fn(&str) -> Option<gpui::AnyElement>>;

#[derive(IntoElement)]
pub struct Segmented {
    id: ElementId,
    options: Vec<(SharedString, SharedString)>,
    value: SharedString,
    disabled: bool,
    tall: bool,
    stretch: bool,
    settings: bool,
    on_change: Option<PickHandler>,
    /// An extra child of each option, by its value (the app's automation probe; the ui crate has none of its own).
    option_child: Option<OptionChild>,
    /// The group's accessible name (`aria-label` of the web's radio group).
    label: Option<SharedString>,
    /// Options whose accessible name is not their label, by value.
    said: Vec<(SharedString, SharedString)>,
    description: Option<SharedString>,
    locked: bool,
    only: Option<&'static str>,
    handles: Option<Vec<FocusHandle>>,
}

impl Segmented {
    /// `options` are (value, label) pairs.
    pub fn new(
        id: impl Into<ElementId>,
        options: &[(&str, &str)],
        value: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            options: options
                .iter()
                .map(|(v, l)| {
                    (
                        SharedString::from((*v).to_owned()),
                        SharedString::from((*l).to_owned()),
                    )
                })
                .collect(),
            value: value.into(),
            disabled: false,
            tall: false,
            stretch: false,
            settings: false,
            on_change: None,
            option_child: None,
            label: None,
            said: Vec::new(),
            description: None,
            locked: false,
            only: None,
            handles: None,
        }
    }

    /// What a screen reader adds to the group's name: the hint drawn beside it.
    pub fn description(mut self, text: impl Into<SharedString>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// Not changeable for a reason the row gives: [`Segmented::disabled`] in colours that stay readable, so the choice in
    /// force can still be read.
    pub fn locked(mut self, locked: bool) -> Self {
        self.locked = locked;
        self
    }

    /// The one option that can still be chosen while the group is locked.
    pub fn only(mut self, value: Option<&'static str>) -> Self {
        self.only = value;
        self
    }

    /// The caller's focus handles, one per option, for a row that puts the focus here itself.
    pub fn focus_handles(mut self, handles: Vec<FocusHandle>) -> Self {
        self.handles = Some(handles);
        self
    }

    /// What a screen reader reads for the option `value` instead of its label.
    pub fn said(mut self, value: impl Into<SharedString>, name: impl Into<SharedString>) -> Self {
        self.said.push((value.into(), name.into()));
        self
    }

    /// Adds `f(value)` to each option (absolutely placed over it), as the app's automation build names the options.
    pub fn option_child(mut self, f: impl Fn(&str) -> Option<gpui::AnyElement> + 'static) -> Self {
        self.option_child = Some(Rc::new(f));
        self
    }

    /// Names the group for a screen reader (the web's `aria-label` on the radio group).
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Shown but not changeable.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The Voice page's input mode (`.d-voice-settings__mode .d-segmented__option`): 28px options, 12px across.
    pub fn tall(mut self, tall: bool) -> Self {
        self.tall = tall;
        self
    }

    /// The settings redesign's group (METRICS.md): 30px overall, 26px options 11px across with 2px between them, the
    /// `--hairline-2` edge on `--bg-2`, label `--text-btn`; the chosen option is `--accent` with a 600 `--accent-ink` label.
    pub fn settings(mut self) -> Self {
        self.settings = true;
        self
    }

    /// The share flow's quality rows (share.html, share-stop.html): the group fills its row and its options share it,
    /// one width each (`flex: 1`), 2px apart, each label centred.
    pub fn stretch(mut self, stretch: bool) -> Self {
        self.stretch = stretch;
        self
    }

    pub fn on_change(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

/// The 1px ring inside a locked group's chosen option (`inset 0 0 0 1px`).
fn inner_edge() -> BoxShadow {
    BoxShadow {
        color: color::EDGE,
        offset: gpui::point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(1.0),
        inset: true,
    }
}

impl RenderOnce for Segmented {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let count = self.options.len();
        // One focus handle per option, kept across frames, so an arrow can move focus to the next option.
        let handles = self.handles.unwrap_or_else(|| {
            crate::roving::focus_handles((self.id.clone(), "focus"), count, window, cx)
        });
        let values: Vec<&str> = self.options.iter().map(|(v, _)| v.as_ref()).collect();
        let stop = tab_stop(&values, &self.value);
        let locked = self.locked;
        let closed: Vec<bool> = self
            .options
            .iter()
            .map(|(v, _)| self.disabled || locked && self.only != Some(v.as_ref()))
            .collect();
        let on_change = self.on_change;
        let group_values: Vec<SharedString> = self.options.iter().map(|(v, _)| v.clone()).collect();
        let (group_handles, group_closed) = (handles.clone(), closed.clone());
        let key_change = on_change.clone();
        let mut group = div()
            .id(self.id.clone())
            .role(Role::RadioGroup)
            .when_some(self.label.clone(), |g, label| g.aria_label(label))
            .when_some(self.description.clone(), |g, text| g.aria_description(text))
            .flex()
            .flex_none()
            // The options wrap as the web's do when the row is too narrow (`flex-wrap: wrap`).
            .flex_wrap()
            .p(px(if self.settings { 1.0 } else { 2.0 }))
            .bg(if self.settings {
                color::BG_2
            } else {
                color::SURFACE_2
            })
            .border_1()
            .border_color(if self.settings {
                color::HAIRLINE_2
            } else {
                color::CONTROL_EDGE_FIELD
            })
            .rounded(radius::SEG)
            .when(self.settings, |g| g.gap(px(2.0)))
            .when(self.stretch, |g| g.w_full().gap(px(2.0)));
        group = group.on_key_down(move |event, window, cx| {
            let Some(from) = group_handles.iter().position(|h| h.is_focused(window)) else {
                return;
            };
            let Some(next) = (Roving::Radio { both: true }).next(&event.keystroke, from, count)
            else {
                return;
            };
            cx.stop_propagation();
            if group_closed[next] {
                return;
            }
            group_handles[next].focus(window, cx);
            if next != from
                && let Some(on_change) = &key_change
            {
                on_change(&group_values[next], window, cx);
            }
        });
        for (i, (value, label)) in self.options.iter().enumerate() {
            let checked = *value == self.value;
            let disabled = closed[i];
            let name = self.said.iter().find(|(v, _)| v == value);
            let name = name.map_or(label, |(_, n)| n).clone();
            // Segmented.tsx: a click chooses the option (`onClick={() => { if (!disabled) onChange(o.value); }}`); the
            // press itself focuses it, as a browser focuses a clicked button.
            let (on_click, picked) = (on_change.clone(), value.clone());
            let fg = match (locked && disabled, checked) {
                (true, true) => color::FG_2,
                (true, false) => color::FG_3,
                (false, true) => color::ACCENT_INK,
                (false, false) => color::FG_STRONG,
            };
            let mut option = div()
                .id((self.id.clone(), format!("option-{i}")))
                .a11y(Role::RadioButton, name)
                .toggled(checked)
                .aria_position_in_set(i + 1)
                .aria_size_of_set(count)
                // The handle's own flag decides the tab stop of a tracked element.
                .track_focus(&handles[i].clone().tab_stop(i == stop))
                .flex()
                .items_center()
                // A zero basis in px: GPUI's `flex_1` basis is 0%, which Taffy sizes from the content in a row it measures.
                .when(self.stretch, |o| {
                    o.flex_1().flex_basis(px(0.0)).justify_center()
                })
                .min_w(px(24.0))
                .min_h(px(if self.settings {
                    f32::from(settings::SEGMENTED_OPTION)
                } else if self.tall {
                    28.0
                } else {
                    26.0
                }))
                // A stretched option is a button with no padding of its own (share.html), the UA's 6px across.
                .px(px(if self.settings {
                    f32::from(settings::SEGMENTED_PAD_X)
                } else if self.stretch {
                    6.0
                } else if self.tall {
                    12.0
                } else {
                    10.0
                }))
                // The web's label sits one pixel above the box's middle (the font's ascent rounds up in the browser, the
                // frame in `parity/references/linux/native/user-settings-appearance-b-2x.png`, the native golden of the frame the web drew): 3px above and 5px below keeps the
                // 26px box and lifts the label.
                .pt(px(if self.tall || self.settings { 0.0 } else { 3.0 }))
                .pb(px(if self.tall || self.settings { 0.0 } else { 5.0 }))
                .rounded(radius::SEG - px(2.0))
                .when(checked && !locked, |o| o.bg(color::ACCENT))
                .when(checked && locked, |o| {
                    o.bg(color::SURFACE_HI).shadow(vec![inner_edge()])
                })
                .focus_visible(|s| s.shadow(focus_ring()))
                .relative()
                .child({
                    let l = line(label.clone(), text::BTN, root_line_height(text::BTN), fg);
                    if (self.settings || locked) && checked {
                        l.weight(font::WEIGHT_LABEL)
                    } else {
                        l
                    }
                })
                .children(self.option_child.as_ref().and_then(|f| f(value)))
                // Tests find an option by `segmented-<group>-<value>`, and the checked one by its `-checked` suffix.
                .debug_selector({
                    let selector = format!(
                        "segmented-{}-{value}{}",
                        self.id,
                        if checked { "-checked" } else { "" }
                    );
                    move || selector.clone()
                })
                .on_click(move |_, window, cx| {
                    if disabled {
                        return;
                    }
                    if let Some(on_change) = &on_click {
                        on_change(&picked, window, cx);
                    }
                });
            option = if disabled {
                // A reader hears it cannot be changed (`aria-disabled`), as a held Switch or Select says.
                option
                    .cursor_not_allowed()
                    .when(!locked, |o| o.opacity(OPACITY_MUTED))
                    .node_props(|n| n.set_disabled())
            } else if checked {
                option.cursor_pointer()
            } else {
                option
                    .cursor_pointer()
                    .hover(|s| s.bg(color::HOVER).text_color(color::FG))
            };
            group = group.child(option);
        }
        group
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checked_option_holds_the_tab_stop() {
        assert_eq!(tab_stop(&["a", "b", "c"], "b"), 1);
        assert_eq!(tab_stop(&["a", "b", "c"], "x"), 0);
    }
}
