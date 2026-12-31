//! The queue's list, its filter, and what the page shows when there is no list.

use dilla_client::features::reports::{Report, ReportStatus};
use dilla_client::state::ReportId;
use dilla_desktop_ui::a11y::{Accessible, Live, Role, heading, paragraph};
use dilla_desktop_ui::components::button::{Button, ButtonSize};
use dilla_desktop_ui::components::segmented::Segmented;
use dilla_desktop_ui::components::settings::report_row::{ROW_H, ReportRow};
use dilla_desktop_ui::components::settings::states::{Skeleton, StateCard};
use dilla_desktop_ui::icon::Icon;
use dilla_desktop_ui::icon_names::IconName;
use dilla_desktop_ui::roving::Roving;
use dilla_desktop_ui::text::line;
use dilla_desktop_ui::tokens::{color, radius, text};
use gpui::{
    AnyElement, App, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, point, px,
};

use super::find::{self, Words};
use super::{Filter, More, Queue, Room};
use crate::format;
use crate::screens::messages::previews::clean;
use crate::screens::messages::report::grouped;
use crate::strings::{t, tf};

/// The list beside an opened report, and the space between them.
pub(super) const WIDTH: f32 = 372.0;
pub(super) const BESIDE: f32 = 20.0;
/// How many rows are drawn above and below the ones that show.
const AROUND: usize = 6;
/// The longest a row's words are, in bytes: more never fits.
const WORDS_MAX: usize = 160;

/// A card of the page: the list's, and an opened report's.
pub(super) fn card(id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .min_h_0()
        .overflow_hidden()
        .rounded(radius::XL)
        .border_1()
        .border_color(color::HAIRLINE_2)
        .bg(color::SURFACE)
}

pub(super) fn loading(room: Room) -> impl IntoElement {
    div()
        .w(px(if room.one { room.width } else { WIDTH }))
        .child(Skeleton::new(
            "host-reports-loading",
            5,
            t("hostReports.loading"),
        ))
}

pub(super) fn empty() -> AnyElement {
    StateCard::new("host-reports-empty", t("hostReports.empty.title"))
        .body(t("hostReports.empty.body"))
        .into_any_element()
}

pub(super) fn refused() -> AnyElement {
    StateCard::new("host-reports-refused", t("hostReports.refused.title"))
        .icon(IconName::Lock)
        .body(t("hostReports.refused.body"))
        .into_any_element()
}

/// The place of an opened report while none is.
pub(super) fn choose() -> AnyElement {
    card("host-reports-choose")
        .flex_1()
        .min_w_0()
        .items_center()
        .justify_center()
        .gap(px(super::len::GAP))
        .child(
            Icon::new(IconName::Inbox)
                .size(px(super::len::EMPTY_GLYPH))
                .color(color::FG_3),
        )
        .children(
            [t("hostReports.choose"), t("hostReports.choose.keys")]
                .map(|s| paragraph(s, line(s, text::UI, 18.0, color::FG_2))),
        )
        .into_any_element()
}

/// What a row says of the message: its first words and what came with it, never those of a removed one.
fn words(q: &Queue, r: &Report) -> String {
    let Some(m) = &r.message else {
        return t("hostReports.row.unread").to_owned();
    };
    let held = q.held(r.id);
    if let Words::Ask(why) = Words::of(r.finding, held, false) {
        return why.in_row().to_owned();
    }
    let said = clean(&find::text_of(&m.body, held, &q.ctx.state), WORDS_MAX);
    let extras = find::extras(m);
    [said, extras]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn closed_as(status: ReportStatus) -> Option<&'static str> {
    match status {
        ReportStatus::Resolved => Some(t("hostReports.row.resolved")),
        ReportStatus::Dismissed => Some(t("hostReports.row.dismissed")),
        ReportStatus::Open | ReportStatus::Other => None,
    }
}

impl Queue {
    pub(super) fn could_not_load(&self, cx: &mut Context<Self>) -> AnyElement {
        StateCard::new("host-reports-failed", t("hostReports.failed.title"))
            .body(t("hostReports.failed.body"))
            .alert()
            .action(
                t("hostReports.failed.retry"),
                cx.listener(|q, _, window, cx| {
                    // The button goes with the card.
                    q.keep_focus(window, cx);
                    q.ask(window, cx);
                }),
            )
            .into_any_element()
    }

