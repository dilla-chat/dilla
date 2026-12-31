//! Reporting a message to the people who run the host (protocol/09 § Reports): the dialog that says what is sent before it
//! is sent, and how the press ended.
//!
//! The dialog keeps the message as it drew it ([`Reporting::shown`]) and hands that over at the press; the client sends
//! nothing when the message is another one or reads differently by then. Nothing here is logged.

use std::cell::RefCell;
use std::future::Future;
use std::ops::Range;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::Client;
use dilla_client::features::attachments::safe_name;
use dilla_client::features::preview::LinkPreview;
use dilla_client::features::reports::{Filing, Shown};
use dilla_client::state::messages::Attachment;
use dilla_client::state::{
    AppState, ChannelId, Member, MessageId, TimelineItem, TimelineItemState, UserId,
};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    ScrollHandle, Styled, Window, div, linear_color_stop, linear_gradient,
};

use dilla_desktop_ui::a11y::{Accessible, Live, Role};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::dialog::{Dialog, DialogKind, InitialFocus, Reading};
use dilla_desktop_ui::icon::Icon;
use dilla_desktop_ui::icon_names::IconName;
use dilla_desktop_ui::text::{flow_paragraph, line, wrap_ranges};
use dilla_desktop_ui::tokens::{color, font, radius, text};

use super::anew::{self, Edited, Now};
use super::css::len;
use super::ui::{self, MessageUi};
use crate::format;
use crate::screens::shell::Clock;
use crate::screens::timeline::{author_book_in, is_community_bot, user_name};
use crate::slots::SlotCx;
use crate::strings::{t, tf};

pub type Answer<T> = Pin<Box<dyn Future<Output = T>>>;

/// Who files a report: a client's [`dilla_client::features::reports::Reports`], or a test's own.
pub trait Filer {
    fn file(&self, channel: ChannelId, seq: u64, shown: Shown) -> Answer<Filing>;
    /// When this device first reported the message, in unix seconds.
    fn reported_at(&self, channel: ChannelId, seq: u64) -> Answer<Option<u64>>;
    /// Whether an earlier report of `msg` may have arrived without a sure answer. Asked before a press: from then on that
    /// press may have, too.
    fn may_have_arrived(&self, msg: MessageId) -> bool;
}

struct ClientFiler(Rc<Client>);

impl Filer for ClientFiler {
    fn file(&self, channel: ChannelId, seq: u64, shown: Shown) -> Answer<Filing> {
        let reports = self.0.reports();
        Box::pin(async move {
            let press = reports.file_report(channel, seq, shown);
            press.wait().await.unwrap_or(Filing::Unknown)
        })
    }

    fn reported_at(&self, channel: ChannelId, seq: u64) -> Answer<Option<u64>> {
        let reports = self.0.reports();
        Box::pin(async move { reports.reported_at(channel, seq).wait().await.ok()? })
    }

    fn may_have_arrived(&self, msg: MessageId) -> bool {
        self.0.reports().may_have_arrived(msg)
    }
}

thread_local! {
    static TEST_FILER: RefCell<Option<Rc<dyn Filer>>> = const { RefCell::new(None) };
}

/// Makes `filer` take every report of this thread (tests and fixtures only).
#[doc(hidden)]
pub fn set_test_filer(filer: Option<Rc<dyn Filer>>) {
    TEST_FILER.with(|f| *f.borrow_mut() = filer);
}

fn filer_for(client: Option<&Rc<Client>>) -> Option<Rc<dyn Filer>> {
    TEST_FILER
        .with(|f| f.borrow().clone())
        .or_else(|| client.map(|c| Rc::new(ClientFiler(c.clone())) as Rc<dyn Filer>))
}

/// Where the dialog is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportStep {
    /// It says what is sent, and asks.
    Ask,
    Sending,
    /// [`Filing::Offline`] and [`Filing::Unknown`] still show the question, with the way to try again;
    /// [`Filing::Changed`] never stands here, as the dialog asks anew.
    Ended(Filing),
}

