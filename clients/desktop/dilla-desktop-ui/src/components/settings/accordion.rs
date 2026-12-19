//! The Roles accordion (README §8b, METRICS.md §6): a card whose header is one button (the chevron, the title and a live
//! summary such as "6 of 9 on") that opens and closes its rows. Its accessible name is the title and the summary
//! ("Moderation, 0 of 11 on"), `aria-expanded` says whether it is open, and Enter or Space toggles it. A closed
//! accordion draws no rows, so none is in the tab order. Opening does not animate the height; only the chevron turns,
//! in 150 ms (at once under reduced motion). A row that failed to save while the group is closed turns the summary
//! `danger` ("1 did not save").

use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, ElementId, InteractiveElement, IntoElement,
    ParentElement, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div,
};

use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::focus_ring;
use crate::text::{line, root_line_height};
use crate::tokens::{color, font, motion, radius, settings, text};

/// How long the chevron takes to turn (`--duration-knob`).
pub const TURN: Duration = motion::KNOB;

/// The chevron's turn: [`TURN`], or none under reduced motion.
pub fn turn_time(reduce_motion: bool) -> Duration {
    if reduce_motion { Duration::ZERO } else { TURN }
}

type OnToggle = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// The chevron's last state, so a change turns it once.
struct Turn {
    seen: bool,
    moved_to: Option<bool>,
}

#[derive(IntoElement)]
pub struct Accordion {
    id: ElementId,
    title: SharedString,
    summary: SharedString,
    open: bool,
    failed: Option<SharedString>,
    on_toggle: Option<OnToggle>,
    children: Vec<AnyElement>,
}

impl Accordion {
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        summary: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            summary: summary.into(),
            open: false,
            failed: None,
            on_toggle: None,
            children: Vec::new(),
        }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// What the header says in place of the summary, in `danger`, while a row of it did not save ("1 did not save").
    pub fn failed(mut self, failed: Option<SharedString>) -> Self {
        self.failed = failed;
        self
    }

    /// The header was activated: the state it asks for.
    pub fn on_toggle(mut self, f: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(f));
        self
    }
}

impl ParentElement for Accordion {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Accordion {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = self.open;
        let failed = self.failed.is_some();
        let shown = self.failed.clone().unwrap_or_else(|| self.summary.clone());
        let id_text = format!("{}", self.id);
        let turn = window.use_keyed_state((self.id.clone(), "turn"), cx, |_, _| Turn {
            seen: open,
            moved_to: None,
        });
        if turn.read(cx).seen != open {
            turn.update(cx, |t, _| {
                t.seen = open;
                t.moved_to = Some(open);
            });
        }
        let animate = !cx.reduce_motion() && turn.read(cx).moved_to == Some(open);
        let focus = window
            .use_keyed_state((self.id.clone(), "focus"), cx, |_, cx| {
                cx.focus_handle().tab_stop(true)
            })
            .read(cx)
            .clone();

        let angle = |o: bool| if o { std::f32::consts::FRAC_PI_2 } else { 0.0 };
        let icon = || {
            Icon::new(IconName::ChevronRight)
                .size(settings::ACCORDION_CHEVRON)
                .color(color::FG_2)
        };
        let chevron = if animate {
            let (from, to) = (angle(!open), angle(open));
            icon()
                .rotate(from)
                .with_animation(
                    (self.id.clone(), if open { "opening" } else { "closing" }),
                    Animation::new(TURN)
                        .with_easing(|t| crate::motion::cubic_bezier(motion::EASE_OUT, t)),
                    move |icon, delta| icon.rotate(from + (to - from) * delta),
                )
                .into_any_element()
        } else {
            icon().rotate(angle(open)).into_any_element()
        };
        let summary_tone = if failed { "danger" } else { "plain" };
        let summary_selector = format!("accordion-{id_text}-summary-{summary_tone}");
        let header_selector = format!("accordion-{id_text}-header");
        let mut header = div()
            .id((self.id.clone(), "header"))
            .debug_selector(move || header_selector.clone())
            .a11y(Role::Button, format!("{}, {}", self.title, shown))
            .aria_expanded(open)
            .track_focus(&focus)
            .w_full()
            .min_h(settings::ACCORDION_HEADER)
            .px(settings::ROW_PAD_X)
            .flex()
            .items_center()
            .gap(settings::ACCORDION_INNER_GAP)
            .rounded(radius::XL)
            .cursor_pointer()
            .focus_visible(|s| s.shadow(focus_ring()))
            .child(div().flex_none().flex().child(chevron))
            .child(
                div().flex_1().min_w_0().flex().child(
                    line(
                        self.title.clone(),
                        text::SM,
                        root_line_height(text::SM),
                        color::FG,
                    )
                    .weight(font::WEIGHT_LABEL)
                    .ellipsis(),
                ),
            )
            .child(
                div()
                    .flex_none()
                    .debug_selector(move || summary_selector.clone())
                    .child(line(
                        shown,
                        text::XS,
                        root_line_height(text::XS),
                        if failed { color::DANGER } else { color::FG_2 },
                    )),
            );
        if let Some(on_toggle) = self.on_toggle {
            header = header.on_click(move |_, window, cx| on_toggle(!open, window, cx));
        }
        div()
            .id(self.id)
            .flex()
            .flex_col()
            .bg(color::SURFACE)
            .border_1()
            .border_color(color::HAIRLINE_2)
            .rounded(radius::XL)
            .child(header)
            .when(open, |card| {
                card.child(
                    div()
                        .flex()
                        .flex_col()
                        .border_t_1()
                        .border_color(color::HAIRLINE)
                        .children(self.children),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chevron_turns_in_150ms_and_at_once_under_reduced_motion() {
        assert_eq!(turn_time(false), Duration::from_millis(150));
        assert_eq!(turn_time(true), Duration::ZERO);
    }
}
