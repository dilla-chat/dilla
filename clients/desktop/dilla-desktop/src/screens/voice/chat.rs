//! The chat of a call, beside its stage (voice room Task 3.4; docs/design/voice-room-handoff/return-2026-12-25, board
//! States-Chat). The lines are the client's ([`dilla_client::features::call_chat`]); this draws them, takes what is
//! typed, and says what came.
//!
//! - **Nothing outlives the call.** What this keeps (the draft with its undo, which lines were seen, opened or shown, how
//!   a line breaks) goes in [`follow`] with the call. The draft is no preference and no log holds any of it.
//! - **Read out** are lines that come while the pane is open, not those that were there, nor one's own, nor those of a
//!   person this account blocked. With the pane closed only how many came is said, once a burst.
//! - Only the rows in sight are drawn ([`gpui::list`]).

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use dilla_client::calls::CallPhase;
use dilla_client::features::avatars::FetchPriority;
use dilla_client::features::call_chat::{self, CallLine, ChatRefused, LineState};
use dilla_client::state::{AppState, Channel, DeviceId};
use dilla_desktop_ui::a11y::{Accessible as _, Role, announce_once, announce_once_polite};
use dilla_desktop_ui::components::avatar::{Avatar, AvatarSize};
use dilla_desktop_ui::components::threads::pane::{ListParts, composer_box, list_pane};
use dilla_desktop_ui::components::threads::thread_row::{self, ThreadRow};
use dilla_desktop_ui::metrics::{OPACITY_DISABLED, focus_ring};
use dilla_desktop_ui::text::{flow_paragraph, line, paragraph, root_line_height, wrap_ranges};
use dilla_desktop_ui::tokens::{color, radius, text};
use dilla_desktop_ui::{Icon, IconName};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Div, ElementId, Entity, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement as _, ListAlignment, ListState, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, WindowId, div, px,
};
use gpui_component::input::{Enter, InputEvent, MovePageDown, MovePageUp, TextareaState};

use super::{name_of, ui_mut, ui_of, wid};
use crate::screens::composer;
use crate::screens::messages::{links, markdown};
use crate::screens::shell::Clock;
use crate::screens::threads::{Act, collapsed_line, time_of};
use crate::screens::timeline::GROUP_SECONDS;
use crate::strings::{t, tf};
use crate::tracked_focus;

/// Board States-Chat: the text 12px in from the pane's edges.
const SIDE: f32 = 12.0;
/// Over the first line of the chat.
const FIRST_TOP: f32 = 1.0;
/// A link's underline: one hairline, this far over the line's bottom.
const UNDERLINE: f32 = 1.0;
const UNDERLINE_LIFT: f32 = 2.0;
/// Between the composer and the words under it.
const UNDER_GAP: f32 = 4.0;
/// The note under the head, and the sentence for who joined late: 10px over, 2px under.
const NOTE_TOP: f32 = 10.0;
const NOTE_BOTTOM: f32 = 2.0;
/// Under the last line.
const FOOT: f32 = 6.0;
/// Round the field's box.
const COMPOSER_PAD: f32 = 10.0;
/// The stage of a call one is not in: the glyph, 8px, the sentences, 20px in.
const CLOSED_GLYPH: f32 = 18.0;
const CLOSED_GAP: f32 = 8.0;
const CLOSED_SIDE: f32 = 20.0;
/// "Not sent.": the glyph 11px, 6px between the parts, 2px under the text; its button at least 24px high, 6px in.
const FAILED_GLYPH: f32 = 11.0;
const FAILED_GAP: f32 = 6.0;
const FAILED_TOP: f32 = 2.0;
const WORD_BUTTON_H: f32 = 24.0;
const WORD_BUTTON_PAD: f32 = 6.0;
/// A line shows this many rows of text at first: 640 bytes can be as many line breaks.
const ROWS_SHOWN: usize = 12;

/// The rows this far out of sight are measured, once each, so that a page has somewhere to go. They are not drawn.
const OVERDRAW: f32 = 2000.0;

/// The time between two things read out here: a reader hears the first before the next takes its place.
const SAY_EVERY: Duration = Duration::from_secs(1);
/// More lines than this at once are counted, not read.
const SAY_AT_MOST: usize = 3;
/// With the pane closed: how many came is said this long after the last of a burst, or this long after its first, and not
/// sooner than this after it was last said.
const BURST_QUIET: Duration = Duration::from_secs(2);
const BURST_EVERY: Duration = Duration::from_secs(10);

gpui::actions!(call_chat, [LeaveChat, EarlierLines, LaterLines]);

/// The key context of the pane.
pub const CONTEXT: &str = "CallChat";

/// Registers the pane's keys: Escape goes to its button; Page Up and Page Down scroll the lines, which are no Tab stop.
pub fn bind(cx: &mut App) {
    cx.bind_keys([
        gpui::KeyBinding::new("escape", LeaveChat, Some(CONTEXT)),
        gpui::KeyBinding::new("pageup", EarlierLines, Some(CONTEXT)),
        gpui::KeyBinding::new("pagedown", LaterLines, Some(CONTEXT)),
    ]);
}

/// A line: the device that wrote it, and its id there.
type Key = (DeviceId, [u8; 16]);

fn key(l: &CallLine) -> Key {
    (l.device, l.id)
}

fn hex(k: &Key) -> String {
    let mut out = k.0.hex();
    out.extend(k.1.iter().map(|b| format!("{b:02x}")));
    out
}

/// What of the chat the shell's last draw showed.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Shown {
    /// The own call's pane.
    pub pane: bool,
    /// The own call's Chat button.
    pub button: bool,
}

struct Field {
    input: Entity<TextareaState>,
    _changes: Subscription,
}

/// What a person asked of the chat (what the tests see, in place of a client).
#[cfg(any(test, feature = "test-hooks"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    Send(String),
    Again([u8; 16]),
}