/// A piece of what the dialog says.
#[derive(Clone, PartialEq, Eq)]
pub enum Part {
    /// `bold` is in characters.
    Text {
        text: String,
        bold: Range<usize>,
    },
    Heading(&'static str),
    Row {
        label: String,
        text: String,
        bold: Range<usize>,
    },
    /// The message itself, and what is said of its edit.
    Message {
        text: String,
        note: Option<String>,
        /// [`Self::note`] when the box does not show all of the text: with how long it is.
        cut: String,
    },
}

impl Part {
    fn text(text: impl Into<String>) -> Self {
        Self::Text {
            text: text.into(),
            bold: 0..0,
        }
    }

    fn row(label: impl Into<String>, text: impl Into<String>) -> Self {
        Self::Row {
            label: label.into(),
            text: text.into(),
            bold: 0..0,
        }
    }

    /// The words, for a screen reader: all of a message, also where the box, `width` wide with its label, cuts it.
    fn words(&self, width: f32) -> String {
        match self {
            Self::Text { text, .. } => text.clone(),
            Self::Heading(text) => (*text).to_owned(),
            Self::Row { label, text, .. } => format!("{label}: {text}"),
            Self::Message { text, note, cut } => {
                let label = t("report.message");
                let note = match is_cut(text, width) {
                    true => cut,
                    false => note.as_deref().unwrap_or_default(),
                };
                format!("{label}: {text}\n{note}")
            }
        }
    }
}

/// Whether a message is too long for its box, in a dialog whose text is `width` wide.
fn is_cut(text: &str, width: f32) -> bool {
    is_long(text, value_width(width))
}

/// Whether a message is too long for a box `width` wide.
pub(super) fn is_long(text: &str, width: f32) -> bool {
    wrap_ranges(text, text::SM, width - 2.0 * BOX_X - 2.0).len() > BOX_LINES
}

/// `head` and then `tail` in bold.
fn then_bold(head: &str, tail: &str) -> (String, Range<usize>) {
    let text = format!("{head} {tail}");
    let end = text.chars().count();
    (text, end - tail.chars().count()..end)
}

/// What the dialog knows of the message it asks about.
struct Subject {
    parts: Vec<Part>,
    /// `#general`, or the conversation with somebody.
    place: String,
    /// The author, if they can be blocked and are not.
    blockable: Option<String>,
    /// The files and previews it has: "its files and its link preview".
    extras: String,
}

/// The message asked about, from the press on its menu entry to the end of the dialog. No `Debug`: it holds the text.
pub struct Reporting {
    channel: ChannelId,
    seq: u64,
    /// The message as the dialog drew it, and nothing read later: this is what a press reports.
    shown: Shown,
    subject: Subject,
    step: ReportStep,
    edited: Edited,
    /// A press before the last one ended without a sure answer: nothing the dialog says of the last one may deny it.
    doubt: bool,
    earlier: Option<u64>,
    clock: Clock,
    pub(super) client: Option<Rc<Client>>,
    /// The message's row, which gets the focus back.
    back: Option<FocusHandle>,
    text: FocusHandle,
    scroll: ScrollHandle,
    cancel: FocusHandle,
    /// Report, or the one button of a result.
    act: FocusHandle,
}

impl Reporting {
    pub fn step(&self) -> ReportStep {
        self.step
    }

    /// The lines over the text: that the message was edited meanwhile, and that it was reported before.
    pub fn notes(&self) -> Vec<String> {
        let edited = match self.edited {
            Edited::No => None,
            Edited::Waiting => {
                Some(self.sure_or("report.changed.waiting", "report.changed.waiting.again"))
            }
            Edited::Shown => Some(self.sure_or("report.changed", "report.changed.again")),
        };
        let earlier = self.earlier.map(|at| {
            let zone = |secs: i64| self.clock.offset(secs.max(0));
            tf(
                "report.earlier",
                &[
                    ("date", &format::day_in(at, &zone, &format::date_locale())),
                    ("time", &format::time_in(at, &zone)),
                ],
            )
        });
        edited.into_iter().chain(earlier).collect()
    }

    /// All the dialog says while it asks, in order, with its text `width` wide.
    pub fn says(&self, width: f32) -> Vec<String> {
        let parts = self.subject.parts.iter().map(|p| p.words(width));
        self.notes().into_iter().chain(parts).collect()
    }

