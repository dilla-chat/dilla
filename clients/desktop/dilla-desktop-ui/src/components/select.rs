//! `Select` (packages/ui/src/Select): a label over a 36px field (`--surface-2`, the `--control-edge-field` edge, radius
//! `--r-seg`) showing the chosen option, and a hint. Enter, Space or a click open the list; Up and Down move through it (and
//! open it from the field), Enter or Space choose, Escape closes. A press outside closes.

use std::rc::Rc;

use gpui::{
    App, ElementId, FocusHandle, InteractiveElement, IntoElement, ParentElement, Pixels,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, deferred, div, px,
};

use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::ledge::{self, LedgeKind, LedgeShape};
use crate::metrics::{OPACITY_MUTED, focus_ring, shadow_menu};
use crate::roving::menu_next;
use crate::text::line;
use crate::tokens::{color, radius, settings, text};
use gpui::prelude::FluentBuilder as _;

type PickHandler = Rc<dyn Fn(&str, &mut Window, &mut App) + 'static>;

struct Memory {
    field: FocusHandle,
    open: bool,
    /// The highlighted option while the list is open.
    cursor: usize,
}

/// The start padding Chromium's `<select>` gives its value on top of the field's own.
const SELECT_VALUE_INSET: f32 = 4.0;

/// The value's line box: `line-height: normal` of 12.5px JetBrains Mono, its rounded ascent plus its rounded descent.
fn select_value_line() -> f32 {
    let (ascent, descent) =
        crate::text::ascent_descent(crate::text::Face::Mono, f32::from(text::SM));
    ascent + descent
}

/// The settings field's focus-visible style: the 2px accent ring (`metrics::focus_ring`) and no border cue.
pub(crate) fn settings_focus_style(style: gpui::StyleRefinement) -> gpui::StyleRefinement {
    style.shadow(focus_ring())
}

/// The index of `value` among the options, else the first.
pub fn selected_index(values: &[&str], value: &str) -> usize {
    values.iter().position(|v| *v == value).unwrap_or(0)
}

#[derive(IntoElement)]
pub struct Select {
    id: ElementId,
    label: SharedString,
    hint: Option<SharedString>,
    hint_width: Option<f32>,
    value: SharedString,
    options: Vec<(SharedString, SharedString)>,
    disabled: bool,
    show_label: bool,
    settings: Option<f32>,
    on_change: Option<PickHandler>,
}

