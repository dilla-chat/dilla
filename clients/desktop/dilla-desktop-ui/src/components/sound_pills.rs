//! `SoundPills` (docs/design/signal/share/share.html, "Sound others hear"): a radio group of pills, always exactly one
//! chosen. Each is 30px tall and fully rounded, 6px apart and wrapping, with a radio dot, a speaker glyph and a label.
//! The chosen one is `--accent-soft` in a 1px `--accent` edge with a filled dot; the others a 1px `--hairline-2` edge, a
//! `--fg-strong` label and a hollow dot. A line under the pills says what the choice means.
//!
//! One tab stop, on the chosen pill; the arrows, Home and End move and choose (a radio group's selection follows focus).

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::focus_ring;
use crate::roving::{Roving, focus_handles};
use crate::text::{line, line_height};
use crate::tokens::{color, font, radius, text};

type OnChange = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// One choice: its label, and whether it is the silent one (a crossed speaker instead of a playing one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundChoice {
    pub label: SharedString,
    pub muted: bool,
}

impl SoundChoice {
    pub fn new(label: impl Into<SharedString>, muted: bool) -> Self {
        Self {
            label: label.into(),
            muted,
        }
    }
}

/// The index holding the group's one tab stop: the chosen pill (the first when the choice is out of range).
pub fn tab_stop(selected: usize, len: usize) -> usize {
    if selected < len { selected } else { 0 }
}

/// The pill a key moves to from pill `from` among `len`: the arrows wrap, Home and End jump (a radio group).
pub fn arrow_target(key: &gpui::Keystroke, from: usize, len: usize) -> Option<usize> {
    (Roving::Radio { both: true }).next(key, from, len)
}

#[derive(Clone, IntoElement)]
pub struct SoundPills {
    id: ElementId,
    /// The group's name, and the small heading over it.
    label: SharedString,
    choices: Vec<SoundChoice>,
    selected: usize,
    note: Option<SharedString>,
    on_change: Option<OnChange>,
}

impl SoundPills {
    pub fn new(id: impl Into<ElementId>, choices: Vec<SoundChoice>, selected: usize) -> Self {
        Self {
            id: id.into(),
            label: SharedString::default(),
            choices,
            selected,
            note: None,
            on_change: None,
        }
    }