/// The chat's part of a window's voice area. No `Debug`: it holds the draft.
pub(crate) struct ChatUi {
    /// The call all of this belongs to.
    call: Option<[u8; 16]>,
    window: Option<gpui::AnyWindowHandle>,
    shown: Shown,
    /// Lines [`follow`] has met, and the own ones it met as failed.
    known: HashSet<Key>,
    failed: HashSet<Key>,
    /// Lines that came while the pane was closed, and own ones that failed then.
    unread: HashSet<Key>,
    unseen: HashSet<Key>,
    /// Lines that came while it was open, still to be read out.
    to_say: Vec<Key>,
    /// When the first and the last line of a burst came that is not told yet.
    burst: Option<(Instant, Instant)>,
    /// Lines failed, still to be said: each way once, whether they may have gone.
    alerts: Vec<bool>,
    said: Option<Instant>,
    said_new: Option<Instant>,
    /// The next [`tick`].
    armed: Option<Instant>,
    field: Option<Field>,
    /// The field of a call that ended: a keyboard that was in it goes to the pane's button.
    gone: Option<FocusHandle>,
    /// The last Enter, or Send again, found too many lines waiting.
    busy: bool,
    clock: Clock,
    /// Nothing can be typed, as last drawn.
    off: bool,
    /// The window draws again then, when the timeout is over.
    looks_again: Option<(Instant, gpui::Task<()>)>,
    close_focus: Option<FocusHandle>,
    /// [`set_open`].
    open: Option<Act>,
    rows: ListState,
    drawn: Vec<RowSig>,
    /// Long lines shown whole, and blocked people's lines that were opened.
    whole: HashSet<Key>,
    opened: HashSet<Key>,
    laid: HashMap<Key, (f32, Rc<Laid>)>,
    #[cfg(any(test, feature = "test-hooks"))]
    asked: Option<Rc<std::cell::RefCell<Vec<Asked>>>>,
    /// Test hooks: how far the instance's clock is ahead of the window's, and what the client answers.
    #[cfg(test)]
    ahead_s: i64,
    #[cfg(test)]
    answer: Option<ChatRefused>,
}

impl Default for ChatUi {
    fn default() -> Self {
        Self {
            call: None,
            window: None,
            shown: Shown::default(),
            known: HashSet::new(),
            failed: HashSet::new(),
            unread: HashSet::new(),
            unseen: HashSet::new(),
            to_say: Vec::new(),
            burst: None,
            alerts: Vec::new(),
            said: None,
            said_new: None,
            armed: None,
            field: None,
            gone: None,
            busy: false,
            clock: Clock::Local,
            off: false,
            looks_again: None,
            close_focus: None,
            open: None,
            rows: ListState::new(0, ListAlignment::Bottom, px(OVERDRAW)),
            drawn: Vec::new(),
            whole: HashSet::new(),
            opened: HashSet::new(),
            laid: HashMap::new(),
            #[cfg(any(test, feature = "test-hooks"))]
            asked: None,
            #[cfg(test)]
            ahead_s: 0,
            #[cfg(test)]
            answer: None,
        }
    }
}

impl ChatUi {
    /// Another call, or none: nothing of the last one stays.
    fn begin(&mut self, call: Option<[u8; 16]>, cx: &App) {
        let field = self.field.take();
        *self = Self {
            call,
            window: self.window,
            shown: self.shown,
            looks_again: self.looks_again.take(),
            close_focus: self.close_focus.take(),
            open: self.open.take(),
            gone: field.map(|f| f.input.read(cx).focus_handle(cx)),
            #[cfg(any(test, feature = "test-hooks"))]
            asked: self.asked.take(),
            #[cfg(test)]
            ahead_s: self.ahead_s,
            #[cfg(test)]
            answer: self.answer.take(),
            ..Self::default()
        };
    }
}

/// The own call, if it is one with a chat: joined, in a community's voice channel.
fn own_call(state: &AppState) -> Option<[u8; 16]> {
    let call = &state.voice.call;
    let with_chat = call.phase == CallPhase::In && call.community.is_some();
    with_chat.then(|| call.call_id.or(call.group_id).unwrap_or_default())
}

/// Whether `channel`'s stage is that of the own call.
pub fn is_own(state: &AppState, channel: &Channel) -> bool {
    own_call(state).is_some() && state.voice.call.channel == Some(channel.id)
}

/// Whether nothing can be typed into the own call's chat: it is paused, or this account is timed out.
fn is_off(state: &AppState, now_s: u64) -> bool {
    let held = call_chat::holds_back(state, now_s);
    matches!(held, Some(ChatRefused::Paused | ChatRefused::TimedOut))
}

/// Now by the instance's clock, for window `w`, whose own is `clock`.
fn instance_now(w: WindowId, clock: Clock, cx: &App) -> u64 {
    let Some(ui) = ui_of(w, cx) else {
        return clock.now();
    };
    let now = clock.instance_now(ui.client.as_deref());
    #[cfg(test)]
    let now = now.saturating_add_signed(ui.chat.ahead_s);
    now
}

/// When the own timeout in the call's community ends, if it lasts at `now_s`.
fn timeout_end(state: &AppState, now_s: u64) -> Option<u64> {
    let community = state.voice.call.community?;
    dilla_client::features::members::own_timeout(state, community, now_s)
}

/// Why a line is not sent, in the words that stand at the field and are read out. None where there is nothing to say: an
/// empty field, and no call.
fn words_of(why: ChatRefused, state: &AppState, clock: Clock) -> Option<SharedString> {
    Some(match why {
        ChatRefused::Paused => t("callChat.paused").into(),
        ChatRefused::TimedOut => {
            // Over or not by this window's reckoning: it is what the instance goes by.
            let time = time_of(timeout_end(state, 0)?, clock);
            tf("shell.composer.timedOut", &[("time", &time)]).into()
        }
        ChatRefused::Busy => t("callChat.busy").into(),
        ChatRefused::TooLong => t("callChat.tooLong").into(),
        ChatRefused::NotInCall | ChatRefused::Empty => return None,
    })
}

// ---- What comes, and what is read out ------------------------------------------------------------------------------

/// Takes the window's new state: which lines are new, and which failed. With a new call, or none, all of the last goes.
pub(super) fn follow(w: WindowId, cx: &mut App) {
    let Some(state) = ui_of(w, cx).map(|u| u.state.clone()) else {
        return;
    };
    let now = cx.background_executor().now();
    let call = own_call(&state);
    let fresh = ui_mut(w, cx).chat.call != call;
    if fresh {
        let mut chat = std::mem::take(&mut ui_mut(w, cx).chat);
        chat.begin(call, cx);
        ui_mut(w, cx).chat = chat;
    }
    if call.is_none() {
        return;
    }
    let chat = &mut ui_mut(w, cx).chat;
    let lines = &state.voice.chat.lines;
    let there: HashSet<Key> = lines.iter().map(key).collect();
    for set in [
        &mut chat.known,
        &mut chat.unread,
        &mut chat.unseen,
        &mut chat.failed,
        &mut chat.whole,
        &mut chat.opened,
    ] {
        set.retain(|k| there.contains(k));
    }
    chat.laid.retain(|k, _| there.contains(k));
    for l in lines {
        let k = key(l);
        if l.state != LineState::Failed {
            chat.failed.remove(&k);
            chat.unseen.remove(&k);
        } else if chat.failed.insert(k) {
            if !chat.shown.pane {
                chat.unseen.insert(k);
            }
            if !fresh && !chat.alerts.contains(&l.may_have_gone) {
                chat.alerts.push(l.may_have_gone);
            }
        }
        let theirs = Some(l.user) != state.account.user_id;
        if !chat.known.insert(k) || !theirs || call_chat::from_blocked(&state, l) {
            continue;
        }
        if !chat.shown.pane {
            chat.unread.insert(k);
            if !fresh {
                chat.burst = Some((chat.burst.map_or(now, |(first, _)| first), now));
            }
        } else if !fresh {
            chat.to_say.push(k);
        }
    }
    arm(w, now, cx);
}