    /// The rows' order, the filter over them, and the way to more.
    pub(super) fn list(
        &mut self,
        room: Room,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shown = self.shown();
        let mut list = card("host-reports-list").flex_1().w_full();
        list = if shown.is_empty() {
            // Older ones may be on the host still.
            let all = self.kept.more == More::No && self.kept.cap.is_none();
            let none = t(match self.kept.filter {
                _ if !all => "hostReports.none.loaded",
                Filter::Open => "hostReports.none.open",
                Filter::Resolved => "hostReports.none.resolved",
                Filter::Dismissed => "hostReports.none.dismissed",
                Filter::All => "hostReports.empty.title",
            });
            list.child(
                div()
                    .flex()
                    .flex_1()
                    .justify_center()
                    .px(px(super::len::EMPTY_X))
                    .py(px(super::len::EMPTY_Y))
                    .child(paragraph(none, line(none, text::UI, 18.0, color::FG_2))),
            )
        } else {
            list.child(self.rows(&shown, cx))
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .min_h_0()
            .h_full()
            .w(px(if room.one { room.width } else { WIDTH }))
            .children(room.one.then(|| self.bar(cx)))
            .child(list.children(self.foot(window, cx)))
            .into_any_element()
    }

    /// "Show": the filter, and in which order the list is.
    pub(super) fn bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = self.open_ones().to_string();
        let (drawn, said) = (
            tf("hostReports.filter.open", &[("n", &open)]),
            tf("hostReports.filter.open.said", &[("n", &open)]),
        );
        let label = |f: Filter| match f {
            Filter::Open => drawn.as_str(),
            Filter::Resolved => t("hostReports.filter.resolved"),
            Filter::Dismissed => t("hostReports.filter.dismissed"),
            Filter::All => t("hostReports.filter.all"),
        };
        let options = Filter::EACH.map(|f| (f.id(), label(f)));
        let queue = cx.entity().downgrade();
        let gone = self.kept.gone.then(|| {
            let words = t("hostReports.gone");
            paragraph(words, line(words, text::UI, 18.0, color::FG_2)).pb(px(super::len::UNDER))
        });
        let bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(super::len::GAP))
            .pb(px(super::len::UNDER))
            .child(
                Segmented::new("host-reports-show", &options, self.kept.filter.id())
                    .label(t("hostReports.show"))
                    .said(Filter::Open.id(), said)
                    .settings()
                    .on_change(move |to, _, cx| {
                        if let Some(to) = Filter::of(to) {
                            let _ = queue.update(cx, |q, cx| q.set_filter(to, cx));
                        }
                    }),
            )
            .child(div().ml_auto().child(paragraph(
                t("hostReports.newestFirst"),
                line(t("hostReports.newestFirst"), text::XS, 16.0, color::FG_2),
            )));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .child(bar)
            .children(gone)
    }

    /// The rows that show, each in its place in the whole list, and the one that has the focus wherever it is.
    fn rows(&mut self, shown: &[ReportId], cx: &mut Context<Self>) -> AnyElement {
        let stop = self.stop(shown);
        let top = -f32::from(self.list_scroll.offset().y);
        let high = f32::from(self.list_scroll.bounds().size.height).max(ROW_H * 12.0);
        let from = ((top / ROW_H).floor().max(0.0) as usize).saturating_sub(AROUND);
        let to = ((top + high) / ROW_H).ceil() as usize + AROUND;
        let drawn = (0..shown.len()).filter(|i| (from..to).contains(i) || *i == stop);
        let rows: Vec<AnyElement> = drawn
            .filter_map(|i| {
                let row = self.row(shown[i], (i, shown.len()), i == stop, cx)?;
                Some(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(i as f32 * ROW_H))
                        .child(row)
                        .into_any_element(),
                )
            })
            .collect();
        div()
            .id("host-reports-rows")
            .a11y(Role::ListBox, t("hostReports.list"))
            .track_scroll(&self.list_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .on_key_down(cx.listener(|q, event: &gpui::KeyDownEvent, window, cx| {
                let shown = q.shown();
                let from = q.stop(&shown);
                if let Some(to) = Roving::List.next(&event.keystroke, from, shown.len()) {
                    cx.stop_propagation();
                    q.focus_row(shown[to], window, cx);
                }
            }))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(shown.len() as f32 * ROW_H))
                    .children(rows),
            )
            .into_any_element()
    }

    /// The row that is the list's one tab stop: the last that had the focus, or the first.
    fn stop(&self, shown: &[ReportId]) -> usize {
        let at = |id: ReportId| shown.iter().position(|s| *s == id);
        self.kept.cursor.and_then(at).unwrap_or(0)
    }

    fn row(
        &mut self,
        id: ReportId,
        position: (usize, usize),
        stop: bool,
        cx: &mut Context<Self>,
    ) -> Option<ReportRow> {
        let focus = self
            .kept
            .rows
            .entry(id)
            .or_insert_with(|| cx.focus_handle())
            .clone()
            .tab_stop(stop);
        let r = self.report(id)?;
        let (who, words) = (find::reporter(r, &self.ctx.state), words(self, r));
        let clock = self.ctx.clock;
        let zone = |secs: i64| clock.offset(secs);
        let when = format::recent_in(r.created, clock.now(), &zone, &format::date_locale());
        let (confirmed, closed) = (find::confirmed(r.finding), closed_as(r.status));
        let checked = t(match confirmed {
            true => "hostReports.row.confirmed",
            false => "hostReports.row.notConfirmed",
        });
        let said = [who.as_str(), &when, checked]
            .into_iter()
            .chain(closed)
            .chain([words.as_str()])
            .collect::<Vec<_>>()
            .join(", ");
        let queue = cx.entity().downgrade();
        let row = ReportRow::new(
            ("host-report", position.0),
            said,
            position,
            &focus,
            move |window: &mut Window, cx: &mut App| {
                let _ = queue.update(cx, |q, cx| q.open(id, window, cx));
            },
        );
        Some(
            row.who(who, when)
                .words(words)
                .tag(closed.map(Into::into))
                .confirmed(confirmed)
                .open(self.kept.opened == Some(id)),
        )
    }

    /// Moves the focus to a row and brings it into view.
    pub(super) fn focus_row(&mut self, id: ReportId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.shown().iter().position(|s| *s == id) else {
            return;
        };
        self.kept.cursor = Some(id);
        let (row, high) = (
            at as f32 * ROW_H,
            f32::from(self.list_scroll.bounds().size.height),
        );
        let offset = f32::from(self.list_scroll.offset().y);
        if high > 0.0 {
            let y = offset.clamp(-row, (high - row - ROW_H).max(-row));
            self.list_scroll
                .set_offset(point(gpui::Pixels::ZERO, px(y)));
        }
        let handle = self
            .kept
            .rows
            .entry(id)
            .or_insert_with(|| cx.focus_handle())
            .clone();
        window.focus(&handle, cx);
        cx.notify();
    }

    /// Under the rows: how many there are and the way to more, or that this is all the host can list.
    fn foot(&self, _window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let loaded = self.kept.reports.len();
        let at_cap = self.kept.cap.is_some_and(|cap| loaded >= cap);
        let (key, more) = match self.kept.more {
            More::No if !at_cap => return None,
            More::No => ("hostReports.cap", None),
            More::Asked => ("hostReports.newest", Some("hostReports.more.loading")),
            More::Yes => ("hostReports.newest", Some("hostReports.more")),
            More::Failed => ("hostReports.more.failed", Some("hostReports.more")),
        };
        let said = tf(key, &[("n", &grouped(loaded))]);
        let ink = match self.kept.more {
            More::Failed => color::DANGER,
            _ => color::FG_2,
        };
        let failed = self.kept.more == More::Failed;
        let words = paragraph(said.clone(), line(said, text::XS, 16.0, ink).ellipsis());
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .gap(px(super::len::GAP))
                .px(px(super::len::FOOT_X))
                .py(px(super::len::FOOT_Y))
                .border_t_1()
                .border_color(color::HAIRLINE)
                .child(div().flex_1().min_w_0().child(if failed {
                    words.live(Live::Polite)
                } else {
                    words
                }))
                .children(more.map(|label| {
                    Button::new("host-reports-more", t(label))
                        .size(ButtonSize::SettingsRow)
                        .blocked(self.kept.more == More::Asked)
                        .on_click(cx.listener(|q, _, window, cx| q.ask_more(window, cx)))
                }))
                .into_any_element(),
        )
    }
}

/// The heading that takes the focus when a report opens.
pub(super) fn title(words: String, said: String) -> gpui::Stateful<gpui::Div> {
    heading(
        3,
        said,
        line(words, text::BASE, 20.0, color::FG)
            .weight(dilla_desktop_ui::tokens::font::WEIGHT_DISPLAY)
            .ellipsis(),
    )
}