    /// The group's name for assistive technology, shown over the pills ("Sound others hear").
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    /// The line under the pills.
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }

    pub fn on_change(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for SoundPills {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let count = self.choices.len();
        let handles = focus_handles((self.id.clone(), "focus"), count, window, cx);
        let stop = tab_stop(self.selected, count);
        let on_change = self.on_change.clone();
        let key_handles = handles.clone();
        let key_change = on_change.clone();
        let mut group = div()
            .id(self.id.clone())
            .role(Role::RadioGroup)
            .when(!self.label.is_empty(), |g| g.aria_label(self.label.clone()))
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .on_key_down(move |event, window, cx| {
                let Some(from) = key_handles.iter().position(|h| h.is_focused(window)) else {
                    return;
                };
                let Some(to) = arrow_target(&event.keystroke, from, key_handles.len()) else {
                    return;
                };
                cx.stop_propagation();
                key_handles[to].focus(window, cx);
                if to != from
                    && let Some(f) = &key_change
                {
                    f(to, window, cx);
                }
            });
        for (i, choice) in self.choices.iter().enumerate() {
            let chosen = i == self.selected;
            let pick = on_change.clone();
            let dot = if chosen {
                div()
                    .size(px(12.0))
                    .flex_none()
                    .rounded(radius::PILL)
                    .border(px(4.0))
                    .border_color(color::ACCENT)
                    .bg(color::ACCENT_INK)
            } else {
                div()
                    .size(px(12.0))
                    .flex_none()
                    .rounded(radius::PILL)
                    .border(px(1.5))
                    .border_color(color::FG_3)
            };
            group = group.child(
                div()
                    .id((self.id.clone(), format!("pill-{i}")))
                    .a11y(Role::RadioButton, choice.label.clone())
                    .toggled(chosen)
                    .aria_position_in_set(i + 1)
                    .aria_size_of_set(count)
                    .track_focus(&handles[i].clone().tab_stop(i == stop))
                    .h(px(30.0))
                    .pl(px(10.0))
                    .pr(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(radius::PILL)
                    .border_1()
                    .border_color(if chosen {
                        color::ACCENT
                    } else {
                        color::HAIRLINE_2
                    })
                    .when(chosen, |p| p.bg(color::ACCENT_SOFT))
                    .when(!chosen, |p| p.hover(|s| s.bg(color::HOVER)))
                    .cursor_pointer()
                    .focus_visible(|s| s.shadow(focus_ring()))
                    .child(dot)
                    .child(
                        Icon::new(if choice.muted {
                            IconName::VolumeX
                        } else {
                            IconName::Volume2
                        })
                        .size(px(13.0))
                        .color(color::FG_3),
                    )
                    .child(
                        line(
                            choice.label.clone(),
                            text::BTN,
                            line_height(text::BTN, 1.3),
                            if chosen { color::FG } else { color::FG_STRONG },
                        )
                        .ellipsis(),
                    )
                    .on_click(move |_, window, cx| {
                        if let Some(f) = &pick {
                            f(i, window, cx);
                        }
                    }),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .when(!self.label.is_empty(), |d| {
                d.child(
                    line(self.label.to_uppercase(), text::MICRO, 14.0, color::FG_3)
                        .weight(font::WEIGHT_LABEL),
                )
            })
            .child(group)
            .when_some(self.note, |d, note| {
                d.child(line(
                    note,
                    text::META,
                    line_height(text::META, 1.4),
                    color::FG_3,
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    struct Host(Box<dyn Fn() -> gpui::AnyElement>);
    impl gpui::Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            (self.0)()
        }
    }

    fn choices() -> Vec<SoundChoice> {
        vec![
            SoundChoice::new("Firefox’s sound", false),
            SoundChoice::new("No sound", true),
            SoundChoice::new("Other", false),
        ]
    }

    /// The (label, checked) of every radio pill and the focused node's label, from the drawn tree.
    fn tree(vcx: &mut gpui::VisualTestContext) -> (Vec<(String, bool)>, Option<String>, bool) {
        vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
            window.refresh();
            window.draw(cx).clear(cx);
            let u = window.a11y_tree_update().expect("a tree");
            let group = u
                .nodes
                .iter()
                .any(|(_, n)| n.role() == gpui::accesskit::Role::RadioGroup);
            let pills = u
                .nodes
                .iter()
                .filter(|(_, n)| n.role() == gpui::accesskit::Role::RadioButton)
                .map(|(_, n)| {
                    (
                        n.label().unwrap_or_default().to_owned(),
                        n.toggled() == Some(gpui::accesskit::Toggled::True),
                    )
                })
                .collect();
            let focused = u
                .nodes
                .iter()
                .find(|(id, _)| *id == u.focus)
                .and_then(|(_, n)| n.label().map(str::to_owned));
            (pills, focused, group)
        })
    }

    #[test]
    fn the_tab_stop_is_the_chosen_pill() {
        assert_eq!(tab_stop(2, 3), 2);
        assert_eq!(
            tab_stop(7, 3),
            0,
            "a choice out of range falls to the first"
        );
        fn key(k: &'static str) -> gpui::Keystroke {
            gpui::Keystroke::parse(k).unwrap()
        }
        assert_eq!(arrow_target(&key("right"), 2, 3), Some(0), "wraps");
        assert_eq!(arrow_target(&key("left"), 0, 3), Some(2), "wraps");
        assert_eq!(arrow_target(&key("down"), 0, 3), Some(1));
        assert_eq!(arrow_target(&key("end"), 0, 3), Some(2));
        assert_eq!(arrow_target(&key("a"), 0, 3), None);
        assert_eq!(arrow_target(&key("shift-right"), 0, 3), None);
    }

    /// One radio group named "sound others hear", one tab stop on the chosen pill, and the arrows move and choose.
    #[gpui::test]
    fn sound_pills_are_one_tab_stop_and_arrows_select(cx: &mut gpui::TestAppContext) {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        let (_host, vcx) = cx.add_window_view(move |_, _| {
            let log = log.clone();
            Host(Box::new(move || {
                let log = log.clone();
                SoundPills::new("sound", choices(), 1)
                    .label("Sound others hear")
                    .note("Others hear what Firefox plays.")
                    .on_change(move |i, _, _| log.borrow_mut().push(i))
                    .into_any_element()
            }))
        });
        vcx.simulate_resize(gpui::size(px(1280.0), px(800.0)));
        vcx.run_until_parked();
        let (pills, _, group) = tree(vcx);
        assert!(group, "a radio group");
        assert_eq!(
            pills,
            vec![
                ("Firefox’s sound".to_owned(), false),
                ("No sound".to_owned(), true),
                ("Other".to_owned(), false),
            ]
        );
        // Tab lands on the chosen pill, and a second Tab never reaches another pill: one stop.
        vcx.update(|window, cx| window.focus_next(cx));
        assert_eq!(tree(vcx).1.as_deref(), Some("No sound"));
        vcx.update(|window, cx| window.focus_next(cx));
        assert_eq!(tree(vcx).1.as_deref(), Some("No sound"), "one tab stop");
        vcx.simulate_keystrokes("right");
        assert_eq!(*seen.borrow(), vec![2], "the arrow chooses the next pill");
        assert_eq!(tree(vcx).1.as_deref(), Some("Other"), "and moves focus");
        vcx.simulate_keystrokes("home");
        assert_eq!(*seen.borrow(), vec![2, 0]);
    }
}