fn why_failed(may_have_gone: bool) -> &'static str {
    if may_have_gone {
        "callChat.unsure"
    } else {
        "callChat.notSent"
    }
}

/// What of the own call's chat is still to be seen, for the button of its pane.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct News {
    /// How many lines came while the pane was closed: the button's dot.
    pub new: usize,
    /// An own line failed while it was closed: the triangle.
    pub unsent: bool,
}

impl News {
    /// The button's name.
    pub fn title(self) -> String {
        let title = if self.new > 0 {
            tf("callChat.titleNew", &[("n", &self.new.to_string())])
        } else {
            t("callChat.title").to_owned()
        };
        if self.unsent {
            tf("callChat.titleUnsent", &[("title", &title)])
        } else {
            title
        }
    }
}

pub fn news(w: WindowId, cx: &App) -> News {
    let Some(ui) = ui_of(w, cx) else {
        return News::default();
    };
    News {
        new: unread(w, cx),
        unsent: !ui.chat.unseen.is_empty(),
    }
}

/// How many lines came while the pane was closed, without those of a person blocked since.
fn unread(w: WindowId, cx: &App) -> usize {
    let Some(ui) = ui_of(w, cx) else {
        return 0;
    };
    let lines = &ui.state.voice.chat.lines;
    let counts =
        |l: &&CallLine| ui.chat.unread.contains(&key(l)) && !call_chat::from_blocked(&ui.state, l);
    lines.iter().filter(counts).count()
}

/// The shell's word on what its draw shows of the own call's chat.
pub fn set_shown(shown: Shown, window: &Window, cx: &mut App) {
    let w = wid(window);
    if ui_of(w, cx).is_none() {
        return;
    }
    let chat = &mut ui_mut(w, cx).chat;
    chat.window = Some(window.window_handle());
    chat.shown = shown;
    if shown.pane {
        chat.unread.clear();
        chat.unseen.clear();
        chat.burst = None;
    } else {
        chat.to_say.clear();
    }
}

/// Another screen took the shell's place: nothing of the chat shows.
pub fn off_the_shell(w: WindowId, cx: &mut App) {
    if ui_of(w, cx).is_some() {
        ui_mut(w, cx).chat.shown = Shown::default();
    }
}

/// When the next thing is to be read out, not before `now`.
fn due(chat: &ChatUi, now: Instant) -> Option<Instant> {
    let turn = chat.said.map_or(now, |at| at + SAY_EVERY);
    let at = if !chat.alerts.is_empty() || !chat.to_say.is_empty() {
        turn
    } else {
        let (first, last) = chat.burst?;
        let told = (last + BURST_QUIET).min(first + BURST_EVERY);
        let again = chat.said_new.map_or(told, |at| at + BURST_EVERY);
        told.max(again).max(turn)
    };
    Some(at.max(now))
}

/// Sees to the next [`tick`], if there is something to read out.
fn arm(w: WindowId, now: Instant, cx: &mut App) {
    let chat = &mut ui_mut(w, cx).chat;
    let (Some(at), Some(window)) = (due(chat, now), chat.window) else {
        return;
    };
    if chat.armed.is_some_and(|armed| armed <= at) {
        return;
    }
    chat.armed = Some(at);
    let wait = at.saturating_duration_since(now);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(wait).await;
        let _ = window.update(cx, |_, window, cx| tick(window, cx));
    })
    .detach();
}

/// Reads out what is due: a line that failed, then the lines that came, then how many came with the pane closed.
fn tick(window: &mut Window, cx: &mut App) {
    let w = wid(window);
    let now = cx.background_executor().now();
    if ui_of(w, cx).is_none() {
        return;
    }
    let count = unread(w, cx);
    let ui = ui_mut(w, cx);
    let state = ui.state.clone();
    let chat = &mut ui.chat;
    chat.armed = None;
    if due(chat, now).is_some_and(|at| at <= now) {
        let mut say: Option<(String, bool)> = None;
        if !chat.alerts.is_empty() {
            say = Some(if chat.shown.pane {
                (t(why_failed(chat.alerts.remove(0))).to_owned(), true)
            } else {
                // Away from the line: where it is, and once for them all.
                chat.alerts.clear();
                let unsent = News {
                    new: 0,
                    unsent: true,
                };
                (unsent.title(), true)
            });
        } else if !chat.to_say.is_empty() {
            let keys = std::mem::take(&mut chat.to_say);
            say = spoken_lines(&state, &keys).map(|s| (s, false));
        } else if chat.burst.take().is_some() && chat.shown.button && count > 0 {
            chat.said_new = Some(now);
            say = Some((arrived(count), false));
        }
        if let Some((what, alert)) = say {
            chat.said = Some(now);
            if alert {
                announce_once(what, window, cx);
            } else {
                announce_once_polite(what, window, cx);
            }
        }
    }
    arm(w, now, cx);
}

fn arrived(n: usize) -> String {
    tf("callChat.arrived", &[("n", &n.to_string())])
}

/// The lines `keys` as they are read out: each "{name}: {text}", or how many when there are too many to hear.
fn spoken_lines(state: &AppState, keys: &[Key]) -> Option<String> {
    let lines = &state.voice.chat.lines;
    let there = keys
        .iter()
        .filter_map(|k| lines.iter().find(|l| key(l) == *k));
    let there: Vec<&CallLine> = there
        .filter(|l| !call_chat::from_blocked(state, l))
        .collect();
    match there.len() {
        0 => None,
        n if n > SAY_AT_MOST => Some(arrived(n)),
        _ => {
            let channel = state.voice.call.channel.and_then(|c| state.channel(c));
            let say = |l: &&CallLine| {
                let name = isolated(&name_of(state, channel, l.user));
                let text = isolated(l.text.as_str());
                tf("callChat.spoken", &[("name", &name), ("text", &text)])
            };
            Some(there.iter().map(say).collect::<Vec<_>>().join("\n"))
        }
    }
}

