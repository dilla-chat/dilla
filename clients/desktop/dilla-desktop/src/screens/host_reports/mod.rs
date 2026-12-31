//! The reports that members filed, for the people who run the host: the first page of the settings' Host side
//! (`settings_host`).
//!
//! **What is kept.** A report is another person's message in the clear, with the keys of its files. All of it is in the
//! page's [`Queue`] and nowhere else: no log, no notification, no title. The queue is emptied when the page or the
//! settings are left, when the account does not run the host any more, when the client is let go of (a sign-out, another
//! host) and when the host refuses the queue ([`forget`], [`Queue::follow`]).
//!
//! **What the host refuses.** The settings keep the page on show then (board q04), and take the side away when the person
//! leaves it.

mod desk;
mod files;
pub mod find;
mod list;
mod note;
mod open;

/// The Reports page's lengths, in the px of its design (the Reports board of the moderation return): every length the page
/// draws is one of these, a `tokens::*` value or its layout (R21).
mod len {
    /// Between the parts of a row, of the filter bar and of the empty card.
    pub const GAP: f32 = 10.0;
    /// Between a glyph and its words, and between the parts of a report.
    pub const NARROW_GAP: f32 = 6.0;
    /// Between buttons, and between a notice's glyph and its words.
    pub const BUTTON_GAP: f32 = 8.0;
    /// Between the parts of the open report's notice.
    pub const WIDE_GAP: f32 = 12.0;
    /// A file's card and a quoted message's box: their padding.
    pub const BOX_X: f32 = 10.0;
    pub const BOX_Y: f32 = 8.0;
    /// The list's empty line: its padding.
    pub const EMPTY_X: f32 = 16.0;
    pub const EMPTY_Y: f32 = 28.0;
    /// The list's foot: its padding.
    pub const FOOT_X: f32 = 14.0;
    pub const FOOT_Y: f32 = 9.0;
    /// Under the line that says the list is gone, and under the filter bar.
    pub const UNDER: f32 = 10.0;
    /// A small glyph's drop to its line's first baseline; a file's trouble line's room over it.
    pub const GLYPH_DROP: f32 = 2.0;
    pub const TROUBLE_TOP: f32 = 3.0;
    /// Glyphs: a file without a preview, the empty list's inbox, an info note, an alert, the close button's cross.
    pub const FILE_GLYPH: f32 = 15.0;
    pub const EMPTY_GLYPH: f32 = 22.0;
    pub const INFO_GLYPH: f32 = 12.0;
    pub const NOTICE_GLYPH: f32 = 14.0;
    pub const ALERT_GLYPH: f32 = 13.0;
    pub const CLOSE_GLYPH: f32 = 14.0;
    /// The open report: a line of its words, the close button, the header's padding, the notice's padding, the widest words.
    pub const LINE_MIN: f32 = 18.0;
    pub const CLOSE: f32 = 28.0;
    pub const HEAD_Y: f32 = 12.0;
    pub const NOTICE_X: f32 = 12.0;
    pub const NOTICE_Y: f32 = 10.0;
    pub const WORDS_MAX: f32 = 420.0;
}

pub use desk::{Desk, set_test_desk};

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dilla_client::features::reports::{Held, HeldFiles, Report, ReportPage, ReportStatus};
use dilla_client::features::server_admin::AdminError;
use dilla_client::state::ReportId;
use dilla_desktop_ui::a11y::announce;
use dilla_desktop_ui::components::settings::frame::{self, section_head};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Image, InteractiveElement, IntoElement,
    ParentElement, Render, ScrollHandle, Styled, Subscription, Task, WeakEntity, Window, WindowId,
    div, px,
};

use crate::screens::messages::ui::MessageUi;
use crate::screens::settings_host;
use crate::slots::{SectionId, SlotCx};
use crate::strings::t;