    /// What of the dialog has the focus (tests).
    #[doc(hidden)]
    pub fn focused(&self, window: &Window) -> Option<&'static str> {
        [
            ("text", &self.text),
            ("cancel", &self.cancel),
            ("act", &self.act),
        ]
        .into_iter()
        .find_map(|(name, h)| h.is_focused(window).then_some(name))
    }

    fn asks(&self) -> bool {
        self.step != ReportStep::Sending && self.result().is_none()
    }

    /// Whether the message's removal ends it: while it asks, for the first time or again. Not while a report is on its way.
    fn follows(&self) -> bool {
        self.asks()
    }

    /// The report ended in `how`. The words are kept no longer than the dialog may ask again.
    fn end(&mut self, how: Filing) {
        self.step = ReportStep::Ended(how);
        if !self.asks() {
            self.shown.body.clear();
            self.subject.parts.clear();
        }
    }

    /// The words of `sure`, or those of `doubt` once an earlier press may have arrived.
    fn sure_or(&self, sure: &str, doubt: &str) -> String {
        if self.doubt {
            tf(doubt, &[("earlier", t("report.earlierTry"))])
        } else {
            t(sure).to_owned()
        }
    }

    /// Why the last press did not end the question.
    fn failed(&self) -> Option<String> {
        match self.step {
            ReportStep::Ended(Filing::Offline) => {
                Some(self.sure_or("report.offline", "report.offline.again"))
            }
            ReportStep::Ended(Filing::Unknown) => Some(
                [
                    Some(t("report.unknown")),
                    self.doubt.then(|| t("report.earlierTry")),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" "),
            ),
            _ => None,
        }
    }
}

/// The people `channel`'s authors are named from. `None` for a channel this account does not have.
fn book(state: &Arc<AppState>, channel: ChannelId) -> Option<Arc<[Member]>> {
    // A DM has no `Channel` in the state.
    let place = match state.dms.get(channel) {
        Some(_) => None,
        None => Some(state.channel(channel)?.community_id),
    };
    Some(author_book_in(state, place))
}

/// Whether `item` in `ctx`'s channel can be reported: a readable stored message of somebody else. The Bot's own posts
/// cannot; a person who only claims to be a Bot can be reported like anybody.
pub fn may_report(item: &TimelineItem, ctx: &SlotCx) -> bool {
    let Some(book) = ctx.channel.and_then(|c| book(&ctx.state, c)) else {
        return false;
    };
    item.state == TimelineItemState::Ok
        && item.msg_id.is_some()
        && item.seq.is_some()
        && !item.mine(ctx.state.account.user_id)
        && !is_community_bot(&book, item)
}

/// Asks whether to report `item`. `back` is the message's row. Nothing happens while another report is being sent.
pub fn ask_report(
    ctx: &SlotCx,
    item: &TimelineItem,
    back: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(h) = ui::handle(window, cx) {
        h.update(cx, |ui, cx| ui.ask_report(ctx, item, back, window, cx));
    }
}

/// The people's and the servers' words, on one line and without hidden characters.
pub(super) fn plain(words: &str) -> String {
    super::previews::clean(words, 2048)
}

/// "a", "a and b", "a, b and c".
fn listed(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [head @ .., last] => tf("report.and", &[("a", &head.join(", ")), ("b", last)]),
    }
}

/// `n` in groups of three digits.
pub(crate) fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{a0}');
        }
        out.push(d);
    }
    out
}

/// What is said of the files. `None` without any.
fn files_part(files: &[Attachment]) -> Option<Part> {
    let names: Vec<String> = files
        .iter()
        .map(|f| plain(&safe_name(&f.name, t("shell.attachment.unnamed"))))
        .collect();
    let (label, body, open) = match files.len() {
        0 => return None,
        1 => (
            t("report.file").to_owned(),
            "report.file.body",
            "report.file.open",
        ),
        n => (
            tf("report.files", &[("n", &n.to_string())]),
            "report.files.body",
            if n == 2 {
                "report.files.both"
            } else {
                "report.files.open"
            },
        ),
    };
    let (text, bold) = then_bold(&tf(body, &[("names", &listed(&names))]), t(open));
    Some(Part::Row { label, text, bold })
}