// ---- A line's text -------------------------------------------------------------------------------------------------

/// `text` as it is drawn: Unicode's own line breaks as such, and without the marks that turn the direction of what
/// follows them. Each row of text is laid out by itself, so its direction ends with it.
fn shown_text(text: &str) -> String {
    let turns = |c: &char| !matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    let breaks = |c: char| match c {
        '\u{0085}' | '\u{2028}' | '\u{2029}' => '\n',
        c => c,
    };
    text.chars().filter(turns).map(breaks).collect()
}

/// `text` in the midst of others' words, for a reader: on one line, its direction its own.
fn isolated(text: &str) -> String {
    let one_line = shown_text(text).replace('\n', " ");
    format!("\u{2068}{one_line}\u{2069}")
}

/// A line's text broken into rows, and where its links lead.
struct Laid {
    /// Each row's parts: the text, and which link it is of.
    rows: Vec<Vec<(SharedString, Option<usize>)>>,
    links: Vec<SharedString>,
}

/// `text` broken at `width`. Its bare addresses are links; no other markup is read.
fn lay(text: &str, width: f32) -> Laid {
    let text = shown_text(text);
    let mut links = Vec::new();
    let mut at: Vec<Range<usize>> = Vec::new();
    let mut from = 0;
    for (href, words) in markdown::bare_links(&markdown::parse(&text)) {
        let Some(found) = text[from..].find(&words) else {
            continue;
        };
        let start = from + found;
        from = start + words.len();
        let first = text[..start].chars().count();
        at.push(first..first + words.chars().count());
        links.push(href.into());
    }
    let chars: Vec<char> = text.chars().collect();
    let parts = |row: Range<usize>| {
        let mut parts = Vec::new();
        let mut push = |r: Range<usize>, link| {
            if !r.is_empty() {
                let part: String = chars[r].iter().collect();
                parts.push((part.into(), link));
            }
        };
        let mut from = row.start;
        for (n, link) in at.iter().enumerate() {
            let within = link.start.max(row.start)..link.end.min(row.end);
            if within.is_empty() {
                continue;
            }
            push(from..within.start, None);
            from = within.end;
            push(within, Some(n));
        }
        push(from..row.end, None);
        parts
    };
    let rows = wrap_ranges(&text, thread_row::BODY_SIZE, width);
    Laid {
        rows: rows.into_iter().map(parts).collect(),
        links,
    }
}

// ---- The rows ------------------------------------------------------------------------------------------------------

/// One row of the log.
#[derive(Clone)]
enum Row {
    Line {
        line: CallLine,
        /// It goes on under the same person's name.
        grouped: bool,
    },
    /// Lines of people this account blocked, one after the other: they are opened together.
    Blocked(Vec<Key>),
}

/// What a row's height depends on, beside the pane's width.
#[derive(Clone, PartialEq, Eq)]
struct RowSig {
    key: Key,
    lines: usize,
    grouped: bool,
    failed: bool,
    whole: bool,
    blocked: bool,
}

fn rows_of(state: &AppState, opened: &HashSet<Key>) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for l in &state.voice.chat.lines {
        let k = key(l);
        if call_chat::from_blocked(state, l) && !opened.contains(&k) {
            match rows.last_mut() {
                Some(Row::Blocked(keys)) => keys.push(k),
                _ => rows.push(Row::Blocked(vec![k])),
            }
            continue;
        }
        let grouped = matches!(rows.last(), Some(Row::Line { line: before, .. })
            if before.user == l.user
                && l.ts_ms.saturating_sub(before.ts_ms) <= GROUP_SECONDS * 1000);
        rows.push(Row::Line {
            line: l.clone(),
            grouped,
        });
    }
    rows
}

fn sig(row: &Row, whole: &HashSet<Key>) -> RowSig {
    match row {
        Row::Line { line, grouped } => RowSig {
            key: key(line),
            lines: 1,
            grouped: *grouped,
            failed: line.state == LineState::Failed,
            whole: whole.contains(&key(line)),
            blocked: false,
        },
        Row::Blocked(keys) => RowSig {
            key: keys[0],
            lines: keys.len(),
            grouped: false,
            failed: false,
            whole: false,
            blocked: true,
        },
    }
}

/// Tells the list which rows changed, so that the rest stay where they are.
fn settle_rows(list: &ListState, before: &[RowSig], now: &[RowSig]) {
    let same = before.iter().zip(now).take_while(|(a, b)| a == b).count();
    let (old, new) = (&before[same..], &now[same..]);
    let ends = old.iter().rev().zip(new.iter().rev());
    let end = ends.take_while(|(a, b)| a == b).count();
    if old.len() > end || new.len() > end {
        list.splice(same..before.len() - end, new.len() - end);
    }
}

/// What a row is drawn with.
struct Look {
    state: std::sync::Arc<AppState>,
    channel: Channel,
    clock: Clock,
    width: f32,
    /// Why no line can be sent now.
    held: Option<SharedString>,
}

fn draw_row(row: &Row, first: bool, look: &Look, window: &mut Window, cx: &mut App) -> AnyElement {
    let sizes = thread_row::CALL;
    let row = match row {
        Row::Blocked(keys) => {
            let (w, keys) = (wid(window), keys.clone());
            let id = format!("call-chat-blocked-{}", hex(&keys[0]));
            let show = move |window: &mut Window, cx: &mut App| {
                ui_mut(w, cx).chat.opened.extend(keys.iter().copied());
                // The row that had the keyboard goes.
                keep_keyboard(window, cx);
                window.refresh();
            };
            collapsed_line(id, sizes, true, Rc::new(show), window, cx)
        }
        Row::Line { line, grouped } => draw_line(line, *grouped, look, window, cx),
    };
    // One child for the list to measure, with the space over it inside.
    div()
        .w_full()
        .px(px(SIDE))
        .when(first, |d| d.pt(px(FIRST_TOP)))
        .flex()
        .flex_col()
        .child(row)
        .into_any_element()
}