/// The reports of one page.
const PAGE: usize = 100;
/// After a change on this device the messages are looked for again, at most this often and a little slower the more
/// reports are loaded.
const LOOK_AGAIN: Duration = Duration::from_secs(1);
const LOOK_AGAIN_EACH: Duration = Duration::from_millis(4);
/// The same without a change that the app draws: a removal in a conversation that is not open makes none.
const LOOK_AGAIN_ANYWAY: Duration = Duration::from_secs(10);
/// While it is not known what was removed.
const LOOK_AGAIN_OPEN: Duration = Duration::from_secs(3);

/// Which reports the list shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    Open,
    Resolved,
    Dismissed,
    All,
}

impl Filter {
    const EACH: [Self; 4] = [Self::Open, Self::Resolved, Self::Dismissed, Self::All];

    fn id(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Resolved => "resolved",
            Self::Dismissed => "dismissed",
            Self::All => "all",
        }
    }

    fn of(id: &str) -> Option<Self> {
        Self::EACH.into_iter().find(|f| f.id() == id)
    }

    fn takes(self, status: ReportStatus) -> bool {
        match self {
            Self::Open => status == ReportStatus::Open,
            Self::Resolved => status == ReportStatus::Resolved,
            Self::Dismissed => status == ReportStatus::Dismissed,
            Self::All => true,
        }
    }
}

/// How far the queue is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Load {
    /// Nothing was asked for.
    #[default]
    Not,
    Asked,
    Failed,
    /// The host says that this account does not run it.
    Refused,
    Ready,
}

/// The page after the ones that are loaded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum More {
    #[default]
    No,
    Yes,
    Asked,
    Failed,
}

/// What of the opened report was asked for: the words of a message that waits, and the files that wait on their own.
#[derive(Clone, Copy, Default)]
struct Asked {
    words: bool,
    files: bool,
}

/// Everything that came with the reports, or was made of them. One value, so that forgetting is one assignment.
#[derive(Default)]
struct Kept {
    load: Load,
    reports: Vec<Report>,
    /// Where their messages are on this device; none for a report that does not read as a message.
    held: HashMap<ReportId, Held>,
    more: More,
    /// The most this host can list, once it is known.
    cap: Option<usize>,
    filter: Filter,
    /// The row that has the list's tab stop.
    cursor: Option<ReportId>,
    opened: Option<ReportId>,
    asked: Asked,
    rows: HashMap<ReportId, FocusHandle>,
    files: HashMap<files::FileKey, files::FileState>,
    /// The small previews that came inside the reports, decoded once; none for a file without one.
    previews: HashMap<files::FileKey, Option<Arc<Image>>>,
    viewer: Option<files::Viewer>,
    notes: HashMap<ReportId, note::Note>,
    /// The change that waits for the host's answer.
    saving: Option<(ReportId, ReportStatus)>,
    /// Of each report the last change, when the host did not confirm it.
    unsaved: HashMap<ReportId, note::Unsaved>,
    /// The report that was open is not on the host any more, and nothing else was opened since.
    gone: bool,
}

/// The next look for the messages.
#[derive(Default)]
enum Look {
    #[default]
    None,
    /// At this time; a sooner one takes its place.
    At(Instant, Task<()>),
    /// The device is being asked; `again` when something changed meanwhile.
    Asked { again: bool },
}

/// What has the keyboard in the opened report, of what may go with a change that the person did not make.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keyboard {
    Dismiss,
    /// Something in what there is to read, as it is drawn: how much of the message, and, when there is a way to it, of its
    /// files.
    Reading(ReportId, find::Words, Option<HeldFiles>),
    Elsewhere,
}

/// The Reports page of one window. No `Debug`: it holds other people's messages.
pub struct Queue {
    ctx: SlotCx,
    desk: Option<Rc<dyn Desk>>,
    kept: Kept,
    /// Counts the times the queue was emptied: an answer from before is dropped.
    run: u64,
    /// Counts what makes an answer to [`Queue::read_again`] old: a later one, and a change.
    read: u64,
    look: Look,
    /// The settings were told to drop what was typed.
    dropped: Rc<Cell<bool>>,
    page: FocusHandle,
    heading: FocusHandle,
    /// The text of an opened report.
    reading: FocusHandle,
    /// The first of its actions, and the second.
    act: FocusHandle,
    dismiss: FocusHandle,
    /// What keeps the menu of a link, as for the message list.
    log: Option<(Entity<MessageUi>, Subscription)>,
    list_scroll: ScrollHandle,
    body_scroll: ScrollHandle,
}

