//! The states a settings section shows besides its content (METRICS.md, Rows and Motion): a loading card, "could not load",
//! an empty card, a reason hint and the "Saved" slot beside a row's control. Every word comes from the caller (the UI crate
//! has no strings).

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, App, ElementId, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, Styled, Window, div, px,
};

use super::super::button::{Button, ButtonSize, ButtonVariant};
use super::group::card;
use super::row::RetryHandler;
use crate::a11y::{Accessible, Live, Role, announce};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::text::{flow_paragraph, line, line_height};
use crate::tokens::{color, motion, radius, settings, text};

/// How long "Saved" shows before it fades out (METRICS.md: about 1.8 s).
pub const SAVED_SHOWN: Duration = Duration::from_millis(1800);

/// A placeholder row's bar (states.png, Loading: `.sk`): a rounded block of `--surface-hi`.
fn bar(width: f32, height: f32) -> gpui::Div {
    div()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .rounded(radius::SM)
        .bg(color::SURFACE_HI)
}

/// The line under the loading card (`.note`): 11.5 / 17 in `--fg-2`, 8 under the card.
const LINE_GAP: f32 = 8.0;
const LINE_HEIGHT: f32 = 17.0;

/// A card of loading rows and its line (states.png, the "Loading" cell): `rows` placeholder rows, each a label's bar over a
/// fainter hint's and a control's block at its end, then `line` ("Loading devices…") under the card, said once, politely,
/// as the card first appears.
#[derive(IntoElement)]
pub struct Skeleton {
    id: ElementId,
    rows: usize,
    line: SharedString,
}

impl Skeleton {
    pub fn new(id: impl Into<ElementId>, rows: usize, line: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            rows,
            line: line.into(),
        }
    }
}

impl RenderOnce for Skeleton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = window.use_keyed_state((self.id.clone(), "said"), cx, |_, _| false);
        if !said.read(cx) {
            said.update(cx, |said, _| *said = true);
            let line = self.line.clone();
            window.defer(cx, move |window, cx| announce(line, window, cx));
        }
        let base = self.id.to_string();
        let rows = (0..self.rows.max(1))
            .map(|i| {
                let (row, control) = (format!("{base}-row-{i}"), format!("{base}-control-{i}"));
                div()
                    .id((self.id.clone(), format!("row-{i}")))
                    .debug_selector(move || row.clone())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(settings::TEXT_GAP)
                    .min_h(settings::ROW_MIN)
                    .px(settings::ROW_PAD_X)
                    .py(settings::ROW_PAD_Y)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(bar(150.0, 10.0))
                            .child(bar(230.0, 10.0).opacity(0.6)),
                    )
                    .child(bar(64.0, 26.0).debug_selector(move || control.clone()))
                    .into_any_element()
            })
            .collect();
        let line_id = format!("{base}-line");
        // The card is a busy region, named by what it loads; the line under it is that name drawn.
        div()
            .flex()
            .flex_col()
            .gap(px(LINE_GAP))
            .child(
                card((self.id.clone(), "card"), rows)
                    .a11y(Role::Status, self.line.clone())
                    .node_props(|n| n.set_busy()),
            )
            .child(div().debug_selector(move || line_id.clone()).child(line(
                self.line,
                text::BTN,
                LINE_HEIGHT,
                color::FG_2,
            )))
    }
}

/// "Could not load X." in `--danger` with a Try again button, in a card.
#[derive(IntoElement)]
pub struct CouldNotLoad {
    id: ElementId,
    message: SharedString,
    retry_label: SharedString,
    on_retry: RetryHandler,
}

impl CouldNotLoad {
    pub fn new(
        id: impl Into<ElementId>,
        message: impl Into<SharedString>,
        retry_label: impl Into<SharedString>,
        on_retry: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            message: message.into(),
            retry_label: retry_label.into(),
            on_retry: Rc::new(on_retry),
        }
    }
}

impl RenderOnce for CouldNotLoad {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let on_retry = self.on_retry;
        let body = div()
            .id((self.id.clone(), "failed"))
            .a11y(Role::Alert, self.message.clone())
            .live(Live::Assertive)
            .flex()
            .items_center()
            .gap(settings::TEXT_GAP)
            .min_h(settings::ROW_MIN)
            .px(settings::ROW_PAD_X)
            .py(settings::ROW_PAD_Y)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .size(px(14.0))
                            .color(color::DANGER),
                    )
                    .child(
                        line(
                            self.message,
                            text::SM,
                            line_height(text::SM, 1.6),
                            color::DANGER,
                        )
                        .weight(crate::tokens::font::WEIGHT_LABEL),
                    ),
            )
            .child(
                Button::new((self.id.clone(), "retry"), self.retry_label)
                    .size(ButtonSize::SettingsRow)
                    .variant(ButtonVariant::Default)
                    .on_click(move |_, window, cx| on_retry(window, cx)),
            );
        card((self.id, "card"), vec![body.into_any_element()])
    }
}

/// A card with one sentence, centred ("No bans.").
#[derive(IntoElement)]
pub struct EmptyCard {
    id: ElementId,
    text: SharedString,
}

impl EmptyCard {
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
        }
    }
}

impl RenderOnce for EmptyCard {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let sentence = div()
            .id((self.id.clone(), "text"))
            .a11y(Role::Paragraph, self.text.clone())
            .flex()
            .justify_center()
            .w_full()
            .px(settings::ROW_PAD_X)
            .py(px(24.0))
            .text_center()
            .child(
                line(self.text, text::UI, line_height(text::UI, 1.5), color::FG_2)
                    .probe("settings-empty-text"),
            );
        card((self.id, "card"), vec![sentence.into_any_element()])
    }
}