fn draw_line(
    l: &CallLine,
    grouped: bool,
    look: &Look,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let w = wid(window);
    let (k, id) = (key(l), hex(&key(l)));
    let width = thread_row::CALL.body_width(look.width, SIDE);
    let chat = &mut ui_mut(w, cx).chat;
    let laid = match chat.laid.get(&k) {
        Some((at, laid)) if *at == width => laid.clone(),
        _ => {
            let laid = Rc::new(lay(l.text.as_str(), width));
            chat.laid.insert(k, (width, laid.clone()));
            laid
        }
    };
    let whole = chat.whole.contains(&k);
    let long = laid.rows.len() > ROWS_SHOWN;
    let rows = if long && !whole {
        &laid.rows[..ROWS_SHOWN]
    } else {
        &laid.rows[..]
    };
    let tone = if l.state == LineState::Sent {
        color::FG_BODY
    } else {
        color::FG_2
    };
    let mut handles: Vec<FocusHandle> = Vec::new();
    for n in 0..laid.links.len() {
        let at = format!("call-chat-link-focus-{id}-{n}");
        let handle = window.use_keyed_state(at, cx, |_, cx| cx.focus_handle().tab_stop(true));
        handles.push(handle.read(cx).clone());
    }
    let mut body = div().flex().flex_col().items_start();
    let mut met: HashSet<usize> = HashSet::new();
    for (r, parts) in rows.iter().enumerate() {
        let mut row = div().flex().flex_none().h(px(thread_row::body_line()));
        for (part, link) in parts {
            row = match link {
                None => row.child(body_text(part.clone(), tone)),
                Some(n) => {
                    // A link's first part is its Tab stop and its name.
                    let stop = met.insert(*n).then(|| handles[*n].clone());
                    row.child(link_part(
                        format!("call-chat-link-{id}-{n}-{r}"),
                        part.clone(),
                        laid.links[*n].clone(),
                        stop,
                    ))
                }
            };
        }
        body = body.child(row);
    }
    if long {
        let word = if whole {
            "callChat.less"
        } else {
            "callChat.more"
        };
        body = body.child(
            // Its word stands under the text, its ring round it.
            word_button(format!("call-chat-more-{id}"), t(word), window, cx)
                .ml(px(-WORD_BUTTON_PAD))
                .on_click(move |_, window, cx| {
                    let whole = &mut ui_mut(w, cx).chat.whole;
                    if !whole.remove(&k) {
                        whole.insert(k);
                    }
                    window.refresh();
                }),
        );
    }
    if l.state == LineState::Failed {
        let held = look.held.clone();
        let dimmed = held.is_some();
        let (line_id, why) = (l.id, why_failed(l.may_have_gone));
        let high = root_line_height(text::MICRO);
        let room = width - FAILED_GLYPH - FAILED_GAP;
        body = body.child(
            div()
                .debug_selector(|| "call-chat-failed".to_owned())
                .mt(px(FAILED_TOP))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(FAILED_GAP + WORD_BUTTON_PAD))
                // The words stay beside their glyph.
                .child(
                    div()
                        .debug_selector(move || String::from(why))
                        .flex()
                        .gap(px(FAILED_GAP))
                        .child(
                            div().flex().items_center().h(px(high)).child(
                                Icon::new(IconName::TriangleAlert)
                                    .size(px(FAILED_GLYPH))
                                    .color(color::DANGER),
                            ),
                        )
                        .child(div().flex().flex_col().children(paragraph(
                            t(why),
                            text::MICRO,
                            high,
                            color::DANGER,
                            room,
                        ))),
                )
                .child(
                    word_button(
                        format!("call-chat-again-{id}"),
                        t("callChat.again"),
                        window,
                        cx,
                    )
                    .ml(px(-WORD_BUTTON_PAD))
                    // It stays a Tab stop, so that a press can say why.
                    .when(dimmed, |b| {
                        b.opacity(OPACITY_DISABLED).node_props(|n| n.set_disabled())
                    })
                    .on_click(move |_, window, cx| match &held {
                        Some(why) => announce_once_polite(why.clone(), window, cx),
                        None => again(line_id, window, cx),
                    }),
                ),
        );
    }
    let name = shown_text(&name_of(&look.state, Some(&look.channel), l.user)).replace('\n', " ");
    let time = time_of(l.ts_ms / 1000, look.clock);
    let spoken = tf(
        "callChat.spoken",
        &[
            ("name", &format!("{}, {time}", isolated(&name))),
            ("text", &isolated(l.text.as_str())),
        ],
    );
    let bot = look
        .state
        .members
        .get(&look.channel.community_id)
        .is_some_and(|m| m.iter().any(|m| m.user_id == l.user && m.kind == 1));
    let picture =
        crate::screens::avatars::person_picture(w, l.user, bot, FetchPriority::Visible, cx);
    let avatar = Avatar::new(
        ElementId::Name(format!("call-chat-avatar-{id}").into()),
        name.clone(),
    )
    .size(AvatarSize::Sug)
    .picture(picture)
    .shape(super::avatar_shape(bot));
    div()
        .id(ElementId::Name(format!("call-chat-line-{id}").into()))
        .debug_selector(move || format!("call-chat-line-{id}"))
        .a11y(Role::Article, spoken)
        .child(
            ThreadRow::new("call-chat-row", name, time, "", look.width)
                .sizes(thread_row::CALL)
                .avatar(avatar)
                .grouped(grouped)
                .spaced(true)
                .bot(bot)
                .replace_body(body),
        )
        .into_any_element()
}

fn body_text(text: SharedString, tone: gpui::Hsla) -> dilla_desktop_ui::text::Line {
    line(text, thread_row::BODY_SIZE, thread_row::body_line(), tone)
}

fn small(text: &'static str, tone: gpui::Hsla) -> dilla_desktop_ui::text::Line {
    line(text, text::MICRO, root_line_height(text::MICRO), tone)
}

/// A link's part on one row: a press opens the address in the browser, after the same check as in a channel.
fn link_part(
    id: String,
    words: SharedString,
    href: SharedString,
    stop: Option<FocusHandle>,
) -> AnyElement {
    let selector = id.clone();
    let press = href.clone();
    let part = div()
        .id(ElementId::Name(id.into()))
        .debug_selector(move || selector)
        .relative()
        .flex_none()
        .cursor_pointer()
        .rounded(radius::SM)
        .child(body_text(words, color::FG_LINK))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(UNDERLINE_LIFT))
                .h(px(UNDERLINE))
                .bg(color::FG_LINK),
        )
        .on_click(move |_, _, cx| {
            links::open(&press, cx);
        });
    match stop {
        Some(handle) => part
            .a11y(Role::Link, href)
            .track_focus(&handle)
            .focus_visible(|s| s.shadow(focus_ring()))
            .into_any_element(),
        None => part.into_any_element(),
    }
}

