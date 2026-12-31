//! An opened report: who filed it, what the host found, the message, and where it was written.

use dilla_client::features::reports::{Held, Report, ReportStatus, Reported};
use dilla_client::state::ReportId;
use dilla_desktop_ui::a11y::{Accessible, Live, Role, paragraph};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::dialog::reading_offset;
use dilla_desktop_ui::components::settings::report_row::{ReportTag, report_tag};
use dilla_desktop_ui::icon::Icon;
use dilla_desktop_ui::icon_names::IconName;
use dilla_desktop_ui::metrics::focus_ring;
use dilla_desktop_ui::text::{flow_paragraph, line, wrap_ranges};
use dilla_desktop_ui::tokens::{color, font, radius, text};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, point, px,
};

use super::find::{self, Piece, Words};
use super::list::{card, title};
use super::{Queue, Room};
use crate::format;
use crate::screens::messages::{body, links, markdown, previews, ui};
use crate::screens::settings_host::{self, MessageAt};
use crate::strings::{t, tf};

/// The sizes of an opened report, by the room there is.
#[derive(Clone, Copy)]
pub(super) struct Pads {
    pub x: f32,
    pub y: f32,
    pub gap: f32,
    pub foot: f32,
}

impl Pads {
    pub fn of(room: Room) -> Self {
        match room.one {
            true => Self {
                x: 14.0,
                y: 12.0,
                gap: 10.0,
                foot: 10.0,
            },
            false => Self {
                x: 16.0,
                y: 14.0,
                gap: 14.0,
                foot: 12.0,
            },
        }
    }
}

/// The message box's edge and padding, on both sides.
const BOX_X: f32 = 10.0;
const BOX_Y: f32 = 8.0;

/// `pieces` as one paragraph `width` wide, 12 on 18.
fn sentence(pieces: &[Piece], width: f32) -> AnyElement {
    let words = find::read(pieces);
    let chars: Vec<char> = words.chars().collect();
    // Which characters are bold.
    let strong: Vec<bool> = pieces
        .iter()
        .flat_map(|p| p.text.chars().map(|_| p.bold))
        .collect();
    let lines = wrap_ranges(&words, text::UI, width).into_iter().map(|l| {
        let mut row = div().flex().min_h(px(super::len::LINE_MIN));
        let mut at = l.start;
        while at < l.end {
            let bold = strong[at];
            let len = strong[at..l.end].iter().take_while(|b| **b == bold).count();
            let run: String = chars[at..at + len].iter().collect();
            let ink = if bold { color::FG } else { color::FG_2 };
            let mut piece = line(run, text::UI, 18.0, ink);
            if bold {
                piece = piece.weight(font::WEIGHT_LABEL);
            }
            row = row.child(piece);
            at += len;
        }
        row
    });
    paragraph(words, div().flex().flex_col().children(lines)).into_any_element()
}

/// A paragraph of the report's own text.
pub(super) fn said(words: &str, color: gpui::Hsla) -> gpui::Stateful<gpui::Div> {
    paragraph(
        words.to_owned(),
        flow_paragraph(words.to_owned(), text::UI, 18.0, color),
    )
}

/// The same, smaller.
pub(super) fn small(words: &str) -> gpui::Stateful<gpui::Div> {
    paragraph(
        words.to_owned(),
        flow_paragraph(words.to_owned(), text::XS, 16.0, color::FG_2),
    )
}

/// A part of the report, with its heading when it has one.
fn section(heading: Option<&'static str>) -> gpui::Div {
    let part = div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(super::len::NARROW_GAP));
    match heading {
        None => part,
        Some(words) => part.child(dilla_desktop_ui::a11y::heading(
            4,
            words,
            line(words.to_uppercase(), text::MICRO, 15.0, color::FG_3)
                .weight(font::WEIGHT_LABEL)
                .tracking(dilla_desktop_ui::metrics::LABEL_TRACKING_WIDE),
        )),
    }
}

fn message_box() -> gpui::Div {
    div()
        .px(px(BOX_X))
        .py(px(BOX_Y))
        .rounded(radius::LG)
        .border_1()
        .border_color(color::HAIRLINE_2)
}

impl Queue {
    /// The opened report's id for the parts of the log that keep something for each row.
    fn row_key(id: ReportId) -> String {
        format!("report-{}", id.hex())
    }