/// A card that stands for a whole page: a title, a sentence, and what to do about it, centred ("Could not load the
/// reports").
#[derive(IntoElement)]
pub struct StateCard {
    id: ElementId,
    title: SharedString,
    body: SharedString,
    icon: Option<IconName>,
    alert: bool,
    action: Option<Button>,
}

impl StateCard {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            body: SharedString::default(),
            icon: None,
            alert: false,
            action: None,
        }
    }

    pub fn body(mut self, body: impl Into<SharedString>) -> Self {
        self.body = body.into();
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Something went wrong: it is read out as it appears.
    pub fn alert(mut self) -> Self {
        self.alert = true;
        self
    }

    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        let button = Button::new((self.id.clone(), "action"), label)
            .size(ButtonSize::SettingsRow)
            .on_click(on_click);
        self.action = Some(button);
        self
    }
}

impl RenderOnce for StateCard {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let said = format!("{}. {}", self.title, self.body);
        let words = div().id((self.id.clone(), "words"));
        let words = match self.alert {
            true => words.a11y(Role::Alert, said).live(Live::Assertive),
            false => words.a11y(Role::Paragraph, said),
        };
        let content = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.0))
            .w_full()
            .px(px(16.0))
            .py(px(28.0))
            .text_center()
            .children(
                self.icon
                    .map(|i| Icon::new(i).size(px(22.0)).color(color::FG_3)),
            )
            .child(
                words
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        line(self.title, text::MD, 21.0, color::FG)
                            .weight(crate::tokens::font::WEIGHT_LABEL),
                    )
                    .child(
                        // Word by word, so that each line is centred.
                        div()
                            .flex()
                            .flex_wrap()
                            .justify_center()
                            .gap_x(px(crate::text::mono_width(1, text::UI)))
                            .children(
                                self.body
                                    .split(' ')
                                    .map(|w| line(w.to_owned(), text::UI, 18.0, color::FG_2)),
                            ),
                    ),
            )
            .children(self.action);
        card((self.id, "card"), vec![content.into_any_element()])
    }
}

/// The hint of a row that is off for a reason: 11.5 / 17 in `--warn`, at most 460 wide.
#[derive(IntoElement)]
pub struct ReasonHint {
    text: SharedString,
}

impl ReasonHint {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self { text: text.into() }
    }
}

impl RenderOnce for ReasonHint {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        div()
            .w_full()
            .max_w(settings::HINT_MAX)
            .child(flow_paragraph(self.text, text::BTN, 17.0, color::WARN))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Hidden,
    Visible,
    Fading,
}

struct Memory {
    /// The `since` this slot last showed for.
    seen: Option<Instant>,
    phase: Phase,
}

/// The "Saved" slot: 11px `--ok` with an 11px check and a 5px gap. It shows once per `since`, fades in over 220 ms, stays
/// about 1.8 s and fades out over 220 ms (no fade under reduced motion), and says the label politely once.
#[derive(IntoElement)]
pub struct SavedSlot {
    id: ElementId,
    since: Instant,
    label: SharedString,
}

impl SavedSlot {
    pub fn new(id: impl Into<ElementId>, since: Instant, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            since,
            label: label.into(),
        }
    }
}

impl RenderOnce for SavedSlot {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let memory = window.use_keyed_state((self.id.clone(), "saved"), cx, |_, _| Memory {
            seen: None,
            phase: Phase::Hidden,
        });
        let reduced = cx.reduce_motion();
        if memory.read(cx).seen != Some(self.since) {
            // A new save: show it, say it once, and time its end. The timers check they are still the latest.
            let since = self.since;
            memory.update(cx, |m, _| {
                m.seen = Some(since);
                m.phase = Phase::Visible;
            });
            let label = self.label.clone();
            window.defer(cx, move |window, cx| announce(label, window, cx));
            let timers = memory.clone();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(SAVED_SHOWN).await;
                let fade = cx.update(|cx| {
                    timers.update(cx, |m, cx| {
                        if m.seen != Some(since) {
                            return false;
                        }
                        m.phase = if reduced {
                            Phase::Hidden
                        } else {
                            Phase::Fading
                        };
                        cx.notify();
                        !reduced
                    })
                });
                if fade {
                    cx.background_executor().timer(motion::NORMAL).await;
                    cx.update(|cx| {
                        timers.update(cx, |m, cx| {
                            if m.seen == Some(since) {
                                m.phase = Phase::Hidden;
                                cx.notify();
                            }
                        });
                    });
                }
            })
            .detach();
        }
        let phase = memory.read(cx).phase;
        if phase == Phase::Hidden {
            return div().into_any_element();
        }
        let slot = div()
            .id((self.id.clone(), "slot"))
            .debug_selector({
                let selector = format!("settings-saved-{}", self.id);
                move || selector.clone()
            })
            .flex()
            .flex_none()
            .items_center()
            .gap(px(5.0))
            .child(Icon::new(IconName::Check).size(px(11.0)).color(color::OK))
            .child(line(
                self.label,
                text::XS,
                line_height(text::XS, 1.4),
                color::OK,
            ));
        if reduced {
            return slot.into_any_element();
        }
        let fading = phase == Phase::Fading;
        slot.with_animation(
            (self.id, if fading { "out" } else { "in" }),
            Animation::new(motion::NORMAL),
            move |slot, delta| slot.opacity(if fading { 1.0 - delta } else { delta }),
        )
        .into_any_element()
    }
}