/// A word that is a button, among a line's text: underlined, at least 24px high.
fn word_button(id: String, word: &'static str, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let focus = window.use_keyed_state(format!("{id}-focus"), cx, |_, cx| {
        cx.focus_handle().tab_stop(true)
    });
    let selector = id.clone();
    div()
        .id(ElementId::Name(id.into()))
        .debug_selector(move || selector)
        .a11y(Role::Button, word)
        .track_focus(focus.read(cx))
        .focus_visible(|s| s.shadow(focus_ring()))
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .h(px(WORD_BUTTON_H))
        .px(px(WORD_BUTTON_PAD))
        .rounded(radius::SM)
        .cursor_pointer()
        .child(
            div()
                .border_b_1()
                .border_color(color::FG_LINK)
                .child(small(word, color::FG_LINK)),
        )
}

// ---- The field -----------------------------------------------------------------------------------------------------

/// The own call's field, made as it is first shown.
fn field(window: &mut Window, cx: &mut App) -> Entity<TextareaState> {
    let w = wid(window);
    if let Some(f) = &ui_mut(w, cx).chat.field {
        return f.input.clone();
    }
    let input = gpui::AppContext::new(cx, |cx| {
        TextareaState::new(window, cx).submit_on_enter(true)
    });
    let changes = window.subscribe(&input, cx, |input, event: &InputEvent, window, cx| {
        let w = wid(window);
        match event {
            InputEvent::Change => {
                ui_mut(w, cx).chat.busy = false;
                window.refresh();
            }
            InputEvent::PressEnter { shift: false, .. } => {
                let composing = input
                    .update(cx, |s, cx| {
                        gpui::EntityInputHandler::marked_text_range(s, window, cx)
                    })
                    .is_some();
                if !composing {
                    submit(window, cx);
                }
            }
            _ => {}
        }
    });
    ui_mut(w, cx).chat.field = Some(Field {
        input: input.clone(),
        _changes: changes,
    });
    input
}

/// The pane opens beside `channel`'s stage: the field takes the keyboard. False where nothing can
/// be typed: the keyboard stays where it is.
pub fn take_focus(channel: &Channel, clock: Clock, window: &mut Window, cx: &mut App) -> bool {
    let now_s = instance_now(wid(window), clock, cx);
    let Some(state) = ui_of(wid(window), cx).map(|u| u.state.clone()) else {
        return false;
    };
    let takes = is_own(&state, channel) && !is_off(&state, now_s);
    if takes {
        let focus = field(window, cx).read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    }
    takes
}

/// What had the keyboard in the pane goes: the field has it then, or the pane's close button where nothing can be typed.
fn keep_keyboard(window: &mut Window, cx: &mut App) {
    let chat = &ui_mut(wid(window), cx).chat;
    let (input, close) = (
        chat.field.as_ref().map(|f| f.input.clone()),
        chat.close_focus.clone(),
    );
    let typed = input
        .filter(|_| !chat.off)
        .map(|i| i.read(cx).focus_handle(cx));
    if let Some(to) = typed.or(close) {
        window.focus(&to, cx);
    }
}

/// Whether something can be typed into the own call's chat now.
pub fn takes_text(state: &AppState, now_s: u64) -> bool {
    own_call(state).is_some() && !is_off(state, now_s)
}

/// The shell's way to open the chat beside the own call's stage, set on each render of the shell.
pub fn set_open(w: WindowId, open: Act, cx: &mut App) {
    ui_mut(w, cx).chat.open = Some(open);
}

/// Opens the chat with `handle` as "@handle " at the end of what is typed. It is text: nobody is notified by it.
pub fn mention(w: WindowId, handle: &str, window: &mut Window, cx: &mut App) {
    let Some(open) = ui_of(w, cx).and_then(|u| u.chat.open.clone()) else {
        return;
    };
    let input = field(window, cx);
    let mut text = input.read(cx).value().to_string();
    if !text.is_empty() && !text.ends_with(char::is_whitespace) {
        text.push(' ');
    }
    text.push_str(&format!("@{handle} "));
    let caret = text.chars().count();
    composer::set_input_text(&input, &text, Some(caret), window, cx);
    // The menu gives the keyboard back to where it was opened first: there it goes when the chat closes.
    window.defer(cx, move |window, cx| open(window, cx));
}

/// Sends what is typed. What cannot be sent stays in the field.
fn submit(window: &mut Window, cx: &mut App) {
    let w = wid(window);
    let Some(input) = ui_mut(w, cx).chat.field.as_ref().map(|f| f.input.clone()) else {
        return;
    };
    let text = input.read(cx).value().to_string();
    match send(w, &text, cx) {
        Ok(()) => {
            input.update(cx, |s, cx| s.set_value("", window, cx));
            let chat = &mut ui_mut(w, cx).chat;
            chat.busy = false;
            chat.rows.scroll_to_end();
        }
        Err(why) => say_refused(why, window, cx),
    }
    window.refresh();
}

/// Reads out why nothing was sent. The words stand at the field for as long as it is so ([`composer_of`]).
fn say_refused(why: ChatRefused, window: &mut Window, cx: &mut App) {
    let ui = ui_mut(wid(window), cx);
    ui.chat.busy = why == ChatRefused::Busy;
    // What refused it is the client, which may know more than this window by now.
    let newest = ui.client.as_ref().map(|c| c.state().borrow().clone());
    let words = words_of(why, newest.as_ref().unwrap_or(&ui.state), ui.chat.clock);
    if let Some(words) = words {
        announce_once_polite(words, window, cx);
    }
}

fn send(w: WindowId, text: &str, cx: &mut App) -> Result<(), ChatRefused> {
    call_chat::sendable(text)?;
    let ui = ui_mut(w, cx);
    #[cfg(any(test, feature = "test-hooks"))]
    if let Some(asked) = &ui.chat.asked {
        #[cfg(test)]
        if let Some(why) = ui.chat.answer {
            return Err(why);
        }
        asked.borrow_mut().push(Asked::Send(text.to_owned()));
        return Ok(());
    }
    let client = ui.client.as_ref().ok_or(ChatRefused::NotInCall)?;
    let call = ui.state.voice.call.group_id;
    call_chat::send(client, call.ok_or(ChatRefused::NotInCall)?, text).map(|_| ())
}