    pub(super) fn opened(
        &mut self,
        id: ReportId,
        room: Room,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(report) = self.report(id).cloned() else {
            return super::list::choose();
        };
        let pads = Pads::of(room);
        let inner = width - 2.0 - 2.0 * pads.x;
        let head = self.head(&report, room, pads, cx);
        let body = self.body(&report, pads, inner, window, cx);
        let foot = self.foot_of_report(&report, room, pads, inner, window, cx);
        card("host-reports-opened")
            .a11y(Role::Region, t("hostReports.opened"))
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .on_key_down(cx.listener(|q, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    q.close(window, cx);
                }
            }))
            .child(head)
            .child(body)
            .child(foot)
            .into_any_element()
    }

    /// The way back, what it is, and whether it is open.
    fn head(
        &self,
        r: &Report,
        room: Room,
        pads: Pads,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let clock = self.ctx.clock;
        let zone = |secs: i64| clock.offset(secs);
        let (date, time) = (
            format::day_in(r.created, &zone, &format::date_locale()),
            format::time_in(r.created, &zone),
        );
        let status = find::status(r.status);
        let drawn = tf("hostReports.title", &[("date", &date), ("time", &time)]);
        let read = tf(
            "hostReports.title.said",
            &[
                ("date", &date),
                ("time", &time),
                ("status", &status.to_lowercase()),
            ],
        );
        let kind = match r.status {
            ReportStatus::Open => ReportTag::Accent,
            _ => ReportTag::Quiet,
        };
        let back = room.one.then(|| {
            Button::new("host-report-back", t("hostReports.back"))
                .size(ButtonSize::SettingsRow)
                .variant(ButtonVariant::Ghost)
                .icon(IconName::ChevronLeft)
                .on_click(cx.listener(|q, _, window, cx| q.close(window, cx)))
        });
        let close = (!room.one).then(|| {
            div()
                .id("host-report-close")
                .debug_selector(|| "host-report-close".to_owned())
                .a11y(Role::Button, t("hostReports.close"))
                .tab_index(0)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(super::len::CLOSE))
                .rounded(radius::MD)
                .cursor_pointer()
                .hover(|s| s.bg(color::HOVER))
                .focus_visible(|s| s.shadow(focus_ring()))
                .on_click(cx.listener(|q, _, window, cx| q.close(window, cx)))
                .child(
                    Icon::new(IconName::X)
                        .size(px(super::len::CLOSE_GLYPH))
                        .color(color::FG_2),
                )
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(super::len::GAP))
            .px(px(pads.x))
            .py(px(super::len::HEAD_Y))
            .border_b_1()
            .border_color(color::HAIRLINE)
            // Tab goes from the heading to the close button, or back first where the list is not beside it.
            .children(back)
            .child(
                title(drawn, read)
                    .flex_1()
                    .min_w_0()
                    .track_focus(&self.heading),
            )
            .child(report_tag(kind, status, None))
            .children(close)
    }

    /// All there is to read: one stop that scrolls with the arrows, with the controls inside it after.
    fn body(
        &mut self,
        r: &Report,
        pads: Pads,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let held = self.held(r.id);
        let words = Words::of(r.finding, held, self.kept.asked.words);
        let who = find::reporter(r, &self.ctx.state);
        let by = find::fill("hostReports.reportedBy", &[("name", vec![find::bold(who)])]);
        let message = self.message(r, words, width, window, cx);
        let place = self.place(r, held, width);
        let (scroll, own) = (self.body_scroll.clone(), self.reading.clone());
        div()
            .id("host-report-body")
            .a11y_group(t("hostReports.report"))
            .track_focus(&self.reading)
            .track_scroll(&self.body_scroll)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(pads.gap))
            .px(px(pads.x - 2.0))
            .py(px(pads.y - 2.0))
            // The ring lies inside: the card clips what is outside.
            .border_2()
            .border_color(gpui::transparent_black())
            .focus_visible(|s| s.border_color(color::ACCENT))
            .on_key_down(move |event, window, _| {
                let k = &event.keystroke;
                let to = reading_offset(
                    &k.key,
                    f32::from(scroll.offset().y),
                    f32::from(scroll.max_offset().y),
                    f32::from(scroll.bounds().size.height),
                );
                if let Some(y) = to.filter(|_| own.is_focused(window) && !k.modifiers.modified()) {
                    scroll.set_offset(point(gpui::Pixels::ZERO, px(y)));
                    window.refresh();
                }
            })
            .child(section(None).child(sentence(&by, width)))
            .child(place)
            .child(finding(r))
            // Last, so that a long one hides nothing under it.
            .child(message)
    }

    /// The message as it came with the report, or why it waits for a press.
    fn message(
        &mut self,
        r: &Report,
        words: Words,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let part = section(Some(t("hostReports.message")));
        let removed = |words: &'static str| {
            message_box()
                .border_dashed()
                .child(said(words, color::FG_3))
        };
        let Some(m) = &r.message else {
            return part
                .child(removed(t("hostReports.message.unread")))
                .into_any_element();
        };
        let show_files = |cx: &mut Context<Self>| {
            div().flex().child(
                Button::new("host-report-show-files", t("hostReports.files.show"))
                    .size(ButtonSize::SettingsRow)
                    .on_click(cx.listener(|q, _, window, cx| {
                        q.kept.asked.files = true;
                        // The button goes; the keyboard stays in the report.
                        window.focus(&q.reading, cx);
                        cx.notify();
                    })),
            )
        };
        // Said before the words are asked for, too.
        let kept_back = find::files_kept_back(self.held(r.id), m.files.len());
        let files_wait = !kept_back.is_empty() && !self.kept.asked.files;
        let kept_back = kept_back.into_iter().map(|words| {
            message_box()
                .border_dashed()
                .child(said(&words, color::FG_3))
        });
        match words {
            Words::Ask(why) => part.child(self.asker(why, false, cx)).children(kept_back),
            Words::Shown | Words::Revealed(_) => {
                let note = match words {
                    Words::Revealed(why) => Some(self.asker(why, true, cx)),
                    _ => None,
                };
                // Asked for, they are read out as they come, and nothing of them is left to read once they go.
                let live = matches!(words, Words::Revealed(_)).then_some(Live::Polite);
                let text = self.text((r, m), live, width, window, cx);
                let files = self.files(r, m, cx);
                let ask = files_wait.then(|| show_files(cx));
                part.children(note)
                    .child(text)
                    .children(files)
                    .children(kept_back)
                    .children(ask)
                    .children(self.previews(m))
                    .children(find::context(m).map(small))
            }
        }
        .into_any_element()
    }

    /// Why the words do not show by themselves, beside the button that shows them and hides them again. It stays, and the
    /// keyboard on it.
    fn asker(&self, why: find::Why, shown: bool, cx: &mut Context<Self>) -> gpui::Div {
        let words = if shown { why.said() } else { why.hides() };
        let button = Button::new("host-report-show", why.show())
            .size(ButtonSize::SettingsRow)
            .expanded(shown)
            .on_click(cx.listener(move |q, _, _, cx| {
                q.kept.asked.words = !shown;
                cx.notify();
            }));
        let sentence = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_start()
            .gap(px(super::len::BUTTON_GAP))
            .child(
                div().flex_none().pt(px(super::len::GLYPH_DROP)).child(
                    Icon::new(IconName::Info)
                        .size(px(super::len::NOTICE_GLYPH))
                        .color(color::FG_2),
                ),
            )
            .child(div().flex_1().min_w_0().child(said(words, color::FG_2)));
        message_box()
            .border_dashed()
            .border_color(color::LINE_STRONG)
            .px(px(super::len::NOTICE_X))
            .py(px(super::len::NOTICE_Y))
            .flex()
            .items_center()
            .gap(px(super::len::WIDE_GAP))
            .child(sentence)
            .child(div().flex_none().child(button))
    }

    /// The text, drawn as the message list draws it. A link opens as it does there; a name or a channel opens nothing.
    fn text(
        &mut self,
        (r, m): (&Report, &Reported),
        live: Option<Live>,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if m.body.trim().is_empty() {
            return message_box()
                .bg(color::SURFACE_2)
                .child(
                    said(t("hostReports.message.empty"), color::FG_3)
                        .when_some(live, |p, live| p.live(live)),
                )
                .into_any_element();
        }
        let parts = find::parts_of(&m.body, self.held(r.id), &self.ctx.state);
        let key = Self::row_key(r.id);
        let log = ui::ui(window, cx);
        if self.log.as_ref().is_none_or(|(l, _)| *l != log) {
            // Its links' menu and its spoilers are kept there.
            let sub = cx.observe(&log, |_, _, cx| cx.notify());
            self.log = Some((log.clone(), sub));
        }
        let acts = links::Acts::of(&log, &key, &parts, true, window, cx);
        let laid = body::layout_entering(
            &parts,
            width - 2.0 * BOX_X - 2.0,
            color::FG_BODY,
            0.0,
            None,
            Some((&acts, &**cx)),
        );
        let read = body::spoken_revealed(&parts, acts.revealed());
        message_box()
            .bg(color::SURFACE_2)
            .child(
                div()
                    .id("host-report-text")
                    .a11y_group(read)
                    .when_some(live, |p, live| p.live(live))
                    .relative()
                    .h(px(laid.height))
                    .children(laid.elements),
            )
            .children(links::menu(&log, &key, cx))
            .into_any_element()
    }

    /// The link previews that came with it, in words: nothing is fetched, and a card opens nothing. Only those that the
    /// message list shows under the text ([`previews::shown_previews`]): the others are counted.
    fn previews(&self, m: &Reported) -> Vec<AnyElement> {
        let shown = previews::shown_previews(&markdown::parse_cached(&m.body), &m.previews);
        let kept = match m.previews.len() - shown.len() {
            0 => None,
            1 => Some(t("hostReports.message.linkKept").to_owned()),
            n => Some(tf(
                "hostReports.message.linksKept",
                &[("n", &n.to_string())],
            )),
        };
        shown
            .into_iter()
            .map(|p| {
                let clean = previews::clean;
                let address = clean(p.url.trim_start_matches("https://"), 300);
                let (title, about) = (clean(&p.title, 300), clean(&p.description, 300));
                let read = [&title, &about, &address]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(". ");
                let row = |words: String, ink, strong: bool| {
                    let l = line(words, text::BTN, 17.0, ink).ellipsis();
                    if strong {
                        l.weight(font::WEIGHT_LABEL)
                    } else {
                        l
                    }
                };
                paragraph(
                    read,
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .px(px(super::len::BOX_X))
                        .py(px(super::len::BOX_Y))
                        .rounded(radius::MD)
                        .border_l_2()
                        .border_color(color::LINE_STRONG)
                        .bg(color::SURFACE_2)
                        .when(!title.is_empty(), |c| c.child(row(title, color::FG, true)))
                        .when(!about.is_empty(), |c| {
                            c.child(row(about, color::FG_2, false))
                        })
                        .child(row(address, color::FG_3, false)),
                )
                .max_w(px(super::len::WORDS_MAX))
                .into_any_element()
            })
            .chain(kept.map(|words| small(&words).into_any_element()))
            .collect()
    }

    /// Where it was written, and the way there while it shows there.
    fn place(&self, r: &Report, held: Option<Held>, width: f32) -> impl IntoElement + use<> {
        // Of a report that only names a message, the one it names may be another.
        let there = held
            .filter(|_| !find::names_only(r.finding))
            .and_then(MessageAt::of);
        section(Some(t("hostReports.where")))
            .child(sentence(&find::place(r, held, &self.ctx.state), width))
            .children(there.map(|at| {
                div().flex().child(
                    Button::new("host-report-go", t("hostReports.goTo"))
                        .size(ButtonSize::SettingsRow)
                        .icon(IconName::ArrowUpRight)
                        // Not as a listener: leaving empties this queue.
                        .on_click(move |_, window, cx| {
                            settings_host::go_to_message(at, window, cx);
                        }),
                )
            }))
    }
}

/// Whether the host could confirm that it is what was sent, and what that means.
fn finding(r: &Report) -> impl IntoElement + use<> {
    let (kind, words, icon) = match find::confirmed(r.finding) {
        true => (
            ReportTag::Ok,
            "hostReports.confirmed",
            IconName::CircleCheck,
        ),
        false => (
            ReportTag::Edge,
            "hostReports.notConfirmed",
            IconName::CircleDashed,
        ),
    };
    let sentence = find::finding(r.finding);
    section(None).child(paragraph(
        format!("{}. {sentence}", t(words)),
        div()
            .flex()
            .flex_col()
            .gap(px(super::len::NARROW_GAP))
            .child(div().flex().child(report_tag(kind, t(words), Some(icon))))
            .child(flow_paragraph(sentence, text::UI, 18.0, color::FG_2)),
    ))
}