impl Select {
    /// `options` are (value, label) pairs.
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        options: &[(&str, &str)],
        value: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            hint: None,
            hint_width: None,
            value: value.into(),
            options: options
                .iter()
                .map(|(v, l)| {
                    (
                        SharedString::from((*v).to_owned()),
                        SharedString::from((*l).to_owned()),
                    )
                })
                .collect(),
            disabled: false,
            show_label: true,
            settings: None,
            on_change: None,
        }
    }

    /// The settings redesign's field (METRICS.md): `width` wide and 34 high, 12px text-colour chevron 10px from the right,
    /// 10px of padding at the start and 30 at the end, `--text-sm` text on `--surface-2` in the `--edge` edge. A bare
    /// field: the row names it.
    pub fn settings(mut self, width: Pixels) -> Self {
        self.settings = Some(f32::from(width));
        self.show_label = false;
        self
    }

    /// Draws the bare field: the host shows the label itself (the Voice page's `.d-voice-settings__label`, 8px over a native
    /// `<select>` named by it), so the field's own label and its 6px gap take no room.
    pub fn bare(mut self) -> Self {
        self.show_label = false;
        self
    }

    /// The measure the hint wraps at (the field's width, when the host knows it: a dialog's body); without one
    /// it stays on one line.
    pub fn hint_width(mut self, width: f32) -> Self {
        self.hint_width = Some(width);
        self
    }

    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_change(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

/// The gap between a select's field and its open list (`top_full` and `pt(2.0)`): the only room above the list.
const POPUP_GAP: f32 = 2.0;

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let memory = window.use_keyed_state((self.id.clone(), "select"), cx, |_, cx| Memory {
            field: cx.focus_handle().tab_stop(true),
            open: false,
            cursor: 0,
        });
        let (field_focus, open, cursor) = memory.read_with(cx, |m, _| {
            (m.field.clone(), m.open && !self.disabled, m.cursor)
        });
        let values: Vec<SharedString> = self.options.iter().map(|(v, _)| v.clone()).collect();
        let current = self
            .options
            .iter()
            .find(|(v, _)| *v == self.value)
            .or(self.options.first())
            .map(|(_, l)| l.clone())
            .unwrap_or_default();
        let selected = selected_index(
            &values.iter().map(AsRef::as_ref).collect::<Vec<_>>(),
            &self.value,
        );

        let set_open = {
            let memory = memory.clone();
            move |open: bool, cursor: usize, cx: &mut App| {
                memory.update(cx, |m, cx| {
                    m.open = open;
                    m.cursor = cursor;
                    cx.notify();
                });
            }
        };
        let (disabled, on_change) = (self.disabled, self.on_change);
        let pick = {
            let (values, on_change) = (values.clone(), on_change.clone());
            let set_open = set_open.clone();
            move |index: usize, window: &mut Window, cx: &mut App| {
                set_open(false, index, cx);
                if let (Some(h), Some(v)) = (&on_change, values.get(index)) {
                    h(v, window, cx);
                }
            }
        };

        let fixed = self.settings;
        let edge = if open {
            color::ACCENT
        } else if fixed.is_some() {
            color::EDGE
        } else {
            color::CONTROL_EDGE_FIELD
        };
        // A native `<select>` on the web: a combo box named by its label, its value the chosen option's label.
        let mut field = div()
            .id((self.id.clone(), "field"))
            .a11y(Role::ComboBox, self.label.clone())
            .aria_value(current.clone())
            .aria_expanded(open)
            .when_some(self.hint.clone(), |f, hint| f.aria_description(hint))
            .track_focus(&field_focus)
            .tab_stop(true)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .w_full()
            .h(if fixed.is_some() {
                settings::SELECT_HEIGHT
            } else {
                px(36.0)
            })
            .map(|f| match fixed {
                Some(_) => f
                    .relative()
                    .pl(settings::SELECT_PAD_LEFT)
                    .pr(settings::SELECT_PAD_RIGHT),
                None => f.px(px(10.0)),
            })
            .bg(color::SURFACE_2)
            .rounded(if fixed.is_some() {
                radius::MD
            } else {
                radius::SEG
            })
            .border_1()
            .border_color(edge)
            .hover(|s| s.border_color(color::FG_3))
            .map(|f| match fixed {
                Some(_) => f.focus_visible(settings_focus_style),
                None => f.focus_visible(|s| s.border_color(color::ACCENT)),
            })
            // The native `<select>`'s value is an inner block with 4px of its own start padding (`line-height: normal`, the
            // font's rounded ascent and descent: 17px at 12.5px), so it sits 4px further in and a pixel lower than a line at
            // the root's leading would.
            .child(match fixed {
                Some(_) => div().min_w_0().child(
                    line(
                        current,
                        text::SM,
                        crate::text::root_line_height(text::SM),
                        color::FG,
                    )
                    .ellipsis(),
                ),
                None => div()
                    .min_w_0()
                    .ml(px(SELECT_VALUE_INSET))
                    .child(line(current, text::SM, select_value_line(), color::FG).ellipsis()),
            })
            // The web's field is a native <select>: Chromium draws its arrow in the text colour, 9 x 5.5px with its right
            // tip 5px in from the outer edge, past the 10px padding. A 16px chevron-down (whose path spans 6..18 of 24)
            // reaching 10px into that padding draws the same.
            .child(match fixed {
                Some(_) => div()
                    .debug_selector(|| "select-chevron".to_owned())
                    .absolute()
                    // 10px from the outer edge: the 1px border is outside the inset.
                    .right(px(9.0))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .size(settings::SELECT_CHEVRON)
                            .color(color::FG),
                    ),
                None => div().flex_none().mr(px(-10.0)).child(
                    Icon::new(IconName::ChevronDown)
                        .size(px(16.0))
                        .color(color::FG),
                ),
            });
        field = if disabled {
            field
                .opacity(OPACITY_MUTED)
                .cursor_not_allowed()
                .node_props(|n| n.set_disabled())
        } else {
            let (click_set, key_set, key_pick) = (set_open.clone(), set_open.clone(), pick.clone());
            let count = values.len();
            field
                .cursor_pointer()
                .on_click(move |_, _, cx| click_set(!open, selected, cx))
                .on_key_down(move |event, window, cx| {
                    let key = event.keystroke.key.as_str();
                    if !open {
                        if matches!(key, "down" | "up") {
                            cx.stop_propagation();
                            key_set(true, selected, cx);
                        }
                        return;
                    }
                    match key {
                        "escape" => {
                            cx.stop_propagation();
                            key_set(false, selected, cx);
                        }
                        "tab" => key_set(false, selected, cx),
                        "enter" | "space" => {
                            cx.stop_propagation();
                            key_pick(cursor, window, cx);
                        }
                        _ => {
                            if let Some(next) = menu_next(key, Some(cursor), count) {
                                cx.stop_propagation();
                                key_set(true, next, cx);
                            }
                        }
                    }
                })
        };

        let mut wrap = div().relative().w_full().child(field);
        if open {
            let down_out = set_open.clone();
            let mut list = div()
                .id((self.id.clone(), "list"))
                .a11y(Role::ListBox, self.label.clone())
                .flex()
                .flex_col()
                .w_full()
                .p(px(4.0))
                .bg(color::SURFACE_2)
                .border_1()
                .border_color(color::LINE_STRONG)
                .rounded(radius::MENU)
                .shadow(shadow_menu())
                .occlude()
                .on_mouse_down_out(move |_, _, cx| down_out(false, selected, cx));
            let count_options = self.options.len();
            for (i, (value, label)) in self.options.iter().enumerate() {
                let pick = pick.clone();
                let on = i == cursor;
                list = list.child(
                    div()
                        .id((self.id.clone(), format!("option-{value}")))
                        .a11y(Role::ListBoxOption, label.clone())
                        .aria_selected(*value == self.value)
                        .aria_position_in_set(i + 1)
                        .aria_size_of_set(count_options)
                        .flex()
                        .items_center()
                        .h(px(28.0))
                        .px(px(8.0))
                        .rounded(radius::ROW)
                        .cursor_pointer()
                        .when_bg(on)
                        .hover(|s| s.bg(color::SURFACE_HI))
                        .child(
                            line(
                                label.clone(),
                                text::SM,
                                crate::text::root_line_height(text::SM),
                                if *value == self.value {
                                    color::ACCENT
                                } else {
                                    color::FG
                                },
                            )
                            // A long label (a sound server's description) is cut inside its row, as the field's.
                            .ellipsis()
                            .probe(format!("select-option-{value}")),
                        )
                        .on_click(move |_, window, cx| pick(i, window, cx)),
                );
            }
            let list = list
                .child(ledge::ledge(
                    LedgeKind::Popover,
                    LedgeShape::Rounded(radius::MENU),
                    px(POPUP_GAP),
                    super::POPOVER_PRIORITY,
                ))
                .child(ledge::occluder(super::POPOVER_PRIORITY));
            wrap = wrap.child(
                deferred(
                    div()
                        .absolute()
                        .top_full()
                        .left_0()
                        .w_full()
                        .pt(px(2.0))
                        .child(list),
                )
                .with_priority(super::POPOVER_PRIORITY),
            );
        }

        let mut root = div().id(self.id).flex().flex_col().gap(px(6.0)).min_w_0();
        if let Some(width) = fixed {
            root = root.w(px(width)).flex_none();
        }
        if self.show_label {
            root = root.child(line(
                self.label,
                text::XS,
                crate::text::root_line_height(text::XS),
                color::FG_2,
            ));
        }
        root = root.child(wrap);
        if let Some(hint) = self.hint {
            root = root.child(super::text_field::hint_lines(hint, self.hint_width));
        }
        root
    }
}

/// `when_bg(true)` fills a highlighted option with `--surface-hi`.
trait WhenBg: Styled + Sized {
    fn when_bg(self, on: bool) -> Self {
        if on { self.bg(color::SURFACE_HI) } else { self }
    }
}
impl<T: Styled + Sized> WhenBg for T {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_field_shows_focus_with_the_ring_not_the_border() {
        let style = settings_focus_style(gpui::StyleRefinement::default());
        assert_eq!(style.box_shadow, Some(focus_ring()));
        assert_eq!(style.border_color, None);
    }

    /// Chromium's `<select>` value: 4px in from the field's padding on a 17px line (12.5px JetBrains Mono's rounded
    /// ascent 13 and descent 4), 1.1px lower in the 34px box than a line at 1.5.
    #[test]
    fn the_value_sits_four_in_on_a_seventeen_pixel_line() {
        assert_eq!(SELECT_VALUE_INSET, 4.0);
        assert_eq!(select_value_line(), 17.0);
    }

    #[test]
    fn the_chosen_option_is_found_else_the_first() {
        assert_eq!(selected_index(&["a", "b"], "b"), 1);
        assert_eq!(selected_index(&["a", "b"], "z"), 0);
    }
}