/// Sends the failed line `id` again. Its button goes, and the field takes the keyboard.
fn again(id: [u8; 16], window: &mut Window, cx: &mut App) {
    let ui = ui_mut(wid(window), cx);
    let sent = match &ui.client {
        #[cfg(test)]
        _ if ui.chat.answer.is_some() => Err(ui.chat.answer.expect("an answer")),
        #[cfg(any(test, feature = "test-hooks"))]
        _ if ui.chat.asked.is_some() => {
            let asked = ui.chat.asked.as_ref().expect("asked");
            asked.borrow_mut().push(Asked::Again(id));
            Ok(None)
        }
        Some(client) => call_chat::send_again(client, id).map(Some),
        None => Err(ChatRefused::NotInCall),
    };
    match sent {
        Ok(went) => {
            ui.chat.busy = false;
            keep_keyboard(window, cx);
            let window = window.window_handle();
            cx.spawn(async move |cx| {
                let Some(Err(why)) = (match went {
                    Some(went) => Some(went.await),
                    None => None,
                }) else {
                    return;
                };
                let _ = window.update(cx, |_, window, cx| {
                    say_refused(why, window, cx);
                    window.refresh();
                });
            })
            .detach();
        }
        Err(why) => say_refused(why, window, cx),
    }
    window.refresh();
}

/// Draws the window again when a timeout is over, in `wait_s` seconds: nothing else says so.
fn look_again(wait_s: u64, window: &mut Window, cx: &mut App) {
    let w = wid(window);
    let wait = Duration::from_secs(wait_s.clamp(1, 3600));
    let at = cx.background_executor().now() + wait;
    // The clock counts whole seconds, so the same end is up to one later at the next draw.
    let set = ui_mut(w, cx).chat.looks_again.as_ref();
    if set.is_some_and(|(set, _)| *set <= at + Duration::from_secs(1)) {
        return;
    }
    let window = window.window_handle();
    let task = cx.spawn(async move |cx| {
        cx.background_executor().timer(wait).await;
        let _ = window.update(cx, |_, window, cx| {
            window.refresh();
            ui_mut(w, cx).chat.looks_again = None;
        });
    });
    ui_mut(w, cx).chat.looks_again = Some((at, task));
}

/// Test hook: nothing can be typed, as last drawn.
#[cfg(test)]
pub(crate) fn is_off_for_tests(w: WindowId, cx: &App) -> bool {
    ui_of(w, cx).is_some_and(|ui| ui.chat.off)
}

/// Test hook: what is typed, once there is a field.
#[cfg(test)]
pub(crate) fn draft_for_tests(w: WindowId, cx: &App) -> Option<String> {
    let field = ui_of(w, cx)?.chat.field.as_ref()?;
    Some(field.input.read(cx).value().to_string())
}

/// Test hook: the field has the keyboard.
#[cfg(test)]
pub(crate) fn take_focus_for_tests(w: WindowId, window: &mut Window, cx: &mut App) {
    let field = ui_of(w, cx).and_then(|u| u.chat.field.as_ref());
    let focus = field.expect("the field").input.read(cx).focus_handle(cx);
    window.focus(&focus, cx);
}

/// Test hook: the instance's clock is `ahead_s` ahead of the window's, and the client answers `refused` to what is sent.
#[cfg(test)]
pub(crate) fn answer_for_tests(
    w: WindowId,
    ahead_s: i64,
    refused: Option<ChatRefused>,
    cx: &mut App,
) {
    let chat = &mut ui_mut(w, cx).chat;
    (chat.ahead_s, chat.answer) = (ahead_s, refused);
}

/// Test hook: what is sent goes into the answer, not to a client.
#[cfg(any(test, feature = "test-hooks"))]
pub fn ask_for_tests(w: WindowId, cx: &mut App) -> Rc<std::cell::RefCell<Vec<Asked>>> {
    let asked = Rc::<std::cell::RefCell<Vec<Asked>>>::default();
    ui_mut(w, cx).chat.asked = Some(asked.clone());
    asked
}

// ---- The pane ------------------------------------------------------------------------------------------------------

/// What the shell gives the pane.
pub struct PaneIn<'a> {
    /// The channel whose stage it stands beside.
    pub channel: &'a Channel,
    pub clock: Clock,
    pub width: f32,
    /// Its button in the stage's title.
    pub button: &'a FocusHandle,
    pub on_close: Act,
}

/// The pane beside `channel`'s stage.
pub fn pane(at: PaneIn, window: &mut Window, cx: &mut App) -> Option<Stateful<Div>> {
    let w = wid(window);
    let state = ui_of(w, cx)?.state.clone();
    let body = if is_own(&state, at.channel) {
        open_body(&state, &at, window, cx)
    } else {
        closed_body(at.width)
    };
    // The call ended with the keyboard in the field: it is gone.
    if let Some(gone) = ui_mut(w, cx).chat.gone.take()
        && gone.is_focused(window)
    {
        window.focus(at.button, cx);
    }
    let chat = &mut ui_mut(w, cx).chat;
    let close_focus = match &chat.close_focus {
        Some(f) => f.clone(),
        None => {
            let made = cx.focus_handle().tab_stop(true);
            ui_mut(w, cx).chat.close_focus = Some(made.clone());
            made
        }
    };
    let (close, probe) = (at.on_close.clone(), close_focus.clone());
    let parts = ListParts {
        icon: None,
        title: t("callChat.title").into(),
        sub: None,
        close_id: "call-chat-close".into(),
        close_label: t("callChat.close").into(),
        on_close: Rc::new(move |_, window, cx| close(window, cx)),
        wrap_close: Some(Box::new(move |button| {
            tracked_focus("call-chat-close", &probe, button).into_any_element()
        })),
        close_focus: Some(close_focus),
        body,
    };
    let button = at.button.clone();
    Some(
        div()
            .id("call-chat")
            .debug_selector(|| "call-chat".to_owned())
            .size_full()
            .key_context(CONTEXT)
            .on_action(move |_: &LeaveChat, window, cx| window.focus(&button, cx))
            // The field would take these for itself, and has no pages.
            .capture_action(|_: &MovePageUp, window, cx| {
                cx.stop_propagation();
                scroll_page(-1.0, window, cx);
            })
            .capture_action(|_: &MovePageDown, window, cx| {
                cx.stop_propagation();
                scroll_page(1.0, window, cx);
            })
            .on_action(|_: &EarlierLines, window, cx| scroll_page(-1.0, window, cx))
            .on_action(|_: &LaterLines, window, cx| scroll_page(1.0, window, cx))
            .child(list_pane(parts)),
    )
}