/// The queues on show, by window.
#[derive(Default)]
struct Queues(HashMap<WindowId, WeakEntity<Queue>>);

impl gpui::Global for Queues {}

/// The queue of this window's Reports page, if it shows one.
pub fn queue_of(window: &Window, cx: &App) -> Option<Entity<Queue>> {
    queue_in(window.window_handle().window_id(), cx)
}

fn queue_in(window: WindowId, cx: &App) -> Option<Entity<Queue>> {
    cx.try_global::<Queues>()?.0.get(&window)?.upgrade()
}

/// The page of `window` is left, or may not be shown any more: all it holds goes now, and not when the window draws again.
pub fn forget(window: WindowId, cx: &mut App) {
    if let Some(queue) = queue_in(window, cx) {
        queue.update(cx, |q, cx| q.empty(cx));
    }
}

/// The Reports page.
pub fn settings_section(
    _section: SectionId,
    ctx: &SlotCx,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let queue = window.use_keyed_state("host-reports", cx, |_, cx| Queue::new(cx));
    let queues = &mut cx.default_global::<Queues>().0;
    queues.retain(|_, q| q.upgrade().is_some());
    queues.insert(window.window_handle().window_id(), queue.downgrade());
    if let Some(client) = &ctx.client {
        crate::release::hold(client, &queue, |q: &mut Queue, cx| q.let_go(cx), cx);
    }
    queue.update(cx, |q, cx| {
        q.follow(ctx, window, cx);
        q.publish_notes(cx);
    });
    queue.into_any_element()
}