/// What is said of the link previews. `None` without any.
fn previews_part(previews: &[LinkPreview]) -> Option<Part> {
    let addresses: Vec<String> = previews
        .iter()
        .map(|p| plain(p.url.strip_prefix("https://").unwrap_or(&p.url)))
        .collect();
    let label = match previews.len() {
        0 => return None,
        1 => t("report.preview").to_owned(),
        n => tf("report.previews", &[("n", &n.to_string())]),
    };
    let said = tf("report.preview.body", &[("address", &listed(&addresses))]);
    Some(Part::row(label, said))
}

/// The message itself. `extras` are its files and previews: an edit carries none, so with them the first version goes
/// along (the core's `report_bodies`).
fn message_part(text: String, edited: bool, extras: &[String]) -> Part {
    let count = match text.chars().count() {
        1 => t("report.message.one").to_owned(),
        n => tf("report.message.all", &[("n", &grouped(n))]),
    };
    let first = (edited && !extras.is_empty()).then(|| {
        let all = [&[t("report.extras.text").to_owned()], extras].concat();
        tf("report.message.first", &[("extras", &listed(&all))])
    });
    let versions = first.as_deref().unwrap_or(t("report.message.earlier"));
    let cut = format!("{count} {versions}");
    let note = first.clone().or_else(|| edited.then(|| cut.clone()));
    if text.trim().is_empty() && note.is_none() {
        return Part::row(t("report.message"), t("report.message.empty"));
    }
    Part::Message { text, note, cut }
}

fn subject(state: &Arc<AppState>, channel: ChannelId, item: &TimelineItem) -> Subject {
    let dm = state.dms.get(channel);
    let row = state.channel(channel);
    let name = |user: UserId| {
        let members = book(state, channel).unwrap_or_default();
        if members.iter().any(|m| m.user_id == user) {
            return Some(plain(&user_name(
                state,
                &members,
                row.map(|c| c.community_id),
                user,
            )));
        }
        // Somebody who shares no server with this account: their conversation has their name.
        let peer = dm.filter(|dm| dm.peer(state.account.user_id) == Some(user));
        peer.map(|dm| plain(&crate::screens::dms::names::dm_title(state, dm)))
    };
    let author = item.sender_user.and_then(name);
    let place = match dm {
        Some(dm) => {
            let name = crate::screens::dms::names::dm_title(state, dm);
            tf("report.place.dm", &[("name", &plain(&name))])
        }
        None => format!("#{}", plain(row.map_or("", |c| c.name.as_str()))),
    };
    let community = row.and_then(|c| state.communities.iter().find(|s| s.id == c.community_id));

    let what = t("report.lead.what");
    let lead = tf("report.lead", &[("what", what), ("place", &place)]);
    let from = lead.split(what).next().unwrap_or_default().chars().count();
    let mut parts = vec![
        Part::Text {
            text: lead,
            bold: from..from + what.chars().count(),
        },
        Part::Heading(t("report.readers")),
    ];

    let who = match (dm, community) {
        (None, Some(server)) => tf("report.readers.server", &[("server", &plain(&server.name))]),
        _ => t("report.readers.dm").to_owned(),
    };
    let runs_it = if state.reports.features.withholds_reports() {
        t("report.readers.withheld").to_owned()
    } else {
        match author.as_deref().filter(|_| dm.is_some()) {
            Some(name) => tf("report.readers.named", &[("name", name)]),
            None => t("report.readers.author").to_owned(),
        }
    };
    parts.push(Part::text(format!("{who} {runs_it}")));
    parts.push(Part::Heading(t("report.sent")));

    let (files, previews) = (&item.attachments, &item.previews);
    let mut extras = Vec::new();
    match files.len() {
        0 => {}
        1 => extras.push(t("report.extras.file").to_owned()),
        _ => extras.push(t("report.extras.files").to_owned()),
    }
    match previews.len() {
        0 => {}
        1 => extras.push(t("report.extras.preview").to_owned()),
        _ => extras.push(t("report.extras.previews").to_owned()),
    }
    let body = super::mentions::written_text(state, Some(channel), &item.body);
    parts.push(message_part(body, item.edited, &extras));
    parts.extend(files_part(files));
    parts.extend(previews_part(previews));

    let in_thread = state
        .threads
        .threads
        .values()
        .any(|d| d.channel == channel && d.replies.iter().any(|r| r.msg_id == item.msg_id));
    let find = match (item.reply.is_some(), in_thread) {
        (false, false) => "report.find.body",
        (true, false) => "report.find.reply",
        (false, true) => "report.find.thread",
        (true, true) => "report.find.both",
    };
    parts.push(Part::row(t("report.find"), t(find)));
    parts.push(Part::row(t("report.you"), t("report.you.body")));
    parts.push(Part::Heading(t("report.notSent")));
    parts.push(Part::text(t(if dm.is_some() {
        "report.notSent.dm"
    } else {
        "report.notSent.server"
    })));
    let last = t("report.final");
    parts.push(Part::Text {
        text: last.to_owned(),
        bold: 0..last.chars().count(),
    });

    let blocked = item.sender_user.is_some_and(|u| state.blocked.contains(&u));
    Subject {
        parts,
        place,
        blockable: author.filter(|_| !blocked),
        extras: listed(&extras),
    }
}