fn scroll_page(way: f32, window: &mut Window, cx: &mut App) {
    let rows = &ui_mut(wid(window), cx).chat.rows;
    let view = rows.viewport_bounds().size.height;
    let mut by = view * (0.9 * way);
    // At the end the list counts from its last line's foot, not from the top of what is in sight.
    if way < 0.0 && rows.logical_scroll_top().item_ix >= rows.item_count() {
        by -= view;
    }
    rows.scroll_by(by);
    window.refresh();
}

/// Beside the stage of a call this device is not in.
fn closed_body(width: f32) -> AnyElement {
    let words = |key: &'static str, size, tone| {
        let lines = paragraph(
            t(key),
            size,
            root_line_height(size),
            tone,
            width - 2.0 * CLOSED_SIDE,
        );
        div()
            .debug_selector(move || String::from(key))
            .flex()
            .flex_col()
            .items_center()
            .children(lines)
    };
    div()
        .debug_selector(|| "call-chat-closed".to_owned())
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(CLOSED_GAP))
        .px(px(CLOSED_SIDE))
        .child(
            Icon::new(IconName::MessageSquare)
                .size(px(CLOSED_GLYPH))
                .color(color::FG_3),
        )
        .child(words("callChat.join", text::UI, color::FG_2))
        .child(words("callChat.joinWho", text::MICRO, color::FG_3))
        .into_any_element()
}

fn note(key: &'static str) -> Div {
    let size = text::MICRO;
    div()
        .debug_selector(move || String::from(key))
        .flex_none()
        .w_full()
        .px(px(SIDE))
        .pt(px(NOTE_TOP))
        .pb(px(NOTE_BOTTOM))
        .child(flow_paragraph(
            t(key),
            size,
            root_line_height(size),
            color::FG_3,
        ))
}

fn open_body(
    state: &std::sync::Arc<AppState>,
    at: &PaneIn,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let w = wid(window);
    let chat = &mut ui_mut(w, cx).chat;
    let rows = rows_of(state, &chat.opened);
    let sigs: Vec<RowSig> = rows.iter().map(|r| sig(r, &chat.whole)).collect();
    settle_rows(&chat.rows, &chat.drawn, &sigs);
    chat.drawn = sigs;
    let list_state = chat.rows.clone();
    let empty = rows.is_empty() && !state.voice.chat.joined_late;
    let held = call_chat::holds_back(state, instance_now(w, at.clock, cx));
    let look = Look {
        held: held.and_then(|why| words_of(why, state, at.clock)),
        state: state.clone(),
        channel: at.channel.clone(),
        clock: at.clock,
        width: at.width,
    };
    let log = div()
        .id("call-chat-log")
        .debug_selector(|| "call-chat-log".to_owned())
        .a11y(Role::Log, t("callChat.region"))
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .pb(px(FOOT))
        .flex()
        .flex_col();
    let log = if empty {
        log.justify_end().child(
            div()
                .debug_selector(|| "callChat.empty".to_owned())
                .px(px(SIDE))
                .child(line(
                    t("callChat.empty"),
                    text::UI,
                    root_line_height(text::UI),
                    color::FG_3,
                )),
        )
    } else {
        log.child(
            gpui::list(list_state, move |i, window, cx| {
                rows.get(i).map_or_else(
                    || div().into_any_element(),
                    |row| draw_row(row, i == 0, &look, window, cx),
                )
            })
            .size_full(),
        )
    };
    let composer = composer_of(state, at.clock, window, cx);
    div()
        .size_full()
        .flex()
        .flex_col()
        .min_h_0()
        .child(note("callChat.note"))
        .when(state.voice.chat.joined_late, |d| {
            d.child(note("callChat.late"))
        })
        .child(log)
        .child(composer)
        .into_any_element()
}

fn composer_of(state: &AppState, clock: Clock, window: &mut Window, cx: &mut App) -> AnyElement {
    let input = field(window, cx);
    let now_s = instance_now(wid(window), clock, cx);
    let held = call_chat::holds_back(state, now_s);
    let off = is_off(state, now_s);
    let chat = &mut ui_mut(wid(window), cx).chat;
    (chat.off, chat.clock) = (off, clock);
    let busy = chat.busy;
    let value = input.read(cx).value();
    let focused = input.read(cx).focus_handle(cx).is_focused(window);
    let too_long = call_chat::sendable(&value) == Err(ChatRefused::TooLong);
    let sendable = !off && call_chat::sendable(&value).is_ok();
    let paused = held == Some(ChatRefused::Paused);
    let placeholder = if paused {
        "callChat.paused"
    } else {
        "callChat.composer"
    };
    let mut lines = state.voice.chat.lines.iter();
    let why = match held {
        // The empty field says it itself.
        Some(ChatRefused::Paused) if value.is_empty() => None,
        Some(why @ (ChatRefused::Paused | ChatRefused::TimedOut)) => Some(why),
        // Why Send again is dimmed, whatever is typed.
        Some(ChatRefused::Busy) if lines.any(|l| l.state == LineState::Failed) => held,
        _ if too_long => Some(ChatRefused::TooLong),
        Some(ChatRefused::Busy) if busy => held,
        _ => None,
    };
    let under = why.and_then(|why| words_of(why, state, clock));
    let field = composer::plain_field(
        composer::PlainField {
            id: "call-chat-composer",
            name: t("callChat.composer").into(),
            placeholder: t(placeholder).into(),
            off,
        },
        &input,
        cx,
    );
    let send = composer::send_chip("call-chat-send", sendable)
        .on_click(|_, window, cx| submit(window, cx))
        .into_any_element();
    if let Some(until) = timeout_end(state, now_s) {
        look_again(until.saturating_sub(now_s), window, cx);
    }
    div()
        .flex_none()
        .w_full()
        .p(px(COMPOSER_PAD))
        // The field has sent it: no line break after it.
        .on_action(|_: &Enter, _, _| {})
        .child(composer_box(focused, !off, field, Some(send)))
        .children(under.map(|words| {
            let selector = words.clone();
            div()
                .debug_selector(move || selector.to_string())
                .mt(px(UNDER_GAP))
                .w_full()
                .child(flow_paragraph(
                    words,
                    text::SM,
                    root_line_height(text::SM),
                    color::FG_2,
                ))
        }))
        .into_any_element()
}
