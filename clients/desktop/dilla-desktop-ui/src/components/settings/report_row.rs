//! One row of the reports queue: an option of a list box, two lines high. Every word comes from the caller, the
//! accessible name ([`ReportRow::said`]) too.

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, BoxShadow, ElementId, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, point, px,
};

use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::text::line;
use crate::tokens::{color, font, radius, text};

/// A row's height, its hairline included: the list places its rows by it.
pub const ROW_H: f32 = 55.0;
const PAD_LEFT: f32 = 14.0;
const PAD_RIGHT: f32 = 12.0;
const ICON_BOX: f32 = 16.0;
const GAP: f32 = 10.0;

/// The look of a small uppercase tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportTag {
    /// Still open.
    Accent,
    /// Closed.
    Quiet,
    /// Checked, and it is what was sent.
    Ok,
    /// Not confirmed.
    Edge,
}

/// A tag's words in uppercase, with an icon before them when it has one.
pub fn report_tag(
    kind: ReportTag,
    words: impl Into<SharedString>,
    icon: Option<IconName>,
) -> gpui::Div {
    let (edge, fill, ink) = match kind {
        ReportTag::Accent => (color::ACCENT_CHIP, color::ACCENT_CHIP, color::ACCENT_2),
        ReportTag::Quiet => (color::HAIRLINE_2, gpui::transparent_black(), color::FG_2),
        ReportTag::Ok => (color::OK_BORDER, color::OK_TINT, color::OK_TEXT),
        ReportTag::Edge => (color::EDGE, gpui::transparent_black(), color::FG_STRONG),
    };
    let words: SharedString = words.into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.0))
        .px(px(6.0))
        .rounded(px(3.0))
        .border_1()
        .border_color(edge)
        .bg(fill)
        .children(icon.map(|i| Icon::new(i).size(px(11.0)).color(ink)))
        .child(
            line(words.to_uppercase(), text::CHIP, 16.0, ink)
                .weight(font::WEIGHT_LABEL)
                .tracking(0.08),
        )
}

type Open = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct ReportRow {
    id: ElementId,
    said: SharedString,
    who: SharedString,
    when: SharedString,
    words: SharedString,
    tag: Option<SharedString>,
    confirmed: bool,
    open: bool,
    first: bool,
    position: (usize, usize),
    focus: FocusHandle,
    on_open: Open,
}

impl ReportRow {
    /// `position` is the row's place in the list, from 0, and how many rows there are. `focus` says whether it is the
    /// list's tab stop.
    pub fn new(
        id: impl Into<ElementId>,
        said: impl Into<SharedString>,
        position: (usize, usize),
        focus: &FocusHandle,
        on_open: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            said: said.into(),
            who: SharedString::default(),
            when: SharedString::default(),
            words: SharedString::default(),
            tag: None,
            confirmed: false,
            open: false,
            first: position.0 == 0,
            position,
            focus: focus.clone(),
            on_open: Rc::new(on_open),
        }
    }

    pub fn who(mut self, who: impl Into<SharedString>, when: impl Into<SharedString>) -> Self {
        (self.who, self.when) = (who.into(), when.into());
        self
    }

    pub fn words(mut self, words: impl Into<SharedString>) -> Self {
        self.words = words.into();
        self
    }

    /// The tag of a closed report.
    pub fn tag(mut self, tag: Option<SharedString>) -> Self {
        self.tag = tag;
        self
    }

    pub fn confirmed(mut self, confirmed: bool) -> Self {
        self.confirmed = confirmed;
        self
    }

    /// It is the report on show.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
}

impl RenderOnce for ReportRow {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let (click, key) = (self.on_open.clone(), self.on_open);
        let (icon, ink) = match self.confirmed {
            true => (IconName::CircleCheck, color::OK_TEXT),
            false => (IconName::CircleDashed, color::FG_2),
        };
        let open = self.open;
        let (at, of) = self.position;
        // Drawn inside the row: the list clips what lies outside it.
        let inset = |color, width: f32, x: f32| BoxShadow {
            color,
            offset: point(px(x), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(width),
            inset: true,
        };
        let bar = open.then(|| inset(color::ACCENT, 0.0, 2.0));
        div()
            .id(self.id)
            .a11y(Role::ListBoxOption, self.said)
            .aria_selected(open)
            .aria_position_in_set(at + 1)
            .aria_size_of_set(of)
            .track_focus(&self.focus)
            .flex()
            .items_center()
            .gap(px(GAP))
            .w_full()
            .h(px(ROW_H))
            .pl(px(PAD_LEFT))
            .pr(px(PAD_RIGHT))
            .border_t_1()
            .border_color(if self.first {
                gpui::transparent_black()
            } else {
                color::HAIRLINE
            })
            .when(self.first, |r| r.rounded_t(radius::MD))
            .cursor_pointer()
            .when(open, |r| r.bg(color::SURFACE_HI))
            .when(!open, |r| r.hover(|s| s.bg(color::HOVER)))
            .shadow(bar.into_iter().collect())
            .focus_visible(move |s| s.shadow(vec![inset(color::ACCENT, 2.0, 0.0)]))
            .on_click(move |event, window, cx| {
                // Enter is the key handler's, on the way down.
                if !event.is_keyboard() {
                    click(window, cx);
                }
            })
            .on_key_down(move |event, window, cx| {
                let k = &event.keystroke;
                if matches!(k.key.as_str(), "enter" | "space") && !k.modifiers.modified() {
                    cx.stop_propagation();
                    key(window, cx);
                }
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .w(px(ICON_BOX))
                    .child(Icon::new(icon).size(px(14.0)).color(ink)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(GAP))
                            .child(
                                div().flex_1().min_w_0().child(
                                    line(self.who, text::UI, 18.0, color::FG)
                                        .weight(font::WEIGHT_LABEL)
                                        .ellipsis(),
                                ),
                            )
                            .children(self.tag.map(|t| report_tag(ReportTag::Quiet, t, None)))
                            .child(div().flex_none().child(line(
                                self.when,
                                text::META,
                                16.0,
                                color::FG_2,
                            ))),
                    )
                    .child(line(self.words, text::BTN, 16.0, color::FG_2).ellipsis()),
            )
    }
}