impl MessageUi {
    fn ask_report(
        &mut self,
        ctx: &SlotCx,
        item: &TimelineItem,
        back: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(channel), Some(msg), Some(seq)) = (ctx.channel, item.msg_id, item.seq) else {
            return;
        };
        let sending = |r: &Reporting| r.step == ReportStep::Sending;
        if !may_report(item, ctx) || self.reporting.as_ref().is_some_and(sending) {
            return;
        }
        self.menu = None;
        if let Some(filer) = filer_for(ctx.client.as_ref()) {
            let earlier = filer.reported_at(channel, seq);
            cx.spawn_in(window, async move |this, cx| {
                let at = earlier.await;
                let _ = this.update(cx, |ui, cx| {
                    if let Some(r) = ui.reporting.as_mut().filter(|r| r.shown.msg == msg) {
                        r.earlier = at;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        self.reporting = Some(Reporting {
            channel,
            seq,
            shown: Shown {
                msg,
                body: item.body.clone(),
            },
            subject: subject(&ctx.state, channel, item),
            step: ReportStep::Ask,
            edited: Edited::No,
            doubt: false,
            earlier: None,
            clock: ctx.clock,
            client: ctx.client.clone(),
            back,
            text: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            cancel: cx.focus_handle().tab_stop(true),
            act: cx.focus_handle().tab_stop(true),
        });
        cx.notify();
    }

    /// Closes the dialog and gives the row its focus back. Nothing closes while the report is being sent.
    pub fn close_report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.reporting.take_if(|r| r.step != ReportStep::Sending) {
            if let Some(back) = r.back {
                back.focus(window, cx);
            }
            cx.notify();
        }
    }

    /// The press on Report.
    pub fn send_report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self
            .reporting
            .as_mut()
            .filter(|r| r.asks() && r.edited != Edited::Waiting)
        else {
            return;
        };
        // A fixture without a filer: nothing is sent.
        let Some(filer) = filer_for(r.client.as_ref()) else {
            return;
        };
        r.step = ReportStep::Sending;
        r.edited = Edited::No;
        r.doubt = filer.may_have_arrived(r.shown.msg);
        // Both buttons are off, so the focus stays in the dialog on its one line.
        r.text.focus(window, cx);
        let answer = filer.file(r.channel, r.seq, r.shown.clone());
        cx.spawn_in(window, async move |this, cx| {
            let how = answer.await;
            let _ = this.update_in(cx, |ui, window, cx| ui.report_answered(how, window, cx));
        })
        .detach();
        cx.notify();
    }

    fn report_answered(&mut self, how: Filing, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self
            .reporting
            .as_mut()
            .filter(|r| r.step == ReportStep::Sending)
        else {
            return;
        };
        if how == Filing::Changed {
            r.step = ReportStep::Ask;
            r.edited = Edited::Waiting;
            r.scroll.set_offset(gpui::Point::default());
            r.cancel.focus(window, cx);
            self.reread_report(window, cx);
        } else {
            r.end(how);
            r.act.focus(window, cx);
        }
        cx.notify();
    }

    /// Whether the dialog follows the message: it asks about it, and may be waiting to show an edit.
    pub(super) fn report_follows(&self) -> bool {
        self.reporting.as_ref().is_some_and(Reporting::follows)
    }

    /// After a press that found the message edited: shows how it reads now, once the timeline does. And a message that is
    /// removed while the dialog asks about it takes its words with it: there is nothing to report any more.
    pub(super) fn reread_report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.report_follows() {
            return;
        }
        let (Some(state), Some(r)) = (self.latest(), self.reporting.as_mut()) else {
            return;
        };
        match anew::now(&state, r.channel, r.shown.msg, &r.shown.body) {
            Some(Now::Gone) => {
                if let Some(filer) = filer_for(r.client.as_ref()) {
                    r.doubt |= filer.may_have_arrived(r.shown.msg);
                }
                r.edited = Edited::No;
                r.end(Filing::TooLate);
                r.act.focus(window, cx);
            }
            // An edit is shown after the press that finds it, and not while the person reads.
            Some(Now::Reads(_)) if r.edited != Edited::Waiting => return,
            Some(Now::Reads(item)) => {
                r.shown.body = item.body.clone();
                r.subject = subject(&state, r.channel, item);
                r.edited = Edited::Shown;
            }
            None => return,
        }
        cx.notify();
    }
}

/// The width of a result, and of the wait for one.
pub(super) const NARROW: f32 = 440.0;
/// The label's column in "What is sent", and the gap after it.
const LABEL: f32 = 104.0;
const LABEL_GAP: f32 = 12.0;
const LINE: f32 = 18.0;
/// The box of the message: the sides inside its edge, a line, and the lines it shows whole. A longer text is cut at
/// [`BOX_CUT`] and fades out over the last [`BOX_FADE`].
const BOX_X: f32 = 10.0;
const BOX_LINE: f32 = 19.0;
const BOX_LINES: usize = 4;
const BOX_CUT: f32 = 86.0;
const BOX_FADE: f32 = 28.0;

/// The width beside a row's label, in a dialog whose text is `width` wide.
fn value_width(width: f32) -> f32 {
    width - LABEL - LABEL_GAP
}

pub fn dialog(ui: &Entity<MessageUi>, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let r = ui.read(cx).reporting.as_ref()?;
    let close = ui.clone();
    let on_close = move |window: &mut Window, cx: &mut App| {
        close.update(cx, |ui, cx| ui.close_report(window, cx));
    };
    Some(match r.result() {
        Some(result) => {
            let done = Button::new("message-report-done", result.button)
                .variant(if result.taken {
                    ButtonVariant::Accent
                } else {
                    ButtonVariant::Ghost
                })
                .size(ButtonSize::Dialog)
                .focus_handle(&r.act)
                .on_click({
                    let on_close = on_close.clone();
                    move |_, window, cx| on_close(window, cx)
                });
            Dialog::new("message-report", result.title, result.button)
                .width(NARROW)
                .show_default_close(false)
                .initial_focus(InitialFocus::Handle(r.act.clone()))
                .body(result_body(&result))
                .footer(crate::tracked_focus("message-report-done", &r.act, done))
                .on_close(on_close)
                .into_any_element()
        }
        None => {
            let sending = r.step == ReportStep::Sending;
            let press = ui.clone();
            let confirm = Button::new("message-report-confirm", t("report.confirm"))
                .variant(ButtonVariant::Accent)
                .size(ButtonSize::Dialog)
                .focus_handle(&r.act)
                .disabled(sending || r.edited == Edited::Waiting)
                .on_click(move |_, window, cx| {
                    press.update(cx, |ui, cx| ui.send_report(window, cx));
                });
            let dialog = Dialog::new("message-report", t("report.title"), t("report.cancel"))
                .close_handle(&r.cancel)
                .can_close(!sending)
                .footer(crate::tracked_focus(
                    "message-report-confirm",
                    &r.act,
                    confirm,
                ))
                .on_close(on_close);
            if sending {
                dialog
                    .width(NARROW)
                    .initial_focus(InitialFocus::Handle(r.text.clone()))
                    .body(sending_body(r))
                    .into_any_element()
            } else {
                let width = DialogKind::Form.body_width(f32::from(window.viewport_size().width));
                asking(r, dialog, width).into_any_element()
            }
        }
    })
}

/// The question: all that is sent, and why the last press did not end it.
fn asking(r: &Reporting, dialog: Dialog, width: f32) -> Dialog {
    let mut body = div().flex().flex_col().gap(len(12.0));
    for (n, note) in r.notes().into_iter().enumerate() {
        body = body.child(anew::note_line(("message-report-note", n), note));
    }
    // The rows of the list stand closer together than the paragraphs.
    let row = |p: &Part| matches!(p, Part::Row { .. } | Part::Message { .. });
    for group in r.subject.parts.chunk_by(|a, b| row(a) && row(b)) {
        let group = group.iter().map(|part| draw(part, width));
        body = body.child(div().flex().flex_col().gap(len(8.0)).children(group));
    }
    let failed = r.failed();
    let dialog = dialog
        .initial_focus(if failed.is_some() {
            InitialFocus::Handle(r.act.clone())
        } else {
            InitialFocus::Close
        })
        .reading(Reading {
            label: t("report.label").into(),
            text: r.says(width).join("\n").into(),
            focus: r.text.clone(),
            scroll: r.scroll.clone(),
        })
        .body(body);
    match failed {
        Some(why) => dialog.strip(super::removal::alert_line("message-report-failed", why)),
        None => dialog,
    }
}

fn draw(part: &Part, width: f32) -> AnyElement {
    let words = |text: &str, bold: &Range<usize>, width: f32| {
        super::bold_paragraph(
            text,
            bold.clone(),
            (color::FG_2, font::WEIGHT_BODY),
            (color::FG, font::WEIGHT_LABEL),
            LINE,
            width,
        )
    };
    let value = value_width(width);
    let row = |label: &str, value: AnyElement| {
        div()
            .flex()
            .gap(len(LABEL_GAP))
            .child(div().flex_none().w(len(LABEL)).child(flow_paragraph(
                label.to_owned(),
                text::UI,
                LINE,
                color::FG_STRONG,
            )))
            .child(div().flex_1().min_w_0().child(value))
            .into_any_element()
    };
    match part {
        Part::Text { text, bold } => words(text, bold, width),
        Part::Heading(label) => line(label.to_uppercase(), text::MICRO, 14.0, color::FG_3)
            .weight(font::WEIGHT_LABEL)
            .tracking(crate::screens::LABEL_TRACKING_WIDE)
            .into_any_element(),
        Part::Row { label, text, bold } => row(label, words(text, bold, value)),
        Part::Message { text, note, cut } => {
            let is_cut = is_cut(text, width);
            let note = if is_cut { Some(cut) } else { note.as_ref() };
            row(
                t("report.message"),
                div()
                    .flex()
                    .flex_col()
                    .gap(len(4.0))
                    .child(crate::tracked_box(
                        "message-report-text",
                        quoted(text, is_cut),
                    ))
                    .children(
                        note.map(|note| flow_paragraph(note.clone(), text::XS, 16.0, color::FG_2)),
                    )
                    .into_any_element(),
            )
        }
    }
}

/// The message in its box.
pub(super) fn quoted(text: &str, is_cut: bool) -> gpui::Div {
    quoted_on(color::SURFACE_2, text, is_cut)
}

/// The same on another `ground`.
pub(super) fn quoted_on(ground: gpui::Hsla, text: &str, is_cut: bool) -> gpui::Div {
    let quote = div()
        .relative()
        .border_1()
        .border_color(color::HAIRLINE_2)
        .rounded(radius::LG)
        .bg(ground)
        .px(len(BOX_X))
        .py(len(8.0))
        .child(flow_paragraph(
            text.to_owned(),
            text::SM,
            BOX_LINE,
            color::FG_BODY,
        ));
    if !is_cut {
        return quote;
    }
    quote.max_h(len(BOX_CUT)).overflow_hidden().child(
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(len(BOX_FADE))
            .rounded_b(radius::LG)
            .bg(linear_gradient(
                180.0,
                linear_color_stop(ground.opacity(0.0), 0.0),
                linear_color_stop(ground, 1.0),
            )),
    )
}

/// A 14px glyph beside a paragraph's first line.
pub(super) fn beside(
    icon: IconName,
    tint: gpui::Hsla,
    words: String,
    tone: gpui::Hsla,
) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap(len(8.0))
        .child(
            div()
                .flex_none()
                .pt(len(2.0))
                .child(Icon::new(icon).size(len(14.0)).color(tint)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(flow_paragraph(words, text::UI, LINE, tone)),
        )
        .into_any_element()
}

fn sending_body(r: &Reporting) -> AnyElement {
    let said = t("report.sending");
    div()
        .flex()
        .flex_col()
        .gap(len(12.0))
        .child(
            div()
                .id("message-report-sending")
                .a11y(Role::Status, said)
                .live(Live::Polite)
                .track_focus(&r.text)
                .child(flow_paragraph(said, text::UI, LINE, color::FG)),
        )
        .child(flow_paragraph(
            t("report.sending.body"),
            text::UI,
            LINE,
            color::FG_2,
        ))
        .into_any_element()
}

/// What the dialog says when a press is over.
pub struct ReportResult {
    pub title: &'static str,
    pub first: String,
    pub rest: Vec<String>,
    pub button: &'static str,
    taken: bool,
}

/// `None` for an ending that asks again.
fn result_of(r: &Reporting, how: Filing) -> Option<ReportResult> {
    let place = [("place", r.subject.place.as_str())];
    let extras = [("extras", r.subject.extras.as_str())];
    let block = |key: &str| {
        let name = r.subject.blockable.as_deref()?;
        Some(tf(key, &[("name", name)]))
    };
    let earlier = r.doubt.then(|| t("report.earlierTry").to_owned());
    let taken = |title, first: &str, rest: Option<String>| ReportResult {
        title,
        first: first.to_owned(),
        rest: rest
            .into_iter()
            .chain(earlier.clone())
            .chain([tf("report.done.quiet", &place)])
            .chain(block("report.done.block"))
            .collect(),
        button: t("report.done.close"),
        taken: true,
    };
    let part = |why| {
        taken(
            t("report.part.title"),
            t("report.part.body"),
            Some(tf(why, &extras)),
        )
    };
    Some(match how {
        Filing::Sent => taken(t("report.done.title"), t("report.done.body"), None),
        Filing::SentPart => part("report.part.refused"),
        Filing::SentRestUnknown => part("report.part.unknown"),
        Filing::NotTaken => ReportResult {
            title: if r.doubt {
                t("report.refused.title.again")
            } else {
                t("report.refused.title")
            },
            first: r.sure_or("report.refused.body", "report.refused.body.again"),
            rest: vec![tf("report.refused.why", &place)],
            button: t("report.close"),
            taken: false,
        },
        Filing::TooLate => ReportResult {
            title: t("report.late.title"),
            first: r.sure_or("report.late.body", "report.late.body.again"),
            rest: block("report.late.block").into_iter().collect(),
            button: t("report.close"),
            taken: false,
        },
        Filing::Changed | Filing::Offline | Filing::Unknown => return None,
    })
}

impl Reporting {
    /// What the dialog says of a press that is over, if one is.
    pub fn result(&self) -> Option<ReportResult> {
        match self.step {
            ReportStep::Ended(how) => result_of(self, how),
            ReportStep::Ask | ReportStep::Sending => None,
        }
    }
}

fn result_body(result: &ReportResult) -> AnyElement {
    let (icon, tint) = if result.taken {
        (IconName::Check, color::OK)
    } else {
        (IconName::Info, color::FG_STRONG)
    };
    let first = beside(icon, tint, result.first.clone(), color::FG);
    // The painted paragraphs are no nodes of their own: the status says all of them, once.
    let said: Vec<&str> = std::iter::once(&result.first)
        .chain(&result.rest)
        .map(String::as_str)
        .collect();
    div()
        .id("message-report-result")
        .a11y(
            Role::Status,
            format!("{}. {}", result.title, said.join(" ")),
        )
        .live(Live::Polite)
        .flex()
        .flex_col()
        .gap(len(12.0))
        .child(first)
        .children(
            result
                .rest
                .iter()
                .map(|p| flow_paragraph(p.clone(), text::UI, LINE, color::FG_2)),
        )
        .into_any_element()
}