impl Queue {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            ctx: SlotCx::default(),
            desk: None,
            kept: Kept::default(),
            run: 0,
            read: 0,
            look: Look::None,
            dropped: Rc::default(),
            page: cx.focus_handle(),
            heading: cx.focus_handle(),
            reading: cx.focus_handle().tab_stop(true),
            act: cx.focus_handle().tab_stop(true),
            dismiss: cx.focus_handle().tab_stop(true),
            log: None,
            list_scroll: ScrollHandle::new(),
            body_scroll: ScrollHandle::new(),
        }
    }

    /// How many reports the page holds.
    pub fn loaded(&self) -> usize {
        self.kept.reports.len()
    }

    /// Drops every report and what was made of them. Answers that are on their way find nothing to fill.
    fn empty(&mut self, cx: &mut Context<Self>) {
        let kept = std::mem::take(&mut self.kept);
        let pictures = kept.previews.into_values().flatten();
        let pictures = pictures.chain(kept.viewer.map(|v| v.image)).collect();
        crate::screens::attachments::ui::release_pictures(pictures, cx);
        if let Some((log, _)) = self.log.take() {
            // The menu of a link holds its address.
            log.update(cx, |log, _| log.close_link_menu());
        }
        self.run += 1;
        self.look = Look::None;
        // The parsed text of a message is kept by its words.
        crate::screens::messages::forget_memos();
        cx.notify();
    }

    /// The client is let go of.
    fn let_go(&mut self, cx: &mut Context<Self>) {
        self.empty(cx);
        self.ctx = SlotCx::default();
        self.desk = None;
    }

    /// Takes over what the settings draw with: the first time asks for the queue, and later looks for the messages again
    /// when something changed on this device.
    fn follow(&mut self, ctx: &SlotCx, window: &mut Window, cx: &mut Context<Self>) {
        let same = |a: &Option<Rc<_>>, b: &Option<Rc<_>>| match (a, b) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        let new_host = !same(&self.ctx.client, &ctx.client);
        if new_host || self.desk.is_none() {
            let desk = desk::desk_for(ctx.client.as_ref());
            if new_host || desk.is_some() {
                self.empty(cx);
                self.desk = desk;
            }
        }
        let changed = !Arc::ptr_eq(&self.ctx.state, &ctx.state);
        let had_right = self.ctx.state.reports.host_admin;
        let connected = self.ctx.state.connection.readies != ctx.state.connection.readies;
        self.ctx = ctx.clone();
        let host = ctx.state.reports;
        if !host.host_admin {
            if host.refused && self.kept.load != Load::Refused {
                self.refused(window, cx);
            }
            return;
        }
        match self.kept.load {
            Load::Not => self.ask(window, cx),
            // The account runs the host again. Until then the host is not asked anew.
            Load::Refused if !had_right => self.ask(window, cx),
            Load::Ready if changed => {
                if connected {
                    // Somebody else may have decided meanwhile.
                    self.read_again(window, cx);
                }
                self.look(LOOK_AGAIN, window, cx);
            }
            _ => {}
        }
    }

    /// The host refused the queue: nothing of it stays, and the page says so.
    fn refused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.empty(cx);
        self.kept.load = Load::Refused;
        self.keep_focus(window, cx);
        window.defer(cx, |window, cx| {
            let said = [
                t("hostReports.refused.title"),
                t("hostReports.refused.body"),
            ];
            announce(said.join(". "), window, cx);
            settings_host::set_open_reports(None, window, cx);
        });
    }

    /// Takes the focus to the page itself when what had it is about to go.
    fn keep_focus(&self, window: &mut Window, cx: &mut App) {
        if self.page.contains_focused(window, cx) {
            window.focus(&self.page, cx);
        }
    }

    /// Asks for the newest reports.
    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(desk) = self.desk.clone() else {
            return;
        };
        self.kept.load = Load::Asked;
        self.fetch(desk, PAGE, None, window, cx);
        cx.notify();
    }

    /// Asks for the reports after those that are loaded.
    fn ask_more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(desk), More::Yes | More::Failed) = (self.desk.clone(), self.kept.more) else {
            return;
        };
        self.kept.more = More::Asked;
        // An older host has no pages: the whole of a longer list is asked for.
        let (asked, before) = match self.kept.cap {
            None => (PAGE, self.kept.reports.last().map(|r| r.id)),
            Some(_) => (self.kept.reports.len() + PAGE, None),
        };
        self.fetch(desk, asked, before, window, cx);
        cx.notify();
    }

    fn fetch(
        &mut self,
        desk: Rc<dyn Desk>,
        asked: usize,
        before: Option<ReportId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let run = self.run;
        let page = desk.list(asked, before);
        cx.spawn_in(window, async move |this, cx| {
            let answer = match page.await {
                // Looked for before the page shows, so that the words of a removed message never do.
                Ok(page) => match look_up(&*desk, &page.reports).await {
                    Some(held) => Ok((page, held)),
                    None => Err(None),
                },
                Err(e) => Err(Some(e)),
            };
            let _ = this.update_in(cx, |q, window, cx| {
                if q.run == run {
                    q.take(answer, window, cx);
                }
            });
        })
        .detach();
    }

    fn take(
        &mut self,
        answer: Result<(ReportPage, HashMap<ReportId, Held>), Option<AdminError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let first = self.kept.load != Load::Ready;
        let (page, held) = match answer {
            Ok(page) => page,
            Err(Some(e)) if e.forbidden() => return self.refused(window, cx),
            Err(_) if first => {
                self.kept.load = Load::Failed;
                return cx.notify();
            }
            Err(_) => {
                self.kept.more = More::Failed;
                announce(t("hostReports.more.failed"), window, cx);
                return cx.notify();
            }
        };
        let kept = &mut self.kept;
        let before: Vec<ReportId> = kept.reports.iter().map(|r| r.id).collect();
        let new: Vec<ReportId> = page
            .reports
            .iter()
            .map(|r| r.id)
            .filter(|id| !before.contains(id))
            .collect();
        kept.cap = (page.cap != usize::MAX).then_some(page.cap);
        kept.more = if page.more { More::Yes } else { More::No };
        kept.load = Load::Ready;
        if page.from_start {
            self.replace(page.reports, window, cx);
        } else {
            kept.reports
                .extend(page.reports.into_iter().filter(|r| new.contains(&r.id)));
        }
        self.learn(held, window, cx);
        self.count(window, cx);
        if !first {
            // To the first row that is new in the list as it is filtered; with none, to where the list goes on.
            let shown = self.shown();
            let next = shown.iter().find(|id| new.contains(id)).or(shown.last());
            match next.copied() {
                Some(id) => self.focus_row(id, window, cx),
                None => self.keep_focus(window, cx),
            }
        }
        cx.notify();
    }

    /// Takes over the host's list as it is now: what it says of a report counts, and one it does not have goes.
    fn replace(&mut self, reports: Vec<Report>, window: &mut Window, cx: &mut Context<Self>) {
        let had = self.keyboard(window, cx);
        let focused = self.kept.rows.iter().find(|(_, f)| f.is_focused(window));
        let focused = focused.map(|(id, _)| *id);
        let before = self.kept.opened.and_then(|id| self.report(id));
        let before = before.map(|r| (r.id, r.status));
        let is_there: HashSet<ReportId> = reports.iter().map(|r| r.id).collect();
        let gone = self.kept.reports.iter().map(|r| r.id);
        let gone: Vec<_> = gone.filter(|id| !is_there.contains(id)).collect();
        self.gone(&gone, window, cx);
        self.kept.reports = reports;
        // Somebody else changed it: the words of a removed message are asked for anew.
        if let Some((id, was)) = before
            && self.report(id).is_some_and(|r| r.status != was)
        {
            self.kept.asked = Asked::default();
            self.hide_what_went(window, cx);
        }
        if let Some(id) = focused {
            let shown = self.shown();
            if !shown.contains(&id) {
                match shown.first() {
                    Some(first) => self.focus_row(*first, window, cx),
                    None => window.focus(&self.page, cx),
                }
            }
        }
        self.keep_keyboard(had, window, cx);
    }

    /// What of the opened report has the keyboard.
    fn keyboard(&self, window: &Window, cx: &App) -> Keyboard {
        if self.dismiss.is_focused(window) {
            return Keyboard::Dismiss;
        }
        let inside = !self.reading.is_focused(window) && self.reading.contains_focused(window, cx);
        self.kept
            .opened
            .filter(|_| inside)
            .and_then(|id| self.drawn(id))
            .unwrap_or(Keyboard::Elsewhere)
    }

    fn drawn(&self, id: ReportId) -> Option<Keyboard> {
        let (r, held) = (self.report(id)?, self.held(id));
        let words = find::Words::of(r.finding, held, self.kept.asked.words);
        let files = held.and_then(Held::files);
        Some(Keyboard::Reading(id, words, files))
    }

    /// After a change: what `had` the keyboard may not be drawn any more, and then the keyboard stays in the report.
    fn keep_keyboard(&self, had: Keyboard, window: &mut Window, cx: &mut App) {
        let opened = self.kept.opened.and_then(|id| self.report(id));
        match (had, opened) {
            (Keyboard::Dismiss, Some(r)) if r.status != ReportStatus::Open => {
                window.focus(&self.act, cx);
            }
            (Keyboard::Reading(id, ..), Some(r)) if r.id == id && self.drawn(id) != Some(had) => {
                window.focus(&self.reading, cx);
            }
            _ => {}
        }
    }

    /// The host has the reports `ids` no more: nothing of them stays here.
    fn gone(&mut self, ids: &[ReportId], window: &mut Window, cx: &mut Context<Self>) {
        let opened = self.kept.opened.filter(|id| ids.contains(id));
        if opened.is_some() {
            self.close_viewer(window, cx);
        }
        let kept = &mut self.kept;
        kept.reports.retain(|r| !ids.contains(&r.id));
        for id in ids {
            kept.held.remove(id);
            kept.notes.remove(id);
            kept.unsaved.remove(id);
        }
        kept.files.retain(|(id, _), _| !ids.contains(id));
        let mut pictures = Vec::new();
        kept.previews.retain(|(id, _), picture| {
            let stays = !ids.contains(id);
            if !stays {
                pictures.extend(picture.take());
            }
            stays
        });
        crate::screens::attachments::ui::release_pictures(pictures, cx);
        if opened.is_some() {
            (self.kept.opened, self.kept.asked, self.kept.gone) = (None, Asked::default(), true);
            if self.page.contains_focused(window, cx) {
                match self.shown().first() {
                    Some(first) => self.focus_row(*first, window, cx),
                    None => window.focus(&self.page, cx),
                }
            }
            announce(t("hostReports.gone"), window, cx);
        }
        cx.notify();
    }

    /// Reads the reports that are loaded again, and those that came since: somebody else may have decided. Without an
    /// answer the list stays as it is.
    fn read_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(desk), Load::Ready) = (self.desk.clone(), self.kept.load) else {
            return;
        };
        self.read += 1;
        let (run, read) = (self.run, self.read);
        let asked = self.kept.reports.len().max(PAGE);
        let oldest = self.kept.reports.last().map(place_in_queue);
        cx.spawn_in(window, async move |this, cx| {
            let answer = match newest_to(&*desk, asked, oldest).await {
                Ok(page) => look_up(&*desk, &page.reports)
                    .await
                    .map(|held| Ok((page, held))),
                Err(e) => Some(Err(e)),
            };
            let _ = this.update_in(cx, |q, window, cx| {
                if q.run != run || q.read != read {
                    return;
                }
                match answer {
                    Some(Ok((page, held))) => q.take_again(page, held, window, cx),
                    Some(Err(e)) if e.forbidden() => q.refused(window, cx),
                    _ => {}
                }
            });
        })
        .detach();
    }

    fn take_again(
        &mut self,
        page: ReportPage,
        held: HashMap<ReportId, Held>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut reports = page.reports;
        // What was loaded beyond it meanwhile stays.
        let last = reports.last().map(place_in_queue).filter(|_| page.more);
        let beyond = |r: &&Report| last.is_some_and(|last| place_in_queue(r) < last);
        let tail: Vec<_> = self.kept.reports.iter().filter(beyond).cloned().collect();
        if tail.is_empty() && self.kept.more != More::Asked {
            self.kept.more = if page.more { More::Yes } else { More::No };
        }
        reports.extend(tail);
        self.replace(reports, window, cx);
        self.learn(held, window, cx);
        self.settle_unsaved(window, cx);
        self.count(window, cx);
        cx.notify();
    }

    /// Takes over where the messages are. What it does not know does not undo what was known ([`Held::after`]).
    fn learn(
        &mut self,
        found: HashMap<ReportId, Held>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had = self.keyboard(window, cx);
        let removed = |h: Option<Held>| matches!(h, Some(Held::Removed { .. }));
        for (id, held) in found {
            let before = self.held(id);
            let held = held.after(before);
            let files = |h: Option<Held>| h.and_then(Held::files).unwrap_or_default();
            let lost = files(Some(held)).lost_since(files(before));
            // Asked for while nobody could say that it, or a file of it, was removed.
            if self.kept.opened == Some(id) && (removed(Some(held)) && !removed(before) || lost) {
                self.kept.asked = Asked::default();
            }
            self.kept.held.insert(id, held);
        }
        self.hide_what_went(window, cx);
        self.keep_keyboard(had, window, cx);
        if !self.kept.held.is_empty() {
            let open = self.kept.held.values().any(|h| h.open());
            let next = [LOOK_AGAIN_ANYWAY, LOOK_AGAIN_OPEN][usize::from(open)];
            self.look(next, window, cx);
        }
    }

    /// Tells the nav how many are open, of those that are loaded.
    fn count(&self, window: &Window, cx: &mut App) {
        settings_host::set_open_reports(Some(self.open_ones()), window, cx);
    }

    fn open_ones(&self) -> usize {
        let open = |r: &&Report| r.status == ReportStatus::Open;
        self.kept.reports.iter().filter(open).count()
    }

    /// Looks for the messages again, `after` a moment, or sooner when that was asked for: one may have been removed since.
    fn look(&mut self, after: Duration, window: &mut Window, cx: &mut Context<Self>) {
        let after = after + LOOK_AGAIN_EACH * self.kept.reports.len() as u32;
        let at = cx.background_executor().now() + after;
        match &mut self.look {
            Look::Asked { again } => {
                *again = true;
                return;
            }
            Look::At(sooner, _) if *sooner <= at => return,
            Look::At(..) | Look::None => {}
        }
        let wait = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(after).await;
            let _ = this.update_in(cx, |q, window, cx| q.look_now(window, cx));
        });
        self.look = Look::At(at, wait);
    }

    fn look_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The task that waited ends with this call.
        if let Look::At(_, wait) = std::mem::replace(&mut self.look, Look::Asked { again: false }) {
            wait.detach();
        }
        let Some(desk) = self.desk.clone() else {
            return;
        };
        let (run, reports) = (self.run, self.kept.reports.clone());
        cx.spawn_in(window, async move |this, cx| {
            let held = look_up(&*desk, &reports).await;
            drop(reports);
            let _ = this.update_in(cx, |q, window, cx| {
                if q.run != run {
                    return;
                }
                if let Look::Asked { again: true } = std::mem::take(&mut q.look) {
                    q.look(LOOK_AGAIN, window, cx);
                }
                // No answer: the client stopped.
                if let Some(mut held) = held {
                    held.retain(|id, _| q.report(*id).is_some());
                    let before = q.kept.held.clone();
                    q.learn(held, window, cx);
                    if q.kept.held != before {
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Whether the message of report `id` is on the page.
    fn words_show(&self, id: ReportId) -> bool {
        let asked = self.kept.asked.words && self.kept.opened == Some(id);
        self.report(id)
            .is_some_and(|r| find::Words::of(r.finding, self.held(id), asked).show())
    }

    /// Whether the file is on the page with its message.
    fn file_shows(&self, (id, place): files::FileKey) -> bool {
        let asked = self.kept.asked.files && self.kept.opened == Some(id);
        self.words_show(id) && find::file_shows(self.held(id), asked, place)
    }

    /// An opened picture goes with the message it came with, and with its file.
    fn hide_what_went(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.kept.viewer.as_ref().map(|v| v.key);
        if key.is_some_and(|key| self.kept.opened != Some(key.0) || !self.file_shows(key)) {
            self.close_viewer(window, cx);
        }
    }

    fn report(&self, id: ReportId) -> Option<&Report> {
        self.kept.reports.iter().find(|r| r.id == id)
    }

    fn held(&self, id: ReportId) -> Option<Held> {
        self.kept.held.get(&id).copied()
    }

    /// The reports of the list as it is filtered.
    fn shown(&self) -> Vec<ReportId> {
        let filter = self.kept.filter;
        let taken = |r: &&Report| filter.takes(r.status);
        self.kept
            .reports
            .iter()
            .filter(taken)
            .map(|r| r.id)
            .collect()
    }

    fn set_filter(&mut self, to: Filter, cx: &mut Context<Self>) {
        if self.kept.filter != to {
            self.kept.filter = to;
            self.kept.cursor = None;
            self.kept.gone = false;
            self.list_scroll.set_offset(gpui::Point::default());
            cx.notify();
        }
    }

    /// Opens a report, with the focus on its heading.
    fn open(&mut self, id: ReportId, window: &mut Window, cx: &mut Context<Self>) {
        self.kept.cursor = Some(id);
        self.kept.gone = false;
        if self.kept.opened != Some(id) {
            self.kept.opened = Some(id);
            self.kept.asked = Asked::default();
            self.body_scroll.set_offset(gpui::Point::default());
        }
        window.focus(&self.heading, cx);
        cx.notify();
    }

    /// Closes the opened report: the focus goes back to its row, or to the first one when it is not in the list any more.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.kept.opened.take() else {
            return;
        };
        self.kept.asked = Asked::default();
        let shown = self.shown();
        match shown.iter().find(|s| **s == id).or(shown.first()) {
            Some(id) => self.focus_row(*id, window, cx),
            None => window.focus(&self.page, cx),
        }
        cx.notify();
    }
}

/// The host lists the greatest first.
fn place_in_queue(r: &Report) -> (u64, [u8; 16]) {
    (r.created, r.id.0)
}

/// The newest reports as the host has them now, at least down to `oldest` or as far as it lists them.
async fn newest_to(
    desk: &dyn Desk,
    asked: usize,
    oldest: Option<(u64, [u8; 16])>,
) -> Result<ReportPage, AdminError> {
    let mut all = desk.list(asked, None).await?;
    while let Some(last) = all.reports.last() {
        let reached = oldest.is_none_or(|o| place_in_queue(last) <= o);
        // An older host has no page after another.
        if reached || !all.more || all.cap != usize::MAX {
            break;
        }
        let next = desk.list(asked, Some(last.id)).await?;
        if next.from_start || next.reports.is_empty() {
            all.more = !next.reports.is_empty();
            break;
        }
        all.more = next.more;
        all.reports.extend(next.reports);
    }
    Ok(all)
}

/// Where the messages of `reports` are on this device.
async fn look_up(desk: &dyn Desk, reports: &[Report]) -> Option<HashMap<ReportId, Held>> {
    let sought: Vec<_> = reports
        .iter()
        .filter_map(|r| Some((r.id, r.sought()?)))
        .collect();
    let ids: Vec<_> = sought.iter().map(|(id, _)| *id).collect();
    if ids.is_empty() {
        return Some(HashMap::new());
    }
    let held = desk.look_up(sought).await?;
    Some(ids.into_iter().zip(held).collect())
}

/// The widths the page has in this window.
#[derive(Clone, Copy)]
struct Room {
    /// The settings are too narrow for the list and a report side by side.
    one: bool,
    width: f32,
}

impl Room {
    fn of(window: &Window) -> Self {
        let wide = f32::from(window.viewport_size().width);
        Self {
            one: frame::fills_compact(wide),
            width: frame::filled_width(wide),
        }
    }
}

impl Render for Queue {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let room = Room::of(window);
        let head = section_head(
            t("settingsRedesign.nav.group.host"),
            t("settingsRedesign.nav.reports"),
            t("settingsRedesign.host.reports.intro"),
        )
        .flex_none()
        .pb(px(if room.one { 10.0 } else { 14.0 }));
        let body = match self.kept.load {
            Load::Not | Load::Asked => list::loading(room).into_any_element(),
            Load::Failed => self.could_not_load(cx),
            Load::Refused => list::refused(),
            Load::Ready if self.kept.reports.is_empty() => list::empty(),
            Load::Ready => self.queue(room, window, cx),
        };
        div()
            .id("host-reports")
            .track_focus(&self.page)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(head)
            .child(body)
            .children(self.viewer(window, cx))
    }
}

impl Queue {
    /// The list and the opened report: side by side under the filter, or the report in the list's place.
    fn queue(&mut self, room: Room, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let opened = self.kept.opened;
        let row = div().flex().flex_1().min_h_0().w_full();
        if room.one {
            return match opened {
                Some(id) => row.child(self.opened(id, room, room.width, window, cx)),
                None => row.child(self.list(room, window, cx)),
            }
            .into_any_element();
        }
        let detail = room.width - list::WIDTH - list::BESIDE;
        let row = row
            .gap(px(list::BESIDE))
            .child(self.list(room, window, cx))
            .child(match opened {
                Some(id) => self.opened(id, room, detail, window, cx),
                None => list::choose(),
            });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(self.bar(cx))
            .child(row)
            .into_any_element()
    }
}
