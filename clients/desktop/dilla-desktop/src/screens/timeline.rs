//! The message log (packages/ui MessageLog and MessageRow, web `screens/conversation`, Signal §5.5): the channel's
//! welcome, day dividers, and one row per message: the 44px time gutter, the 30px avatar, the author and the body. The
//! body is the message's markdown laid out as the web lays it out ([`crate::screens::messages::body`]). A row continues
//! the run above it (no gutter time, avatar or author) when the same author wrote it within seven minutes, on the same
//! day (log-model.ts `groupedWithAbove`). The log keeps to its end until the person scrolls up, as the web log does at
//! present; PageUp and PageDown scroll it.
//!
//! Every height is the web CSS's (MessageLog.css, MessageRow.css) in Chromium's layout units, so the log's content has
//! the web's height and, at its end, the web's (whole-pixel) scroll offset. The log is not virtualised: every row of the
//! open timeline (the client's page: 100 rows, and 100 more for each "load earlier") is laid out. A plain row's parts and
//! height are remembered per window ([`ui::RowMemo`]) and the author book per state ([`author_book`]), so a draw of an
//! unchanged log parses no body (desktop polish 1, Task 2).
//!
//! While the history has more, a ghost "load earlier" button sits centred above the first row in the welcome's place; the
//! welcome shows only at the history's true start. Rows put in front keep the reader's place (MessageLog.tsx:103-114).
//!
//! Each row is a box of its own at its CSS position: it takes the hover fill and bar (`--bg-3`, 2px `--accent`), the
//! mention tint (`--warn-soft`, 2px `--mention`) and the flash of a jump, and holds the toolbar over its top edge.

use std::rc::Rc;
use std::sync::Arc;

use dilla_client::features::utilities::polls;
use dilla_client::state::bot::PollCheck;
use dilla_client::state::bot_admin::{MusicMarker, music_marker};
use dilla_client::state::messages::{Gone, TimelineUnavailable};
use dilla_client::state::{
    AppState, Channel, ChannelId, CommunityId, ConnectionStatus, Member, Timeline, TimelineItem,
    TimelineItemState, UserId,
};
use gpui::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, ParentElement, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::button::{Button, ButtonVariant};
use dilla_desktop_ui::components::tag::{Tag, TagKind, look};
use dilla_desktop_ui::components::{Avatar, AvatarShape, AvatarSize};
use dilla_desktop_ui::metrics::Density;
use dilla_desktop_ui::motion;
use dilla_desktop_ui::roving::opens_context_menu;
use dilla_desktop_ui::text::{
    Face, Line, MONO_ADVANCE, chromium_baseline, line, line_height, paragraph,
};
use dilla_desktop_ui::tokens::{color, font, motion as token, radius, text};
use dilla_desktop_ui::{Icon, IconName};

use crate::format;
use crate::screens::LABEL_TRACKING_WIDE;
use crate::screens::channel_list::keyboard_menu_at;
use crate::screens::dms::names::{absent_name, absent_words, gone_name};
use crate::screens::emoji_images;
use crate::screens::messages::body::{self, Laid};
use crate::screens::messages::css::len;
use crate::screens::messages::markdown::{self, Body, Pill};
use crate::screens::messages::selection::{self, LogSelection, Pane, PaneGeom, RowGeom};
use crate::screens::messages::ui::{self, MessageUi};
use crate::screens::messages::{actions, editor, links, row_menu, toolbar};
use crate::screens::restored::{self, Mark, Placed, restored_marks};
use crate::screens::shell::Clock;
use crate::slots::{self, SlotCx};
use crate::strings::{t, tf};

/// log-model.ts `GROUP_SECONDS`.
pub const GROUP_SECONDS: u64 = 7 * 60;

/// MessageRow.css: the 44px gutter, the 30px avatar, 10px between the columns, 16px right of the content.
const GUTTER: f32 = 44.0;
const AVATAR: f32 = 30.0;
/// The free room above a message avatar's top edge that its ledge reports.
const AVATAR_LEDGE_ROOM: f32 = 6.0;
const COLUMN_GAP: f32 = 10.0;
const ROW_RIGHT: f32 = 16.0;
/// The content's left edge: gutter, gap, avatar, gap.
const CONTENT_X: f32 = GUTTER + COLUMN_GAP + AVATAR + COLUMN_GAP;
/// A run's first row: 7px above, 3px below; a follow-up: 1px above and below. The gutter's time sits 18px down.
const ROW_TOP: f32 = 7.0;
const ROW_BOTTOM: f32 = 3.0;
const FOLLOW_PAD: f32 = 1.0;
const GUTTER_TOP: f32 = 18.0;
/// MessageRow.css `data-reply`: a reply's avatar moves 20px down (`margin-top: 1.25rem`), and so does its gutter's time
/// (`padding-top: 2.375rem`, the 18px plus 20px).
const REPLY_AVATAR_SHIFT: f32 = 20.0;
/// The row grid's 1px gap, and the empty attachment slot's 4px margin (`0.25rem`) every row keeps but the log's last.
const MAIN_GAP: f32 = 1.0;
const ATTACHMENTS_MARGIN: f32 = 4.0;
/// The head's gap between its parts (`gap: 0.5rem`).
const HEAD_GAP: f32 = 8.0;
/// MessageLog.css: 12px above the content, 6px below; the welcome's 16px 20px 18px padding, its 40px tile in a 1px
/// border and the title's 10px margin; the day divider's 4px 20px padding and 10px gap.
const LOG_TOP: f32 = 12.0;
const LOG_BOTTOM: f32 = 6.0;
/// The channel log's scope for what its rows remember of their entrances ([`motion::scope`]).
pub const LOG_SCOPE: &str = "channel-log";

/// What the arrows keep between the row they move to and the log's edge when they scroll it into view.
const REVEAL_MARGIN: f32 = 8.0;
const WELCOME_TOP: f32 = 16.0;
const WELCOME_X: f32 = 20.0;
const WELCOME_BOTTOM: f32 = 18.0;
const WELCOME_TILE: f32 = 42.0;
const WELCOME_TITLE_GAP: f32 = 10.0;
const DIVIDER_PAD: f32 = 4.0;
const DIVIDER_GAP: f32 = 10.0;
/// The button on the divider of a restored day: its padding and its height.
const DAY_BUTTON_X: f32 = 6.0;
const DAY_BUTTON: f32 = 24.0;
/// How far the button of a line of restored history begins before the messages' text.
const RESTORED_LINE_X: f32 = 8.0;
/// The "jump to first unread" pill's distance from the log's top edge.
const PILL_TOP: f32 = 8.0;
/// MessageLog.css `.d-message-log__earlier`: the 32px button (Button.css `.d-btn`); its `margin-bottom:
/// var(--group-gap)` steps with the density ([`Density::group_gap`]).
const EARLIER_HEIGHT: f32 = 32.0;

fn body_line() -> f32 {
    body::body_line()
}

// The head, its marks, the day divider and the welcome set no line height of their own (MessageRow.css, MessageLog.css):
// they take the root's `--line-height`, which steps with the density (Task 19b). The gutter's time keeps its own 1.5 and
// the body its 1.55, at every density.

fn head_line(d: Density) -> f32 {
    line_height(text::SM, d.line_height())
}
fn meta_line(d: Density) -> f32 {
    line_height(text::META, d.line_height())
}
/// `.d-message-row__gutter { line-height: 1.5 }`.
fn gutter_line() -> f32 {
    line_height(text::META, 1.5)
}
fn divider_height(d: Density) -> f32 {
    2.0 * DIVIDER_PAD + line_height(text::MICRO, d.line_height())
}
fn welcome_title_line(d: Density) -> f32 {
    line_height(text::WELCOME, d.line_height())
}
fn welcome_body_line(d: Density) -> f32 {
    line_height(text::UI, d.line_height())
}

/// The scroll handler of the log: whether the wheel moved up.
pub type OnWheel = std::rc::Rc<dyn Fn(bool, &mut gpui::App)>;

/// The "load earlier" button's press (Shell.tsx `loadEarlier`).
pub type OnEarlier = std::rc::Rc<dyn Fn(&mut gpui::App)>;

/// What the log shows above its first row (Conversation.tsx:394-399).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogHead {
    /// The timeline is not read yet.
    Loading,
    /// The history has more: the "load earlier" button.
    Earlier,
    /// The history's true start: the welcome.
    Welcome,
}

/// Conversation.tsx:396-399: the button while `hasEarlier`, the welcome only once the history is complete.
pub fn log_head(t: Option<&Timeline>) -> LogHead {
    match t {
        None => LogHead::Loading,
        Some(t) if t.has_earlier => LogHead::Earlier,
        Some(_) => LogHead::Welcome,
    }
}

/// MessageLog.tsx:103-114: the scroll offset that keeps the reader's place. A log that is not pinned and whose first row
/// changed had rows put in front, and moves by the whole growth of its height (a row arriving at the bottom in the same
/// frame included, as the web's does); a pinned log is set by the pin, and a first draw has nothing to keep.
pub fn anchored_offset(
    prev_first: Option<&str>,
    first: Option<&str>,
    prev_height: f32,
    height: f32,
    offset: f32,
    pinned: bool,
) -> f32 {
    if pinned || prev_first.is_none() || prev_first == first {
        return offset;
    }
    (offset + height - prev_height).max(0.0)
}

/// Shell.tsx:1788-1793 `scrollIntoView({ block: 'center' })`: the scroll offset that puts a row of `height` at `top` in the
/// middle of a viewport of `viewport` over content of `inner`, kept within the log.
pub fn centred_offset(top: f32, height: f32, viewport: f32, inner: f32) -> f32 {
    (top + height / 2.0 - viewport / 2.0).clamp(0.0, (inner - viewport).max(0.0))
}

/// The first item of the log the reader (`viewer`) has not read: `state Ok`, not theirs from any device, and stored after
/// `last_read` (the read marker the view opened with). The "new messages" divider sits above it.
pub fn divider_before(
    items: &[TimelineItem],
    viewer: Option<UserId>,
    last_read: u64,
) -> Option<usize> {
    items.iter().position(|i| {
        i.state == TimelineItemState::Ok && !i.mine(viewer) && i.seq.is_some_and(|s| s > last_read)
    })
}

/// Where the first unread message is, in the rows the log holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnreadAt {
    /// Nothing the log holds is unread.
    None,
    /// The row at this index is the first unread: the divider is above it.
    Row(usize),
    /// Every row the log holds is after the marker and the history has more: the first unread is further back.
    Earlier,
}

/// [`divider_before`] for loaded rows (`has_earlier`: the history holds more before them). The divider is only certain once
/// the rows hold the read boundary: one at or before the marker, or the history's true start; until then the first unread
/// may be in the rows not loaded.
pub fn unread_among(
    items: &[TimelineItem],
    viewer: Option<UserId>,
    has_earlier: bool,
    last_read: u64,
) -> UnreadAt {
    let Some(i) = divider_before(items, viewer, last_read) else {
        return UnreadAt::None;
    };
    let boundary = !has_earlier || items.iter().any(|i| i.seq.is_some_and(|s| s <= last_read));
    if boundary {
        UnreadAt::Row(i)
    } else {
        UnreadAt::Earlier
    }
}

/// [`unread_among`] for a loaded timeline.
pub fn unread_at(timeline: &Timeline, viewer: Option<UserId>, last_read: u64) -> UnreadAt {
    unread_among(&timeline.items, viewer, timeline.has_earlier, last_read)
}

/// The log's "new messages" divider for `channel`: the marker its view opened with ([`dilla_client::state::DividerKey`]).
fn unread_in(state: &AppState, channel: ChannelId) -> UnreadAt {
    let key = dilla_client::state::DividerKey {
        channel,
        thread: None,
    };
    match (state.dividers.get(&key), state.timelines.get(&channel)) {
        (Some(marker), Some(t)) => unread_at(t, state.account.user_id, *marker),
        _ => UnreadAt::None,
    }
}

/// What the log draws for one item.
struct Shown<'a> {
    item: &'a TimelineItem,
    grouped: bool,
    /// A follow-up that keeps a head line of its marks ([`marks_head`]).
    marks: bool,
    divider: Option<String>,
    /// The "new messages" divider is above this row.
    new_divider: bool,
    /// What is said above it of restored history.
    mark: Mark,
    last: bool,
    /// The body: its height now (from the memo), its elements only when the row is drawn.
    body: Plan,
    /// What other areas draw under the body ([`slots::message_extras`]), and its height.
    extras: Option<AnyElement>,
    extras_height: f32,
    /// What another area draws above the head (the reply line, [`slots::message_before_head`]), and its height.
    before: Option<AnyElement>,
    before_height: f32,
    /// The row's hover group.
    group: String,
    /// The row's place in the log: its automation ids are numbered by it.
    index: usize,
    /// A blocked person's message, not shown (T15): it draws the one line `block.collapsed` and nothing of the message.
    collapsed: bool,
}

impl Shown<'_> {
    /// What stands above the row, whose top is `top`: from the row up the new messages, where restored history begins, the
    /// day, and where restored history ended. The bar of its [`Mark`], and the top of its day.
    fn above(&self, top: f32, d: Density) -> ((f32, f32), f32) {
        let day = divider_height(d);
        let mut y = top - if self.new_divider { day } else { 0.0 };
        let mut bar = (y - restored::LINE, y);
        if self.mark == Mark::From {
            y = bar.0;
        }
        y -= if self.divider.is_some() { day } else { 0.0 };
        match self.mark {
            Mark::Day => bar = (y, y + day),
            Mark::UpTo => bar = (y - restored::LINE, y),
            Mark::From | Mark::None => {}
        }
        (bar, y)
    }

    fn shape(&self) -> RowShape {
        RowShape {
            grouped: self.grouped,
            marks: self.marks,
            last: self.last,
            before: before_shift(self.before_height),
            body: self.body.height(),
            extras: self.extras_height,
            divider: self.divider.is_some(),
            new_divider: self.new_divider,
            restored_line: matches!(self.mark, Mark::UpTo | Mark::From),
            collapsed: self.collapsed,
        }
    }
}

/// A row's body before it is drawn: the editor (always drawn), or the text and what it needs to be laid out.
enum Plan {
    Editor(Laid),
    Text {
        parts: Rc<Vec<Body>>,
        color: gpui::Hsla,
        height: f32,
    },
}

impl Plan {
    fn height(&self) -> f32 {
        match self {
            Self::Editor(l) => l.height,
            Self::Text { height, .. } => *height,
        }
    }

    /// The elements, laid out in `width`; the text's links and code cards act through `acts`; the chars `selected`
    /// filled behind in its colour ([`selected_in`]).
    fn laid(
        self,
        width: f32,
        y0: f32,
        code_age: Option<std::time::Duration>,
        acts: Option<(&links::Acts, &App)>,
        selected: Option<(std::ops::Range<usize>, gpui::Hsla)>,
    ) -> Laid {
        match self {
            Self::Editor(l) => l,
            Self::Text {
                parts,
                color,
                height,
            } => {
                let mut laid =
                    body::layout_selecting(&parts, width, color, y0, code_age, acts, selected);
                laid.height = height;
                laid
            }
        }
    }
}

/// What a row's height depends on.
#[derive(Clone, Copy, Debug)]
struct RowShape {
    grouped: bool,
    /// A follow-up's head line of marks ([`marks_head`]).
    marks: bool,
    last: bool,
    /// How far the head and the body move down for what is drawn above the head ([`before_shift`]).
    before: f32,
    /// The height of the row's body (its text, code cards and quotes, or the editor).
    body: f32,
    /// The height of the row's extras under its body (0 when no area draws any).
    extras: f32,
    /// A day divider above the row.
    divider: bool,
    /// The "new messages" divider above the row (the day divider, when both, sits above it).
    new_divider: bool,
    /// The line above the row where restored history begins or ends ([`restored::LINE`]).
    restored_line: bool,
    /// A blocked person's message shown as one line ([`collapsed_height`]).
    collapsed: bool,
}

/// Each row's top, from `start`, and the end of the last row: a divider, then the row, one after another.
fn row_tops(start: f32, rows: &[RowShape], d: Density) -> (Vec<f32>, f32) {
    let mut y = start;
    let mut tops = Vec::with_capacity(rows.len());
    for r in rows {
        if r.divider {
            y += divider_height(d);
        }
        if r.new_divider {
            y += divider_height(d);
        }
        if r.restored_line {
            y += restored::LINE;
        }
        tops.push(y);
        y += r.height(d);
    }
    (tops, y)
}

impl RowShape {
    /// The row's height at the density `d` ([`row_height`]).
    fn height(&self, d: Density) -> f32 {
        if self.collapsed {
            return collapsed_height();
        }
        row_height(
            self.grouped,
            self.marks,
            self.last,
            self.before,
            self.body,
            self.extras,
            d,
        )
    }
}

fn readable(i: &TimelineItem) -> bool {
    matches!(
        i.state,
        TimelineItemState::Ok | TimelineItemState::Pending | TimelineItemState::Failed
    )
}

/// log-model.ts `startsDay`: the item starts a local day the row above it (if any) is not in.
pub fn starts_day(prev: Option<&TimelineItem>, item: &TimelineItem, clock: Clock) -> bool {
    prev.is_none_or(|p| clock.day(p.ts) != clock.day(item.ts))
}

/// log-model.ts `groupedWithAbove`.
pub fn grouped_with_above(prev: Option<&TimelineItem>, item: &TimelineItem, clock: Clock) -> bool {
    let Some(prev) = prev else { return false };
    if item.sender_user.is_none() || prev.sender_user != item.sender_user {
        return false;
    }
    if !readable(prev) || !readable(item) || item.reply.is_some() {
        return false;
    }
    if starts_day(Some(prev), item, clock) {
        return false;
    }
    item.ts >= prev.ts && item.ts - prev.ts <= GROUP_SECONDS
}

/// The offset of the clock's zone at `secs`, in seconds east of UTC.
fn zone_of(clock: Clock, secs: i64) -> jiff::tz::Offset {
    clock.offset(secs.max(0))
}

/// log-model.ts `dayLabel`: today, yesterday, else the date.
pub fn day_label(ts: u64, clock: Clock) -> String {
    let zone = |secs: i64| zone_of(clock, secs);
    format::day_divider_in(ts, clock.now(), &zone, &format::date_locale())
}

/// The people a conversation names its authors from: a channel's server members; a DM's (a channel of no server) every
/// server's members, a person's first row kept (Shell.tsx `allMembers`, which `nameBook` reads for a DM).
///
/// Remembered per state (desktop polish 1, Task 2): a draw of the same `Arc<AppState>` reads the book it built, so it is
/// built again only when `set_state` brings a new state. A book is kept by its state's pointer with a `Weak` to it, which
/// keeps the allocation (so no later state can take that address) but not the state.
pub fn author_book(state: &Arc<AppState>, channel: &Channel) -> Arc<[Member]> {
    author_book_in(state, book_place(state, channel))
}

/// The server whose members `channel`'s book holds; `None` for a DM, whose book holds every server's.
fn book_place(state: &AppState, channel: &Channel) -> Option<CommunityId> {
    let dm = state.dms.get(channel.id).is_some();
    (!dm).then_some(channel.community_id)
}

/// [`author_book`] by its place ([`book_place`]): the state has no [`Channel`] for a DM.
pub fn author_book_in(state: &Arc<AppState>, place: Option<CommunityId>) -> Arc<[Member]> {
    BOOKS.with(|books| {
        let mut books = books.borrow_mut();
        books.retain(|b| b.state.strong_count() > 0);
        if let Some(b) = books
            .iter()
            .find(|b| std::ptr::eq(b.state.as_ptr(), Arc::as_ptr(state)) && b.place == place)
        {
            return b.members.clone();
        }
        let members = build_book(state, place);
        if books.len() >= BOOKS_KEPT {
            books.remove(0);
        }
        books.push(Book {
            state: Arc::downgrade(state),
            place,
            members: members.clone(),
        });
        members
    })
}

/// How many books are kept: one per window's open conversation is plenty.
const BOOKS_KEPT: usize = 8;

struct Book {
    state: std::sync::Weak<AppState>,
    place: Option<CommunityId>,
    members: Arc<[Member]>,
}

thread_local! {
    static BOOKS: std::cell::RefCell<Vec<Book>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn build_book(state: &AppState, place: Option<CommunityId>) -> Arc<[Member]> {
    #[cfg(test)]
    BOOK_BUILDS.with(|n| n.set(n.get() + 1));
    if let Some(community) = place {
        return state
            .members
            .get(&community)
            .map_or(&[][..], Vec::as_slice)
            .into();
    }
    let mut seen = std::collections::HashSet::new();
    let mut all: Vec<Member> = Vec::new();
    for community in &state.communities {
        for m in state.members.get(&community.id).into_iter().flatten() {
            if seen.insert(m.user_id) {
                all.push(m.clone());
            }
        }
    }
    all.into()
}

#[cfg(test)]
thread_local! {
    /// Tests: how many author books were built, and how many logs drawn, on this thread.
    static BOOK_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static DRAWN_LOGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Forgets the remembered author books (`messages::forget_memos`, on release): they hold member names.
pub fn forget_books() {
    BOOKS.with(|books| books.borrow_mut().clear());
}

/// webhook.ts and shell-model.ts `authorName`: the member's display name, else the username, else the viewer's own,
/// else [`absent_name`]. `place` is the server the log is in, `None` for a DM.
pub(crate) fn author(
    state: &AppState,
    members: &[Member],
    place: Option<CommunityId>,
    item: &TimelineItem,
) -> String {
    let Some(user) = item.sender_user else {
        let device = item.sender_device.map(|d| d.hex()).unwrap_or_default();
        return tf(
            "shell.message.unknownAuthor",
            &[("id", &device[..device.len().min(8)])],
        );
    };
    user_name(state, members, place, user)
}

/// [`author`] of a user with no message of their own to name: the requester a "started music" line names (the web's
/// `authorName` with `senderDevice: null`).
pub fn user_name(
    state: &AppState,
    members: &[Member],
    place: Option<CommunityId>,
    user: UserId,
) -> String {
    named_user(state, members, user).unwrap_or_else(|| absent_name(state, place, user))
}

/// The name [`user_name`] gives `user`, or `None` when nothing names them (the caller decides what to show).
fn named_user(state: &AppState, members: &[Member], user: UserId) -> Option<String> {
    if let Some(m) = members.iter().find(|m| m.user_id == user) {
        if !m.display.is_empty() {
            return Some(m.display.clone());
        }
        if !m.username.is_empty() {
            return Some(m.username.clone());
        }
    }
    if state.account.user_id == Some(user) && !state.account.username.is_empty() {
        return Some(state.account.username.clone());
    }
    None
}

/// Each channel of `community` with the name a `<#id>` pill shows for it (`None`: `#unknown`): what [`ui::RowMemo::names_print`]
/// fingerprints, so a rename or a change of view makes the log's pills again.
fn channel_labels(state: &AppState, community: CommunityId) -> Vec<(ChannelId, Option<String>)> {
    state
        .channels
        .iter()
        .filter(|c| c.community_id == community)
        .map(|c| {
            let name = dilla_client::features::notify::visible_channel_name(
                state,
                Some(community),
                &c.id.hex(),
            );
            (c.id, name)
        })
        .collect()
}

/// What a `<#id>` token in a message of `community` shows as: `#name` and the channel to open for a reader who may see
/// it (`notify::visible_channel_name`, the previews' rule, so the two never disagree), else `#unknown` opening nothing.
fn channel_pill(state: &AppState, community: CommunityId, id: &str) -> Pill {
    let name = dilla_client::features::notify::visible_channel_name(state, Some(community), id);
    let channel = name.as_ref().and_then(|_| {
        state
            .channels
            .iter()
            .find(|c| c.community_id == community && c.id.hex() == id)
            .map(|c| c.id)
    });
    match (name, channel) {
        (Some(name), Some(channel)) => Pill {
            label: format!("#{name}"),
            me: false,
            broadcast: false,
            user: None,
            channel: Some(channel),
        },
        _ => Pill {
            label: t("channel.unknown").to_owned(),
            me: false,
            broadcast: false,
            user: None,
            channel: None,
        },
    }
}

/// Whether a `<#id>` pill's click may open `channel` now: it is listed and the reader may see it, by the rule the pill
/// was drawn with ([`channel_pill`]). A pill drawn before the reader lost the view opens nothing.
pub(crate) fn may_open_channel(state: &AppState, channel: ChannelId) -> bool {
    state.channel(channel).is_some_and(|c| {
        dilla_client::features::notify::visible_channel_name(
            state,
            Some(c.community_id),
            &channel.hex(),
        )
        .is_some()
    })
}

/// The pill a token of a message of `community` shows as: a `#`-prefixed target is a channel ([`channel_pill`]), any
/// other a mention ([`mention_pill`]).
fn pill_of(
    state: &AppState,
    members: &[Member],
    community: CommunityId,
    target: &str,
    mentions_me: bool,
) -> Pill {
    match target.strip_prefix('#') {
        Some(id) => channel_pill(state, community, id),
        None => {
            let mut pill = mention_pill(state, members, target, mentions_me);
            // The pill opens a person's profile card (`members::open_card_for`), which is a member's: a person who is not
            // one of this community's (a DM's people, one who left) stays plain pill text.
            if pill.user.as_deref().is_some_and(|u| {
                crate::screens::messages::mentions::unhex16(u)
                    .is_none_or(|id| !is_member(state, community, UserId(id)))
            }) {
                pill.user = None;
            }
            pill
        }
    }
}

/// Whether the person `user` is a member of `community` (the ids compared as bytes: no hex made per row per frame).
pub(crate) fn is_member(state: &AppState, community: CommunityId, user: UserId) -> bool {
    state
        .members
        .get(&community)
        .is_some_and(|m| m.iter().any(|m| m.user_id == user))
}

/// shell-model.ts `mentionPill`: what a mention token shows as.
fn mention_pill(state: &AppState, members: &[Member], target: &str, mentions_me: bool) -> Pill {
    if target == "everyone" || target == "here" {
        return Pill {
            label: format!("@{target}"),
            me: mentions_me,
            broadcast: true,
            user: None,
            channel: None,
        };
    }
    if let Some(m) = members.iter().find(|m| m.user_id.hex() == target) {
        let name = if m.display.is_empty() {
            &m.username
        } else {
            &m.display
        };
        return Pill {
            label: format!("@{name}"),
            me: state.account.user_id.is_some_and(|u| u.hex() == target),
            broadcast: false,
            user: Some(target.to_owned()),
            channel: None,
        };
    }
    if state.account.user_id.is_some_and(|u| u.hex() == target) {
        return Pill {
            label: format!("@{}", state.account.username),
            me: true,
            broadcast: false,
            user: Some(target.to_owned()),
            channel: None,
        };
    }
    Pill {
        label: tf(
            "shell.message.mentionUnknown",
            &[("id", &target[..target.len().min(8)])],
        ),
        me: false,
        broadcast: false,
        user: None,
        channel: None,
    }
}

/// The automation ids of the private results after the log's last message (Task 20's `private_results`).
const PRIVATE_RESULT_IDS: [&str; 8] = [
    "private-result-0",
    "private-result-1",
    "private-result-2",
    "private-result-3",
    "private-result-4",
    "private-result-5",
    "private-result-6",
    "private-result-7",
];

/// A webhook post (Task 21's `decode_webhook_label`, MessageItem.tsx): the unedited message of `community`'s pinned Bot
/// user ending in its label line. Only that user's posts are read for it: the Bot defangs `[dilla-` in every text it
/// posts, a sender's included, so anyone else's stays text.
fn webhook_of(
    state: &AppState,
    community: CommunityId,
    item: &TimelineItem,
) -> Option<dilla_client::state::bot_admin::WebhookLabel> {
    let pinned = state.bot.catalogs.get(&community)?.bot_user?;
    if !item.bot || item.edited || item.sender_user != Some(pinned) {
        return None;
    }
    // MessageItem.tsx: a poll post or a music announcement is read as that, never as a webhook (`marker === null && music
    // === null`).
    if polls::final_poll_marker(&item.body).is_some() || music_marker(&item.body).is_some() {
        return None;
    }
    dilla_client::state::bot_admin::decode_webhook_label(&item.body)
}

/// A Bot's "started music" message (MessageItem.tsx:114-120): the unedited, non-poll message of a sender whose member row
/// is of account kind 1 (`sender_kind`; `None` when they are no member) and whose credential claims a Bot, ending in the
/// player marker. The credential alone is a claim any modified client can make, so a forged marker stays text. The row's
/// text ([`body_parts`]) and its card ([`crate::screens::bot_admin::player::music_card`]) both read this gate, so they
/// can never disagree.
pub fn announcement_marker(item: &TimelineItem, sender_kind: Option<u8>) -> Option<MusicMarker> {
    if !item.bot
        || sender_kind != Some(1)
        || item.edited
        || polls::final_poll_marker(&item.body).is_some()
    {
        return None;
    }
    music_marker(&item.body)
}

/// [`announcement_marker`] of `item` in `community`, its sender's kind read from the community's member rows.
pub fn announcement_in(
    state: &AppState,
    community: CommunityId,
    item: &TimelineItem,
) -> Option<MusicMarker> {
    let members = state.members.get(&community).map_or(&[][..], Vec::as_slice);
    announcement_marker(item, sender_kind(members, item))
}

/// What a poll post's body is (MessageItem.tsx `displayBody`): a Bot's post ending in the poll marker never reads as plain
/// markdown until it is known whether its card verifies.
#[derive(Clone, PartialEq, Eq)]
pub enum PollBody {
    /// Not a poll post: the body as it is.
    NoMarker,
    /// A verified poll: `poll.asked` naming the poll's creator (not the Bot).
    Asked(String),
    /// A post whose card is being verified: no text, the card's loading line stands for it.
    Pending,
    /// The post's own text with the marker line gone and its `<t:…>` tags as local times, before markdown.
    Fallback(String),
}

/// The variant and the lengths only: `Asked` and `Fallback` hold decrypted text, which never goes in Debug.
impl std::fmt::Debug for PollBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoMarker => f.write_str("NoMarker"),
            Self::Asked(n) => write!(f, "Asked(<{} bytes>)", n.len()),
            Self::Pending => f.write_str("Pending"),
            Self::Fallback(t) => write!(f, "Fallback(<{} bytes>)", t.len()),
        }
    }
}

/// [`PollBody`] of `item`. `live` is whether a client is running (the web's `p.client !== undefined`): only then can a
/// card verify, so a fixture or a closed session shows the text at once. The sender must be a kind-1 member (a credential
/// alone is a claim any client can make), as [`announcement_marker`] gates the music line.
pub fn poll_body(
    item: &TimelineItem,
    state: &AppState,
    community: Option<CommunityId>,
    live: bool,
    zone: &jiff::tz::TimeZone,
) -> PollBody {
    poll_body_in(item, state, community, live, zone, None)
}

/// [`poll_body`] of a post shown in `thread` (the thread's root id; `None` in the channel's log). A poll held for another
/// place is no card here (PollCard.tsx rejects a record whose `threadId` differs), so the post reads as its text.
pub fn poll_body_in(
    item: &TimelineItem,
    state: &AppState,
    community: Option<CommunityId>,
    live: bool,
    zone: &jiff::tz::TimeZone,
    thread: Option<dilla_client::state::MessageId>,
) -> PollBody {
    let members = community
        .and_then(|c| state.members.get(&c))
        .map_or(&[][..], Vec::as_slice);
    if !item.bot
        || sender_kind(members, item) != Some(1)
        || polls::final_poll_marker(&item.body).is_none()
    {
        return PollBody::NoMarker;
    }
    let readable = !item.edited && item.state == TimelineItemState::Ok;
    // The thread's root row has a card state of its own (the web's is per card, with the thread in its scope): its record is
    // never the log's, and its checks are `root_poll_checks`, so it shows nothing while its read runs and the post's text once
    // that gave up.
    let root = thread.is_some() && thread == item.msg_id;
    if !root
        && readable
        && let Some(poll) = item.msg_id.and_then(|m| state.bot.polls.get(&m))
    {
        if poll.thread != thread {
            return PollBody::Fallback(poll_fallback(&item.body, zone));
        }
        return PollBody::Asked(user_name(state, members, community, poll.creator));
    }
    // `Retry` is a given-up post being read again: it still shows as given up until the read succeeds.
    let gave_up = item
        .msg_id
        .and_then(|m| state.bot.checks(root).get(&m))
        .is_some_and(|c| matches!(c, PollCheck::GaveUp(_) | PollCheck::Retry(_)));
    if readable
        && live
        && community.is_some()
        && state.account.user_id.is_some()
        && item.sender_user.is_some()
        && !gave_up
    {
        return PollBody::Pending;
    }
    PollBody::Fallback(poll_fallback(&item.body, zone))
}

/// MessageItem.tsx `fallback` of a poll post: the final marker line removed (with the newline before it), each
/// `<t:seconds:style>` tag as the local time, or left as it is when that gives none.
fn poll_fallback(body: &str, zone: &jiff::tz::TimeZone) -> String {
    const MARKER: usize = "[dilla-poll:v1:".len() + 32 + 1;
    let mut text = body;
    if let Some(at) = text.len().checked_sub(MARKER)
        && text.is_char_boundary(at)
        && polls::final_poll_marker(&text[at..]).is_some()
        && text[at..].starts_with('[')
    {
        text = text[..at].strip_suffix('\n').unwrap_or(&text[..at]);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("<t:") {
        out.push_str(&rest[..open]);
        let tag = &rest[open..];
        let digits = tag[3..].bytes().take_while(u8::is_ascii_digit).count();
        let close = 3 + digits;
        let style = tag.as_bytes().get(close + 1);
        let shaped = digits > 0
            && tag.as_bytes().get(close) == Some(&b':')
            && style.is_some_and(|s| b"tTdDfFR".contains(s))
            && tag.as_bytes().get(close + 2) == Some(&b'>');
        if !shaped {
            out.push_str("<t:");
            rest = &tag[3..];
            continue;
        }
        let raw = &tag[..close + 3];
        let when = tag[3..close]
            .parse::<i64>()
            .ok()
            .and_then(|s| format::local_utility_time(s, zone));
        out.push_str(when.as_deref().unwrap_or(raw));
        rest = &tag[close + 3..];
    }
    out.push_str(rest);
    out
}

/// The zone times in the log are drawn in: UTC under a fixture's frozen clock, else the system's.
pub(crate) fn zone_for(clock: Clock) -> jiff::tz::TimeZone {
    match clock {
        Clock::Fixed { utc: true, .. } => jiff::tz::TimeZone::UTC,
        _ => jiff::tz::TimeZone::system(),
    }
}

/// Whether `item` is the community Bot's post: its credential claims it AND the member row of its sender is a Bot (kind 1),
/// as the web's `item.bot && isCommunityBot(...)`; the claim is signed by the sender alone, so it is never trusted alone.
pub(crate) fn is_community_bot(members: &[Member], item: &TimelineItem) -> bool {
    item.bot
        && members
            .iter()
            .any(|m| Some(m.user_id) == item.sender_user && m.kind == 1)
}

fn sender_kind(members: &[Member], item: &TimelineItem) -> Option<u8> {
    members
        .iter()
        .find(|m| Some(m.user_id) == item.sender_user)
        .map(|m| m.kind)
}

/// The head's "via webhook <name>" after the tag, for a webhook post ([`webhook_of`]).
fn via_mark(state: &AppState, community: CommunityId, item: &TimelineItem) -> Option<String> {
    webhook_of(state, community, item)
        .map(|w| tf("message.viaWebhook", &[("name", w.name.as_str())]))
}

/// The body a row shows: the message's markdown for a readable one (a webhook post's text before its label line), the
/// state's note for the rest.
fn body_parts(
    state: &AppState,
    members: &[Member],
    community: CommunityId,
    item: &TimelineItem,
    live: bool,
    zone: &jiff::tz::TimeZone,
) -> Vec<Body> {
    // No window: the names and fallbacks of the community's emoji, no pictures (a copy, a screen reader's text).
    let emoji = emoji_images::catalog(state, community);
    special_body(state, members, community, item, live, zone, &emoji)
        .unwrap_or_else(|| plain_body(state, members, community, item, &emoji).0)
}

/// The plain markdown of `item.body` (a message of `community`), and whether a mention or a channel token in it was
/// resolved from the names.
fn plain_body(
    state: &AppState,
    members: &[Member],
    community: CommunityId,
    item: &TimelineItem,
    emoji: &dyn Fn(&str, &str) -> markdown::EmojiRef,
) -> (Vec<Body>, bool) {
    // A mention, a channel or an emoji in it reads state besides the body: the row is made again when those change.
    let named = std::cell::Cell::new(false);
    let parts = markdown::parse_markdown(
        &item.body,
        &|target| {
            named.set(true);
            pill_of(state, members, community, target, item.mention)
        },
        &|name, id| {
            named.set(true);
            emoji(name, id)
        },
    );
    (parts, named.get())
}

/// The parts of a message this device's store does not hold (a reported one, from the report itself), written in
/// `community` if this device is there. Its names are this device's own; none of its pills opens anything.
pub(crate) fn foreign_parts(
    state: &Arc<AppState>,
    community: Option<CommunityId>,
    body: &str,
) -> Vec<Body> {
    // No server has this id, so nothing in it is named.
    let place = community.unwrap_or(CommunityId([0; 16]));
    let members = match community {
        Some(_) => author_book_in(state, community),
        None => Arc::default(),
    };
    let emoji = crate::screens::emoji_images::catalog(state, place);
    let mut parts = markdown::parse_markdown(
        body,
        &|target| pill_of(state, &members, place, target, false),
        &emoji,
    );
    markdown::still(&mut parts);
    parts
}

/// What a deleted message's row says: that a moderator removed it, or that this device could not check who did.
pub(super) fn deleted_key(item: &TimelineItem) -> &'static str {
    match item.gone() {
        Some(Gone::ByModerator) => "shell.message.deletedByModerator",
        Some(Gone::Unverified) => "shell.message.deletedUnverified",
        Some(Gone::ByAuthor) | None => "shell.message.deleted",
    }
}

/// A row's body when it is not the plain markdown of its text ([`plain_body`]): a state's note, a poll post, the music
/// announcement or a webhook post. These read other state than the row's, so they are made on every draw.
fn special_body(
    state: &AppState,
    members: &[Member],
    community: CommunityId,
    item: &TimelineItem,
    live: bool,
    zone: &jiff::tz::TimeZone,
    emoji: &dyn Fn(&str, &str) -> markdown::EmojiRef,
) -> Option<Vec<Body>> {
    Some(match item.state {
        TimelineItemState::CannotRead => vec![Body::Text(t("shell.message.cannotRead").to_owned())],
        TimelineItemState::Deleted => vec![Body::Text(t(deleted_key(item)).to_owned())],
        _ => {
            // A poll post is read before anything else: its marker excludes a music announcement and a webhook.
            let poll = poll_body(item, state, Some(community), live, zone);
            match &poll {
                PollBody::NoMarker => {}
                PollBody::Asked(name) => {
                    return Some(vec![Body::Text(tf(
                        "poll.asked",
                        &[("name", name.as_str())],
                    ))]);
                }
                PollBody::Pending => return Some(Vec::new()),
                PollBody::Fallback(text) => {
                    return Some(markdown::parse_markdown(
                        text,
                        &|target| pill_of(state, members, community, target, item.mention),
                        emoji,
                    ));
                }
            }
            // The announcement's text is the Bot's line, whoever the marker names (MessageItem.tsx `displayBody`).
            if let Some(marker) = announcement_marker(item, sender_kind(members, item)) {
                let room = state
                    .channels
                    .iter()
                    .find(|c| c.id == marker.voice_channel && c.community_id == community)
                    .map_or_else(|| t("music.someRoom").to_owned(), |c| c.name.clone());
                let name = user_name(state, members, Some(community), marker.requester);
                return Some(vec![Body::Text(tf(
                    "music.started",
                    &[("name", name.as_str()), ("room", room.as_str())],
                ))]);
            }
            // A webhook post's text is before its label line; any other post is plain.
            let webhook = webhook_of(state, community, item)?;
            markdown::parse_markdown(
                &webhook.text,
                &|target| pill_of(state, members, community, target, item.mention),
                emoji,
            )
        }
    })
}

/// A row's body parts and height in `width` ([`body::height_cached`]; an empty body keeps its line). A plain row comes
/// from `memo` while its body, the names a mention in it reads (`names`) and the width are unchanged, so a draw of an
/// unchanged log parses nothing; the other rows ([`special_body`]) are made again.
#[allow(clippy::too_many_arguments)]
fn row_text(
    memo: &ui::RowMemo,
    names: u64,
    state: &AppState,
    members: &[Member],
    community: CommunityId,
    item: &TimelineItem,
    live: bool,
    zone: &jiff::tz::TimeZone,
    width: f32,
    emoji: &dyn Fn(&str, &str) -> markdown::EmojiRef,
) -> (Rc<Vec<Body>>, f32) {
    let height_of = |parts: &[Body]| {
        if parts.is_empty() {
            body_line()
        } else {
            body::height_cached(parts, width)
        }
    };
    if let Some(parts) = special_body(state, members, community, item, live, zone, emoji) {
        let height = height_of(&parts);
        return (Rc::new(parts), height);
    }
    let body = ui::RowMemo::body_print(item);
    memo.row(&item.key, body, names, width, || {
        let (parts, named) = plain_body(state, members, community, item, emoji);
        let height = height_of(&parts);
        (parts, named, height)
    })
}

/// The body as a screen reader reads it: the text with each mention as its pill's label (`@name`), code as written.
pub fn spoken_body(parts: &[Body]) -> String {
    body::spoken(parts)
}

/// A message row's accessible name: MessageRow.tsx labels the `<article>` by its head (the author and the time), then
/// the body follows; here both are the name, as the row's text has no nodes of its own.
pub(crate) fn spoken_row(name: &str, time: &str, body: &str) -> String {
    format!("{name}, {time}: {body}")
}

/// [`spoken_row`] of `item`: its author as the log names them, its time in the log's zone, its body as read.
pub fn spoken_item(
    state: &AppState,
    members: &[Member],
    community: CommunityId,
    item: &TimelineItem,
    clock: Clock,
    live: bool,
) -> String {
    spoken_item_of(
        state,
        members,
        community,
        item,
        clock,
        live,
        None,
        Rc::default(),
    )
}

/// [`spoken_item`] of a row whose body `parts` are already made (the log's draw: a plain row's come from its memo, so
/// naming the row parses nothing); `None` makes them. Its spoilers `revealed` are read as their text, as they are drawn.
#[allow(clippy::too_many_arguments)]
fn spoken_item_of(
    state: &AppState,
    members: &[Member],
    community: CommunityId,
    item: &TimelineItem,
    clock: Clock,
    live: bool,
    parts: Option<&[Body]>,
    revealed: Rc<std::collections::HashSet<u16>>,
) -> String {
    // The history gap marker is one sentence: it has no author, time or body.
    if item.is_history_gap() {
        return gap_sentence(item).to_owned();
    }
    let name = author(state, members, Some(community), item);
    let zone = |secs: i64| zone_of(clock, secs);
    let time = format::time_in(item.ts, &zone);
    let zone = zone_for(clock);
    // A post whose card is being verified has no text; the card's `poll.loading` status is what the web's log announces
    // with it (PollCard.tsx), so that is its body here.
    if poll_body(item, state, Some(community), live, &zone) == PollBody::Pending {
        return spoken_row(&name, &time, t("poll.loading"));
    }
    let body = match parts {
        Some(parts) => body::spoken_revealed(parts, revealed),
        None => body::spoken_revealed(
            &body_parts(state, members, community, item, live, &zone),
            revealed,
        ),
    };
    let mut said = spoken_row(&name, &time, &body);
    if let Some(gone) = crate::screens::attachments::file_menu::places_said(item) {
        said = format!("{said} {gone}");
    }
    with_origin(state, members, item, said)
}

/// `said` of a row, with where the row came from when this device did not get it live. The log and the thread pane.
pub(crate) fn with_origin(
    state: &AppState,
    members: &[Member],
    item: &TimelineItem,
    said: String,
) -> String {
    // A row restored from the history backup says so in its name (R56). What is painted is by the day, not on the row.
    if matches!(item.provenance, dilla_client::state::Provenance::Archive) {
        return format!("{said} ({})", t("archive.label"));
    }
    // A row another member shared says who (Part C wave 4); the painted caption is the same text.
    if let Some(mark) = shared_mark(state, members, item) {
        return format!("{said} ({mark})");
    }
    said
}

/// What the log reads out as it arrives (MessageLog.tsx `aria-live="polite" aria-relevant="additions"`): the newest
/// readable message of the open log when another person wrote it (the viewer's own from another device is not read out) and
/// it is newer than `seen`, the key last spoken (or the tail when the log opened). Returns the key to remember and, when there is one, the text to announce.
pub fn arrival(
    state: &AppState,
    channel: &Channel,
    clock: Clock,
    seen: Option<&(ChannelId, String)>,
) -> Option<((ChannelId, String), Option<String>)> {
    let items = &state.timelines.get(&channel.id)?.items;
    let last = items.last()?;
    // A poll post that has resolved (verified, or given up) is a new addition to the web's polite log (its text and card
    // appear), so it is announced again under a key of its own.
    let zone = zone_for(clock);
    let resolved = !matches!(
        poll_body(last, state, Some(channel.community_id), true, &zone),
        PollBody::NoMarker | PollBody::Pending
    );
    let key = (
        channel.id,
        if resolved {
            format!("{}#resolved", last.key)
        } else {
            last.key.clone()
        },
    );
    match seen {
        Some(s) if *s == key => None,
        // Another log (or the first look at this one): its tail is what was already there.
        Some((c, _)) if *c != channel.id => Some((key, None)),
        None => Some((key, None)),
        Some(_) if last.mine(state.account.user_id) || !readable(last) => Some((key, None)),
        // A blocked person's message is not read out (T15).
        Some(_)
            if last
                .sender_user
                .is_some_and(|u| dilla_client::features::blocks::is_blocked(state, u)) =>
        {
            Some((key, None))
        }
        Some(_) => {
            // Built once per new arrival, not per draw.
            let members = build_book(state, book_place(state, channel));
            // Only the running shell announces arrivals, so a poll's card can verify.
            let text = spoken_item(state, &members, channel.community_id, last, clock, true);
            Some((key, Some(text)))
        }
    }
}

/// A follow-up whose head shows a mark (a webhook's "via", edited, pinned, the send state) keeps a head line of its marks
/// (MessageRow.css: a grouped head leaves the flow only when everything in it is for a screen reader).
fn marks_head(state: &AppState, community: CommunityId, item: &TimelineItem) -> bool {
    !head_marks(item).is_empty() || via_mark(state, community, item).is_some() || is_shared(item)
}

/// Where a row's body starts, below the row's top: a follow-up's at its padding, under its marks' line when it keeps one.
fn body_offset(grouped: bool, marks: bool, d: Density) -> f32 {
    match (grouped, marks) {
        (true, false) => FOLLOW_PAD,
        // The grouped head is a flex row whose only in-flow children are meta spans (the author is screen-reader only,
        // absolutely placed): a flex container has no strut, so it is one meta line high (MessageRow.css).
        (true, true) => FOLLOW_PAD + meta_line(d) + MAIN_GAP,
        (false, _) => ROW_TOP + head_line(d) + MAIN_GAP,
    }
}

/// The attachments slot's height (the grid's 1px gap and its 4px margin) between the body and the other areas' parts:
/// none in the log's last row when it is empty (MessageLog.css `:last-child .d-message-row__attachments:empty`).
pub(crate) fn attachments_slot(last: bool) -> f32 {
    if last {
        0.0
    } else {
        MAIN_GAP + ATTACHMENTS_MARGIN
    }
}

/// How far the head and the body move down for a part `height` px high above the head (the reply line, `order: -1` in
/// the row's grid): its height and the grid's 1px gap; nothing without one.
fn before_shift(height: f32) -> f32 {
    if height > 0.0 { height + MAIN_GAP } else { 0.0 }
}

/// Whether `item` is a stored message of a person this device blocked (T15): never the own, a pending one or a removed one.
pub(crate) fn from_blocked(state: &AppState, item: &TimelineItem) -> bool {
    item.state == TimelineItemState::Ok
        && !item.own
        && item
            .sender_user
            .is_some_and(|u| dilla_client::features::blocks::is_blocked(state, u))
}

/// Whether `item` is drawn as a follow-up of `prev` ([`grouped_with_above`]), except under a collapsed row: that line has
/// no head to group under, so the row starts a run and shows its own (T15).
fn grouped_in_log(
    state: &AppState,
    prev: Option<&TimelineItem>,
    item: &TimelineItem,
    clock: Clock,
    revealed: &std::collections::HashSet<String>,
) -> bool {
    grouped_with_above(prev, item, clock) && !prev.is_some_and(|p| is_collapsed(state, p, revealed))
}

/// Whether the log draws `item` as the one collapsed line: it is from a blocked person and was not shown in this view
/// (`revealed`, by row key).
pub(crate) fn is_collapsed(
    state: &AppState,
    item: &TimelineItem,
    revealed: &std::collections::HashSet<String>,
) -> bool {
    from_blocked(state, item) && !revealed.contains(&item.key)
}

/// "Blocked message — show": the row `key` is drawn in full from now on, until this view closes.
fn show_blocked(ui: &gpui::Entity<MessageUi>, key: &str, cx: &mut App) {
    ui.update(cx, |u, cx| {
        u.revealed.insert(key.to_owned());
        cx.notify();
    });
}

/// A blocked person's collapsed row: one body line in a row's own padding, whatever the density.
pub(crate) fn collapsed_height() -> f32 {
    ROW_TOP + body_line() + ROW_BOTTOM
}

/// The height Chromium gives a row with a body `body` px high, `extras` px of other areas' parts under the body and
/// `before` px (a [`before_shift`]) above its head, at the density `d` (its head line's).
fn row_height(
    grouped: bool,
    marks: bool,
    last: bool,
    before: f32,
    body: f32,
    extras: f32,
    d: Density,
) -> f32 {
    let slot = attachments_slot(last);
    let body = before + body + extras;
    if grouped && marks {
        FOLLOW_PAD + meta_line(d) + MAIN_GAP + body + slot + FOLLOW_PAD
    } else if grouped {
        FOLLOW_PAD + body + slot + FOLLOW_PAD
    } else {
        ROW_TOP + head_line(d) + MAIN_GAP + body + slot + ROW_BOTTOM
    }
}

/// The welcome's lines, wrapped to the log's width less its padding (Shell.tsx `welcome`): a channel's "Welcome to
/// #name" over "This is the start of #name.", a DM's name over "This is the start of your conversation.".
/// The welcome's title and body as text (MessageLog.tsx's `<h2>` and `<p>`), for the reader's nodes.
fn welcome_text(channel: &str, dm: bool) -> (String, String) {
    if dm {
        (channel.to_owned(), t("shell.log.welcomeDmBody").to_owned())
    } else {
        (
            tf("shell.log.welcome", &[("channel", channel)]),
            tf("shell.log.welcomeBody", &[("channel", channel)]),
        )
    }
}

/// Conversation.tsx:397: the log is busy while its timeline or a "load earlier" is being read. A log that cannot be shown
/// is not: a screen reader may keep a busy log's text, here the reason, to itself.
fn log_busy(head: LogHead, unavailable: bool, loading_earlier: bool) -> bool {
    (head == LogHead::Loading && !unavailable) || loading_earlier
}

/// The head's title and body for the log: the welcome. A timeline not read yet draws [`loading_key`]'s one line instead
/// (never the welcome of an empty channel).
fn head_text(channel: &str, dm: bool) -> (String, String) {
    welcome_text(channel, dm)
}

/// The line a log shows while its timeline is not read: why it cannot be shown, when it cannot (`unavailable`); else
/// loading when the gateway is up, or waiting for it.
fn loading_key(link: ConnectionStatus, unavailable: Option<&TimelineUnavailable>) -> &'static str {
    if let Some(why) = unavailable {
        match why {
            TimelineUnavailable::FeedRefused { .. } => "shell.log.feedRefused",
            TimelineUnavailable::FeedInvalid { .. } => "shell.log.feedInvalid",
        }
    } else if link == ConnectionStatus::Online {
        "shell.log.loading"
    } else {
        "shell.log.waiting"
    }
}

fn welcome_lines(texts: &(String, String), width: f32, d: Density) -> (Vec<Line>, Vec<Line>) {
    let inner = width - 2.0 * WELCOME_X;
    let (title, body) = texts;
    let title = paragraph(
        title,
        text::WELCOME,
        welcome_title_line(d),
        color::FG,
        inner,
    )
    .into_iter()
    .map(|l| l.weight(font::WEIGHT_DISPLAY))
    .collect();
    let body = paragraph(body, text::UI, welcome_body_line(d), color::FG_2, inner);
    (title, body)
}

/// Conversation.tsx:394-395: the note under the welcome of a community channel whose loaded log is empty. `shell.log.emptyMade`
/// when this client made the channel in this session (`madeHere`), else `shell.log.empty`; a DM, a log with rows and one
/// still loading have none.
pub fn empty_note(
    state: &AppState,
    channel: ChannelId,
    dm: bool,
    items: usize,
    loaded: bool,
) -> Option<&'static str> {
    if dm || items > 0 || !loaded {
        return None;
    }
    Some(if state.made_channels.contains(&channel) {
        "shell.log.emptyMade"
    } else {
        "shell.log.empty"
    })
}

/// `.d-message-log__welcome + .d-message-log__empty { padding: 0 1.25rem 0.5rem }`: the note's bottom padding. Its sides are
/// the welcome's ([`WELCOME_X`]).
const EMPTY_NOTE_BOTTOM: f32 = 8.0;

/// The note's lines (`font-size: var(--text-sm); color: var(--fg-3)`, no line height of its own, so the root's) and its
/// height with the bottom padding.
fn empty_note_lines(key: &str, width: f32) -> (Vec<Line>, f32) {
    let lh = dilla_desktop_ui::text::root_line_height(text::SM);
    let lines = paragraph(t(key), text::SM, lh, color::FG_3, width - 2.0 * WELCOME_X);
    let height = lines.len() as f32 * lh + EMPTY_NOTE_BOTTOM;
    (lines, height)
}

/// The end of the log while this device waits to be let back into the conversation (Claude Design 2026-12-29, A3).
struct WaitingNote {
    title: Vec<Line>,
    body: Vec<Line>,
    height: f32,
}

fn waiting_note(width: f32) -> WaitingNote {
    let part = |key: &str, size, ink| {
        let lh = dilla_desktop_ui::text::root_line_height(size);
        let lines = paragraph(t(key), size, lh, ink, width - 2.0 * WELCOME_X);
        let height = lines.len() as f32 * lh;
        (lines, height)
    };
    let (title, title_height) = part("conversation.waitingRejoin.title", text::UI, color::FG);
    let (body, body_height) = part("conversation.waitingRejoin.body", text::SM, color::FG_2);
    WaitingNote {
        title,
        body,
        height: 2.0 * EMPTY_NOTE_BOTTOM + title_height + body_height,
    }
}

/// `note` at `top`, read out politely, whole, as it appears.
fn draw_waiting(note: WaitingNote, top: f32, width: f32) -> AnyElement {
    let said = format!(
        "{} {}",
        t("conversation.waitingRejoin.title"),
        t("conversation.waitingRejoin.body")
    );
    div()
        .absolute()
        .left(px(WELCOME_X))
        .top(px(top.round()))
        .w(px((width - 2.0 * WELCOME_X).max(1.0)))
        .h(px(note.height))
        .py(px(EMPTY_NOTE_BOTTOM))
        .flex()
        .flex_col()
        .id("log-waiting")
        .debug_selector(|| "log-waiting".to_owned())
        .a11y(Role::Status, said)
        .live(dilla_desktop_ui::a11y::Live::Polite)
        .children(note.title)
        .children(note.body)
        .into_any_element()
}

fn welcome_height(title: usize, body: usize, d: Density) -> f32 {
    WELCOME_TOP
        + WELCOME_TILE
        + WELCOME_TITLE_GAP
        + title as f32 * welcome_title_line(d)
        + body as f32 * welcome_body_line(d)
        + WELCOME_BOTTOM
}

/// The log's content, every element at its CSS position (content coordinates, logical px). Lines keep their fractions
/// ([`Line::exact`]); boxes take the whole pixel Chromium paints them on (the position rounded).
struct Placer {
    out: Vec<AnyElement>,
    /// The window's density: the welcome's and the divider's line heights.
    density: Density,
}

impl Placer {
    fn line(&mut self, line: Line, x: f32, top: f32) {
        self.out.push(line.exact(x, top));
    }

    fn block(&mut self, x: f32, top: f32, element: impl IntoElement) {
        self.out.push(
            div()
                .absolute()
                .left(px(x.round()))
                .top(px(top.round()))
                .child(element)
                .into_any_element(),
        );
    }

    /// [`Self::block`] at the fractional position (an inline glyph inside a text run).
    fn block_exact(&mut self, x: f32, top: f32, element: impl IntoElement) {
        self.out.push(
            div()
                .absolute()
                .left(px(x))
                .top(px(top))
                .child(element)
                .into_any_element(),
        );
    }

    /// The welcome at `top`; answers its height.
    fn welcome(
        &mut self,
        top: f32,
        glyph: IconName,
        (title, body): (Vec<Line>, Vec<Line>),
        (title_text, body_text): (String, String),
        width: f32,
    ) -> f32 {
        self.block(
            WELCOME_X,
            top + WELCOME_TOP,
            div()
                .size(px(WELCOME_TILE))
                .rounded(radius::LG)
                .bg(color::SURFACE_TILE)
                .border_1()
                .border_color(color::HAIRLINE_2)
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(glyph).size(len(20.)).color(color::ACCENT)),
        );
        let d = self.density;
        let height = welcome_height(title.len(), body.len(), d);
        let mut y = top + WELCOME_TOP + WELCOME_TILE + WELCOME_TITLE_GAP;
        // The heading and the paragraph a reader finds, over the lines they are painted as.
        let (title_h, body_h) = (
            title.len() as f32 * welcome_title_line(d),
            body.len() as f32 * welcome_body_line(d),
        );
        let inner = (width - 2.0 * WELCOME_X).max(1.0);
        self.block(
            WELCOME_X,
            y,
            dilla_desktop_ui::a11y::heading(2, title_text, div().w(px(inner)).h(px(title_h))),
        );
        self.block(
            WELCOME_X,
            y + title_h,
            dilla_desktop_ui::a11y::paragraph(body_text, div().w(px(inner)).h(px(body_h))),
        );
        for l in title {
            self.line(l, WELCOME_X, y);
            y += welcome_title_line(d);
        }
        for l in body {
            self.line(l, WELCOME_X, y);
            y += welcome_body_line(d);
        }
        height
    }

    /// A day divider at `top`, `width` wide: the tracked label, then a rule to the right padding.
    fn divider(&mut self, top: f32, width: f32, label: String) {
        self.rule(top, width, label, color::FG_3, color::HAIRLINE);
    }

    /// The "new messages" divider: the day divider's label and rule, in the accent.
    fn new_divider(&mut self, top: f32, width: f32, label: String) {
        self.rule(top, width, label, color::ACCENT, color::ACCENT);
    }

    /// The divider of a day that was restored: its label, then the word that says so, a button.
    fn restored_day(
        &mut self,
        width: f32,
        label: String,
        buttons: &restored::Buttons,
        placed: &Placed,
        cx: &mut App,
    ) {
        let top = placed.top;
        let word = t("archive.restored.word");
        let said = format!("{label}, {word}");
        let height = divider_height(self.density);
        self.block(
            WELCOME_X,
            top,
            div()
                .id(SharedString::from(format!(
                    "restored-divider-{}",
                    placed.place.row.as_deref().unwrap_or_default()
                )))
                .a11y(Role::Splitter, said)
                .w(px((width - 2.0 * WELCOME_X).max(1.0)))
                .h(px(height)),
        );
        let ink = color::FG_3;
        let x = self.label(WELCOME_X, top, label, ink) + DIVIDER_GAP;
        let x = self.label(x, top, "\u{b7}".to_owned(), ink) + DIVIDER_GAP;
        let (word, own) = self.tracked(word, ink);
        let button = buttons.day(placed, word, own + 2.0 * DAY_BUTTON_X, cx);
        // As exact as the label, so that both stand on one line.
        self.block_exact(x - DAY_BUTTON_X, top + (height - DAY_BUTTON) / 2.0, button);
        self.after(x + own, top, width, color::HAIRLINE);
    }

    /// The line where restored history begins or ends.
    fn restored_line(
        &mut self,
        width: f32,
        buttons: &restored::Buttons,
        placed: &Placed,
        cx: &mut App,
    ) {
        let (x, top) = (CONTENT_X - RESTORED_LINE_X, placed.top);
        let (button, own) = buttons.line(placed, (width - x - WELCOME_X).max(1.0), cx);
        self.block(x, top + 4.0, button);
        let from = x + own + DIVIDER_GAP;
        self.block(
            from,
            top + restored::LINE / 2.0 - 0.5,
            div()
                .w(px((width - WELCOME_X - from).max(0.0)))
                .h(len(1.))
                .bg(color::HAIRLINE),
        );
    }

    fn rule(&mut self, top: f32, width: f32, label: String, ink: gpui::Hsla, rule: gpui::Hsla) {
        let end = self.label(WELCOME_X, top, label, ink);
        self.after(end, top, width, rule);
    }

    /// A divider's words, and how wide they are.
    fn tracked(&self, label: &str, ink: gpui::Hsla) -> (Line, f32) {
        let label = label.to_uppercase();
        let size = text::MICRO;
        let width =
            label.chars().count() as f32 * f32::from(size) * (MONO_ADVANCE + LABEL_TRACKING_WIDE);
        let lh = line_height(size, self.density.line_height());
        let line = line(label, size, lh, ink)
            .weight(font::WEIGHT_LABEL)
            .tracking(LABEL_TRACKING_WIDE);
        (line, width)
    }

    /// Words of the divider at `top`; answers where they end.
    fn label(&mut self, x: f32, top: f32, label: String, ink: gpui::Hsla) -> f32 {
        let (line, width) = self.tracked(&label, ink);
        self.line(line, x, top + DIVIDER_PAD);
        x + width
    }

    /// The rule after a divider's words, which end at `end`.
    fn after(&mut self, end: f32, top: f32, width: f32, rule: gpui::Hsla) {
        let rule_x = end + DIVIDER_GAP;
        self.block(
            rule_x,
            top + divider_height(self.density) / 2.0 - 0.5,
            div()
                .w(px((width - WELCOME_X - rule_x).max(0.0)))
                .h(len(1.))
                .bg(rule),
        );
    }
}

/// The head's text after the name (meta size, `--fg-3`; `--fg-2` on a mention row's tint).
fn head_marks(item: &TimelineItem) -> Vec<String> {
    let mut marks = Vec::new();
    if item.edited {
        marks.push(t("shell.message.edited").to_owned());
    }
    if item.pinned {
        marks.push(t("shell.message.pinned").to_owned());
    }
    match item.state {
        TimelineItemState::Pending => marks.push(t("shell.message.pending").to_owned()),
        TimelineItemState::Failed => marks.push(t("shell.message.failed").to_owned()),
        _ => {}
    }
    marks
}

/// Part C wave 4 (Task 29): the caption of a row another member shared, "Shared by <name>", else nothing. The sharer is
/// named as an author is ([`named_user`]); one the book does not hold (they left) is [`gone_name`], never an id.
pub(crate) fn shared_mark(
    state: &AppState,
    members: &[Member],
    item: &TimelineItem,
) -> Option<String> {
    let name = shared_name(state, members, item)?;
    Some(tf("history.sharedBy", &[("name", &name)]))
}

/// What the history gap marker says: the messages were not shared, or their sender could not be checked yet.
fn gap_sentence(item: &TimelineItem) -> &'static str {
    if item.is_unchecked_history() {
        t("history.unchecked")
    } else {
        t("history.gap")
    }
}

/// The name in [`shared_mark`].
pub(crate) fn shared_name(
    state: &AppState,
    members: &[Member],
    item: &TimelineItem,
) -> Option<String> {
    let name =
        |by| named_user(state, members, by).unwrap_or_else(|| gone_name(state, by).to_owned());
    let name = || item.shared_by().map(name);
    is_shared(item).then(|| name().unwrap_or_else(|| t("admin.member.former").to_owned()))
}

/// Whether `item` is a row another member shared: any provenance-2 row but the gap marker. A row whose store recorded no
/// sharer is still shared (it reads "a former member").
fn is_shared(item: &TimelineItem) -> bool {
    matches!(
        item.provenance,
        dilla_client::state::Provenance::Shared { .. }
    ) && !item.is_history_gap()
}

/// Whether the log draws `item` as one short line and nothing else: a blocked person's collapsed message
/// ([`is_collapsed`]) or the history gap marker.
pub(crate) fn is_one_line(
    state: &AppState,
    item: &TimelineItem,
    revealed: &std::collections::HashSet<String>,
) -> bool {
    item.is_history_gap() || is_collapsed(state, item, revealed)
}

/// The outcome codes of an import that is parked and tried again later (receive.rs `Outcome::is_final`): not a failure.
const IMPORT_WAITING: [&str; 4] = [
    "NOT_CLAIMANT",
    "REQUEST_UNREAD",
    "DOWNLOAD_FAILED",
    "FINGERPRINTS_FAILED",
];

/// The log's non-blocking line while history a member shared is on its way ("Getting earlier messages…"): while the
/// import runs, and while it waits for a later try (`NOT_CLAIMANT`, `REQUEST_UNREAD` and the retried codes are not final,
/// so they never read as a failure); nothing once it is done or has ended for good.
pub(crate) fn import_line(state: &AppState, channel: ChannelId) -> Option<&'static str> {
    use dilla_client::state::messages::SharedImport;
    match state.shared_imports.get(&channel)? {
        SharedImport::Importing { .. } => Some(t("history.loading")),
        SharedImport::Failed(code) if IMPORT_WAITING.contains(code) => Some(t("history.loading")),
        SharedImport::Failed(_) | SharedImport::Done { .. } => None,
    }
}

/// What a row paints, in the row's own coordinates (its box's top is 0, and sits on a whole pixel).
struct RowCx<'a> {
    state: &'a AppState,
    members: &'a [Member],
    /// The timeline's community: its pinned Bot user is the only author of a webhook post.
    community: CommunityId,
    clock: Clock,
    /// Whether a client is running: only then can a poll's card verify (`poll_body`).
    live: bool,
    width: f32,
    /// Every row's key in the log's order: the arrow keys step through it (Conversation.tsx `rowKey`).
    order: std::rc::Rc<Vec<String>>,
    /// The active row's key: the log's one tab stop.
    active: Option<String>,
    /// The window's density.
    density: Density,
    /// The clock the rows' entrances run on (Task 36c).
    now: std::time::Instant,
    /// The log's channel: a press selects in it.
    channel: ChannelId,
    /// The rows that hold text to select, in the log's order (collapsed rows, the gap and the editor left out, D1).
    selectable: std::rc::Rc<Vec<String>>,
    /// The log's selection as this frame draws it, and the fill it is drawn in (`Theme::selection`, Ruling R10).
    selection: Option<LogSelection>,
    fill: gpui::Hsla,
    /// A mention after this `seq` is unread and tinted ([`mention_unread`]).
    tint_after: Option<u64>,
}

/// The part of row `key` the log's selection fills, in `fill`: `None` with no selection, an empty one, another pane's, or
/// a row outside it. The row's char count is not needed: past its last run a range fills nothing
/// ([`selection::selection_rects`] keeps to the runs), so a row's "whole rest" is `usize::MAX`.
fn selected_in(
    sel: Option<&LogSelection>,
    key: &str,
    order: &[String],
    fill: gpui::Hsla,
) -> Option<(std::ops::Range<usize>, gpui::Hsla)> {
    let s = sel.filter(|s| s.pane == Pane::Log && !s.is_empty())?;
    let range = s.range_in(key, order, usize::MAX)?;
    (!range.is_empty()).then_some((range, fill))
}

/// The shaped width of meta text (a webhook's name is the admin's: wide glyphs and emoji are measured, not counted;
/// final review M5).
fn meta_width(window: &Window, text_: &str) -> f32 {
    let run = gpui::TextRun {
        len: text_.len(),
        font: gpui::font(font::MONO),
        color: color::FG_3,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window.text_system().shape_line(
        gpui::SharedString::from(text_.to_owned()),
        text::META,
        &[run],
        None,
    );
    f32::from(shaped.width)
}

/// The head's marks from `x`, 8px apart: a webhook post's "via webhook <name>" (MessageRow's `viaLabel`), then edited,
/// pinned and the send state, in the meta style.
fn draw_marks(
    placer: &mut Placer,
    cx_row: &RowCx<'_>,
    item: &TimelineItem,
    mut x: f32,
    meta_top: f32,
    meta_color: gpui::Hsla,
    window: &Window,
) {
    let meta = meta_line(cx_row.density);
    if let Some(via) = via_mark(cx_row.state, cx_row.community, item) {
        let w = meta_width(window, &via);
        placer.line(line(via, text::META, meta, meta_color), x, meta_top);
        x += w + HEAD_GAP;
    }
    // Part C wave 4: "Shared by <name>" for a row another member shared, in the head's muted meta style (`--fg-3`, the
    // same token as the time and the other marks).
    if let Some(shared) = shared_mark(cx_row.state, cx_row.members, item) {
        let w = meta_width(window, &shared);
        placer.line(line(shared, text::META, meta, meta_color), x, meta_top);
        x += w + HEAD_GAP;
    }
    let marks = head_marks(item);
    let last = marks.len().saturating_sub(1);
    for (n, mark) in marks.into_iter().enumerate() {
        // The send state is the last mark; a failed one is the danger tone after the x glyph (MessageRow.css `::before`:
        // 0.875em, 0.25em right of it, its bottom 0.125em under the baseline), so the state is never colour alone.
        let failed = n == last && item.state == TimelineItemState::Failed;
        let tone = if failed { color::DANGER } else { meta_color };
        if failed {
            let em = f32::from(text::META);
            let baseline = meta_top + chromium_baseline(Face::Mono, em, meta);
            let glyph = 0.875 * em;
            placer.block_exact(
                x,
                baseline + 0.125 * em - glyph,
                Icon::new(IconName::X).size(px(glyph)).color(tone),
            );
            x += glyph + 0.25 * em;
        }
        let w = mark.chars().count() as f32 * f32::from(text::META) * MONO_ADVANCE;
        placer.line(line(mark, text::META, meta, tone), x, meta_top);
        x += w + HEAD_GAP;
    }
}

/// Where Chromium paints a box edge laid out at `v` css px: the whole px, half up (the vendored GPUI snaps box edges the
/// same way at a whole scale factor; core/vendor/README.md, "gpui-pre 0.3.12"). The log places its rows and bodies on
/// these edges; text lines keep the CSS fraction.
fn snap_px(v: f32) -> f32 {
    (v + 0.5).floor()
}

/// One row's elements, in coordinates relative to the row box at `base` ([`snap_px`] of `top`); `top` is the row's CSS
/// top.
#[allow(clippy::too_many_arguments)]
fn draw_row(
    cx_row: &RowCx<'_>,
    shown: Shown<'_>,
    top: f32,
    base: f32,
    ui: &gpui::Entity<MessageUi>,
    ctx: &SlotCx,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let wid = window.window_handle().window_id();
    let item = shown.item;
    let d = cx_row.density;
    let local = top - base;
    // The body's box sits on a whole pixel ([`snap_px`]); its lines keep the CSS position's fraction.
    let shift = before_shift(shown.before_height);
    let frac = {
        let at = local + shift + body_offset(shown.grouped, shown.marks, d);
        at - snap_px(at)
    };
    // CodeBlock.css:2: a code card rises in over `--duration-slow` from the row's mount (the row's stagger does not delay it).
    let code_age = (!cx.reduce_motion())
        .then(|| ui.read(cx).log.of(&item.key, cx_row.now))
        .flatten()
        .map(|(elapsed, _)| elapsed);
    // The parts the row was prepared with name it below; the editor's row makes its own.
    let parts = match &shown.body {
        Plan::Text { parts, .. } => Some(parts.clone()),
        Plan::Editor(_) => None,
    };
    // The keyboard (Conversation.tsx `rowKey`, MessageRow.css): the active row is the log's one tab stop; Up and Down
    // step to the row above and below, Home and End to the first and the newest, Escape goes to the composer. A row
    // that holds the focus, or a control in it, shows its toolbar and the inset focus outline.
    let key = item.key.clone();
    let handle = ui.update(cx, |u, cx| {
        u.row_focus
            .entry(key.clone())
            .or_insert_with(|| cx.focus_handle())
            .clone()
    });
    let stop = cx_row.active.as_deref() == Some(key.as_str());
    let focused_in = handle.contains_focused(window, cx);
    if focused_in && !stop {
        // The pointer (or a jump) put the focus on another row: it becomes the active one.
        let k = key.clone();
        ui.update(cx, |u, _| u.active = Some(k));
    }
    // Live bug T11: the body's links open, copy and take Tab (while the focus is in the row); its code cards copy.
    let acts = parts
        .as_ref()
        .map(|p| links::Acts::of(ui, &item.key, p, focused_in, window, cx));
    if parts.is_none() {
        ui.update(cx, |u, _| u.links.no_body(&item.key));
    }
    let selected = selected_in(
        cx_row.selection.as_ref(),
        &item.key,
        &cx_row.selectable,
        cx_row.fill,
    );
    let lay = || {
        shown.body.laid(
            cx_row.width - CONTENT_X - ROW_RIGHT,
            frac,
            code_age,
            acts.as_ref().map(|a| (a, &*cx)),
            selected,
        )
    };
    // Automation builds name the row's selection fills (`message-fill-<key>-<n>`).
    #[cfg(feature = "automation")]
    let laid = body::with_fill_key(&item.key, lay);
    #[cfg(not(feature = "automation"))]
    let laid = lay();
    let collapsed = shown.collapsed;
    // The gap marker is drawn as the collapsed line, but nothing reveals: it is no one's message.
    let gap = item.is_history_gap();
    let height = if collapsed {
        collapsed_height()
    } else {
        row_height(
            shown.grouped,
            shown.marks,
            shown.last,
            shift,
            laid.height,
            shown.extras_height,
            d,
        )
    };
    let mut placer = Placer {
        out: Vec::new(),
        density: d,
    };
    // The reply line (11) sits where the head would, and the head, the avatar and the gutter move down (`data-reply`).
    let avatar_shift = if shown.before.is_some() {
        REPLY_AVATAR_SHIFT
    } else {
        0.0
    };
    if let Some(before) = shown.before {
        let top = local + if shown.grouped { FOLLOW_PAD } else { ROW_TOP };
        placer.block(CONTENT_X, top, before);
    }
    let meta_color = if item.mention {
        color::FG_2
    } else {
        color::FG_3
    };
    if collapsed {
        // T15: one line, "Blocked message — show", where the body would start; a press (or Enter) shows this row only.
        // The history gap marker is the same one line, in the muted token, with its own sentence.
        let sentence = if gap {
            gap_sentence(item)
        } else {
            t("block.collapsed")
        };
        placer.line(
            line(sentence, text::SM, body_line(), color::FG_3),
            CONTENT_X,
            local + ROW_TOP,
        );
    } else if !shown.grouped {
        let head = local + ROW_TOP + shift;
        let row_top = local + ROW_TOP + avatar_shift;
        let name = author(cx_row.state, cx_row.members, Some(cx_row.community), item);
        let gone = |user| {
            named_user(cx_row.state, cx_row.members, user).is_none()
                && absent_words(cx_row.state, Some(cx_row.community), user).is_some()
        };
        let zone = |secs: i64| zone_of(cx_row.clock, secs);
        let time = format::time_in(item.ts, &zone);
        // The time is right-aligned in the gutter, by its advance.
        let time_width = time.chars().count() as f32 * f32::from(text::META) * MONO_ADVANCE;
        placer.line(
            line(time, text::META, gutter_line(), color::FG_QUIET),
            GUTTER - time_width,
            row_top + GUTTER_TOP,
        );
        // MessageRow.tsx `avatarSrc`: a webhook post shows its avatar, read only from the instance (Task 28 item 15),
        // once it is in; the placeholder meanwhile and on a miss.
        let bot = is_community_bot(cx_row.members, item);
        let webhook_avatar = webhook_of(cx_row.state, cx_row.community, item)
            .and_then(|w| w.avatar_id)
            .zip(ctx.client.as_ref())
            .and_then(|(avatar, client)| {
                crate::screens::webhook_avatar::image(client, cx_row.community, &avatar, cx)
            });
        match webhook_avatar {
            // `.d-message-row__avatar-img`: the 30px msg avatar's box, `object-fit: cover`, the Bot's 6px corners.
            Some(image) => placer.block(
                GUTTER + COLUMN_GAP,
                row_top,
                gpui::StyledImage::object_fit(
                    gpui::img(image)
                        .size(px(AVATAR))
                        .rounded(dilla_desktop_ui::tokens::radius::BOT),
                    gpui::ObjectFit::Cover,
                ),
            ),
            // A Bot member's avatar is the brand square (Avatar.tsx `bot`), as the members pane draws it.
            None => placer.block(
                GUTTER + COLUMN_GAP,
                row_top,
                Avatar::new(
                    gpui::SharedString::from(format!("avatar-{}", item.key)),
                    name.clone(),
                )
                .size(AvatarSize::Msg)
                .ledge(
                    dilla_desktop_ui::ledge::LedgeKind::MessageAvatar,
                    px(AVATAR_LEDGE_ROOM),
                )
                .picture(item.sender_user.and_then(|user| {
                    crate::screens::avatars::person_picture(
                        wid,
                        user,
                        bot,
                        dilla_client::features::avatars::FetchPriority::Visible,
                        cx,
                    )
                }))
                .gone(!bot && item.sender_user.is_some_and(gone))
                .shape(if bot {
                    AvatarShape::Bot
                } else {
                    AvatarShape::Circle
                }),
            ),
        }
        let name_width = name.chars().count() as f32 * f32::from(text::SM) * MONO_ADVANCE;
        let author_label = gpui::SharedString::from(tf("mention.person.a11y", &[("name", &name)]));
        let name_color = if bot {
            color::ACCENT_2
        } else {
            name_colour_of(
                cx_row.state,
                cx_row.community,
                cx_row.members,
                item.sender_user,
            )
            .map_or(color::FG, |rgb| gpui::rgb(rgb).into())
        };
        placer.line(
            line(name, text::SM, head_line(d), name_color).weight(font::WEIGHT_DISPLAY),
            CONTENT_X,
            head,
        );
        // The author's avatar and name open their profile card (a member's: a webhook post, a person who left or a DM's
        // sender have none). The name is the head's one tab stop, in reading order before the body's links.
        if let Some(user) = item.sender_user.filter(|u| {
            webhook_of(cx_row.state, cx_row.community, item).is_none()
                && is_member(cx_row.state, cx_row.community, *u)
        }) {
            let handle = ui.update(cx, |u, cx| u.links.author_handle(&item.key, cx));
            placer.out.push(links::author_press(
                ui,
                &item.key,
                "avatar",
                user,
                None,
                (handle.clone(), None),
                (GUTTER + COLUMN_GAP, row_top, AVATAR, AVATAR),
                window,
            ));
            placer.out.push(links::author_press(
                ui,
                &item.key,
                "name",
                user,
                Some(author_label),
                (handle, Some(focused_in)),
                (CONTENT_X, head, name_width, head_line(d)),
                window,
            ));
        }
        // The head is a baseline-aligned row of the name, the tag and the marks, 8px apart.
        let baseline = head + chromium_baseline(Face::Mono, f32::from(text::SM), head_line(d));
        let mut x = CONTENT_X + name_width + HEAD_GAP;
        if bot {
            let l = look(TagKind::Bot);
            let tag_w = 8.0
                + "BOT".chars().count() as f32
                    * (f32::from(l.size) * MONO_ADVANCE + l.tracking * f32::from(l.size));
            let tag_top =
                baseline - chromium_baseline(Face::Mono, f32::from(l.size), l.line_height);
            placer.block(
                x,
                tag_top,
                Tag::new(
                    gpui::SharedString::from(format!("tag-{}", item.key)),
                    TagKind::Bot,
                ),
            );
            x += tag_w + HEAD_GAP;
        }
        let meta_top =
            baseline - chromium_baseline(Face::Mono, f32::from(text::META), meta_line(d));
        draw_marks(&mut placer, cx_row, item, x, meta_top, meta_color, window);
    } else if shown.marks {
        // A follow-up that shows a mark keeps a head line of only its marks (the name and the tag are for a screen
        // reader there): a webhook's "via", edited, pinned, the send state (final review I3, MessageRow.css).
        // Only meta spans, baseline-aligned at one size: the line's top is the head's top.
        let meta_top = local + FOLLOW_PAD + shift;
        draw_marks(
            &mut placer,
            cx_row,
            item,
            CONTENT_X,
            meta_top,
            meta_color,
            window,
        );
    }
    let body_top = local + shift + body_offset(shown.grouped, shown.marks, d);
    let content_w = cx_row.width - CONTENT_X - ROW_RIGHT;
    let body_end = body_top + laid.height;
    if !collapsed {
        let mut body_box = div()
            .absolute()
            .left(px(CONTENT_X))
            .top(px(snap_px(body_top)))
            .w(px(content_w))
            .h(px(snap_px(body_top + laid.height) - snap_px(body_top)));
        // Task 5: a text body records where it is drawn, and a left press on it starts a selection (the press goes on to
        // the row, which still takes the focus). The editor's row has no text to select.
        if parts.is_some() {
            let geometry = ui.read(cx).geometry.clone();
            let (key, print) = (item.key.clone(), ui::RowMemo::body_print(item));
            let map = std::rc::Rc::new(laid.map);
            // The tables' scroll handles: a run in a table is hit-tested at where the table is scrolled to (Task 8).
            let scrollers = acts
                .as_ref()
                .map(links::Acts::scrollers)
                .unwrap_or_default();
            // The row box, from the body box: the body sits `snap_px(body_top)` under the row's top, at `CONTENT_X`.
            let (body_y, row_w, row_h) = (
                snap_px(body_top),
                cx_row.width,
                snap_px(top + height) - base,
            );
            body_box = body_box.child(
                gpui::canvas(
                    move |bounds, _, _| {
                        let row = gpui::Bounds {
                            origin: bounds.origin - gpui::point(px(CONTENT_X), px(body_y)),
                            size: gpui::size(px(row_w), px(row_h)),
                        };
                        geometry.borrow_mut().rows.push(RowGeom {
                            pane: Pane::Log,
                            key,
                            row,
                            body: bounds,
                            map,
                            scrollers,
                            print,
                            // The log draws its rows in its one scroll box: a point in the log is in view.
                            clip: None,
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
            let (ui, channel) = (ui.clone(), cx_row.channel);
            body_box = body_box.on_mouse_down(gpui::MouseButton::Left, move |event, window, cx| {
                selection::press(&ui, Pane::Log, channel, event, window, cx);
            });
        }
        placer.out.push(
            body_box
                .child(div().relative().size_full().children(laid.elements))
                .into_any_element(),
        );
    }
    // The other areas' parts sit under the attachments slot (the web's grid: body, attachments, reactions, thread), so
    // no guest needs to know whether its row is the log's last (Task 10's coupling).
    if let Some(extras) = shown.extras {
        placer.block(CONTENT_X, body_end + attachments_slot(shown.last), extras);
    }
    // The row's box: the hover fill and bar, the mention tint, the flash; the toolbar over its top edge.
    let group = shown.group.clone();
    let flash = ui.update(cx, |u, cx| u.flash_of(&item.key, cx));
    // MessageRow.tsx's `<article>`: one node per message, named by its author, time and text. Its id is the message's
    // key, so a row keeps its node while earlier messages load above it.
    let spoken = if gap {
        gap_sentence(item).to_owned()
    } else if collapsed {
        t("block.collapsed").to_owned()
    } else {
        spoken_item_of(
            cx_row.state,
            cx_row.members,
            cx_row.community,
            item,
            cx_row.clock,
            cx_row.live,
            parts.as_deref().map(Vec::as_slice),
            log_revealed(&item.key, cx),
        )
    };
    // A readable text row has a context menu (not a collapsed row, the gap marker or the inline editor's row).
    let text_row = !collapsed && parts.is_some();
    let keys = {
        let (order, ui, own) = (cx_row.order.clone(), ui.clone(), handle.clone());
        move |event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut App| {
            let k = &event.keystroke;
            let m = &k.modifiers;
            if text_row && opens_context_menu(k) && !(m.alt || m.control || m.platform) {
                cx.stop_propagation();
                let at = ui
                    .read(cx)
                    .geometry
                    .borrow()
                    .row(Pane::Log, &key)
                    .map_or_else(|| window.mouse_position(), |g| keyboard_menu_at(g.row));
                row_menu::open(&ui, Pane::Log, &key, at, true, cx);
                return;
            }
            if m.alt || m.control || m.platform || m.shift || m.function {
                return;
            }
            if k.key == "escape" {
                cx.stop_propagation();
                // R44: a menu or the inline editor took its Escape on the way here (they sit deeper in the path); a
                // held selection goes next, and only then the composer (D7).
                if selection::clear_in(&ui, Pane::Log, cx) {
                    return;
                }
                if own.is_focused(window) {
                    window.dispatch_action(Box::new(FocusComposer), cx);
                } else {
                    own.focus(window, cx);
                }
                return;
            }
            if !own.is_focused(window) {
                return;
            }
            if collapsed && !gap && matches!(k.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                show_blocked(&ui, &key, cx);
                return;
            }
            let Some(from) = order.iter().position(|o| *o == key) else {
                return;
            };
            let Some(to) = arrow_target(k.key.as_str(), from, order.len()) else {
                return;
            };
            cx.stop_propagation();
            let next = order[to].clone();
            let h = ui.update(cx, |u, cx| {
                u.active = Some(next.clone());
                u.reveal = Some(next.clone());
                cx.notify();
                u.row_focus
                    .entry(next.clone())
                    .or_insert_with(|| cx.focus_handle())
                    .clone()
            });
            window.focus(&h, cx);
        }
    };
    let mut row = div()
        .id(gpui::SharedString::from(format!("message-{}", item.key)))
        .a11y(
            if collapsed && !gap {
                Role::Button
            } else {
                Role::Article
            },
            spoken,
        )
        .track_focus(&handle.clone().tab_stop(stop))
        .on_key_down(keys)
        .absolute()
        .left(len(0.))
        .top(px(base))
        .w(px(cx_row.width))
        .h(px(snap_px(top + height) - base))
        .group(group.clone());
    // MessageRow.css:8: `d-up` over `--duration-enter` on `--ease-out`, delayed by the first paint's stagger.
    if !cx.reduce_motion()
        && let Some((elapsed, delay)) = ui.read(cx).log.of(&item.key, cx_row.now)
        && elapsed < delay + token::ENTER
    {
        let (opacity, offset) =
            motion::rise_after_at(elapsed, delay, token::ENTER, token::EASE_OUT);
        row = row.top(px(base + offset)).opacity(opacity);
    }
    // MessageRow.css `:focus-visible`: a press on the row focuses it but draws no ring.
    let ring = shows_ring(focused_in, ui.read(cx).log_keyboard_focus);
    ui.update(cx, |u, _| {
        if ring {
            u.ringed = Some(item.key.clone());
        } else if u.ringed.as_deref() == Some(item.key.as_str()) {
            u.ringed = None;
        }
    });
    if ring {
        row = row.shadow(inset_ring());
    }
    if collapsed && !gap {
        let (ui, key) = (ui.clone(), item.key.clone());
        row = row
            .cursor_pointer()
            .on_click(move |_, _, cx| show_blocked(&ui, &key, cx));
    }
    // MessageRow.css `data-replying` (after `data-mention` in the cascade): the row the composer's reply bar aims at.
    let replying = is_replying(
        item.msg_id,
        crate::screens::threads::replying_of(ctx, cx)
            .filter(|r| Some(r.channel) == ctx.channel)
            .map(|r| r.msg_id),
    );
    // The row's fill: the jump's flash first, which beats the row's own fill and `:hover` as a CSS animation does.
    row = match row_fill(
        flash.is_some(),
        replying,
        mention_unread(item, cx_row.tint_after),
        focused_in,
    ) {
        RowFill::Flash => dilla_desktop_ui::motion::flash(
            row,
            ElementId::NamedInteger(
                format!("row-flash-{}", item.key).into(),
                flash.unwrap_or_default(),
            ),
            cx,
        ),
        RowFill::Replying => row.bg(color::ACCENT_FAINT),
        RowFill::Mention => row.bg(color::WARN_SOFT),
        RowFill::Focused => row.bg(color::BG_3),
        RowFill::Hover => row.hover(|s| s.bg(color::BG_3)),
    };
    // An animated emoji in the row plays while the row is hovered.
    row = row.on_hover(emoji_images::track_row(item.key.clone()));
    let bar = row_bar(replying, item.mention);
    row = match bar {
        Some(c) => row.child(
            div()
                .absolute()
                .left(len(0.))
                .top(len(0.))
                .w(len(2.))
                .h_full()
                .bg(c),
        ),
        None => row.child(
            div()
                .absolute()
                .left(len(0.))
                .top(len(0.))
                .w(len(2.))
                .h_full()
                .bg(color::ACCENT)
                .invisible()
                .group_hover(group.clone(), |s| s.visible()),
        ),
    };
    row = row.child(crate::screens::messages::probe(
        crate::screens::messages::id_of("message-row", shown.index),
    ));
    // MessageRow.tsx's keyboard map: the toolbar comes right after the row itself (before the body, the attachments and
    // the reactions), so Tab from a focused row reaches its actions first.
    if !collapsed
        && let Some(bar) =
            toolbar::toolbar(item, shown.index, &group, focused_in, ctx, ui, window, cx)
    {
        row = row.child(bar);
    }
    // A link's menu (right-click, or the context-menu key on it) floats from its row.
    if let Some(menu) = links::menu(ui, &item.key, cx) {
        row = row.child(menu);
    }
    if text_row {
        // Right-click on the row (a link's own handler stops it first): the pointer's menu. It keeps the selection (D7)
        // and gives the row the focus, so Copy reaches the log.
        let (ui_menu, key_menu, focus) = (ui.clone(), item.key.clone(), handle.clone());
        row = row.on_mouse_down(gpui::MouseButton::Right, move |e, window, cx| {
            window.focus(&focus, cx);
            cx.stop_propagation();
            row_menu::open(&ui_menu, Pane::Log, &key_menu, e.position, false, cx);
        });
        let open_here = ui
            .read(cx)
            .row_menu
            .as_ref()
            .is_some_and(|m| m.pane == Pane::Log && m.row == item.key);
        if open_here
            && let Some(menu) = row_menu::menu(
                ui,
                Pane::Log,
                &item.key,
                log_entries(item, ctx),
                Some(&handle),
                cx,
            )
        {
            row = row.child(menu);
        }
    }
    row.children(placer.out).into_any_element()
}

/// A mention's tint lasts while it is unread: after `tint_after`, the read marker the view opened with or else the
/// newest `seq` loaded when it opened ([`opened_at`]). Neither means read.
fn mention_unread(item: &TimelineItem, tint_after: Option<u64>) -> bool {
    item.mention && tint_after.is_some_and(|m| item.seq.is_some_and(|s| s > m))
}

/// The channel and newest `seq` this view opened: kept while it stays on the channel, taken on the first draw with the
/// rows loaded (`newest`: `None` while they are not), and gone when the view is on another channel.
fn opened_at(
    prev: Option<(ChannelId, u64)>,
    channel: ChannelId,
    newest: Option<u64>,
) -> Option<(ChannelId, u64)> {
    prev.filter(|(c, _)| *c == channel)
        .or(newest.map(|n| (channel, n)))
}

/// The row's bar: the reply's accent first, then the mention's, read or not.
fn row_bar(replying: bool, mention: bool) -> Option<gpui::Hsla> {
    if replying {
        Some(color::ACCENT)
    } else if mention {
        Some(color::MENTION)
    } else {
        None
    }
}

/// What fills a message row's box (MessageRow.css, in the cascade's order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowFill {
    /// The jump's flash: its own layer is the background, and the row has no hover style, because a CSS animation beats
    /// `:hover` and the row's own background.
    Flash,
    Replying,
    Mention,
    Focused,
    /// Nothing until the pointer is over the row.
    Hover,
}

fn row_fill(flash: bool, replying: bool, mention_unread: bool, focused: bool) -> RowFill {
    if flash {
        RowFill::Flash
    } else if replying {
        RowFill::Replying
    } else if mention_unread {
        RowFill::Mention
    } else if focused {
        RowFill::Focused
    } else {
        RowFill::Hover
    }
}

/// MessageItem.tsx `nameColorOf`: the author's name colour (README §5.5), the first of their roles that has one
/// (0xRRGGBB), `None` for none: the text colour then. A Bot's name is the accent's second tone instead.
fn name_colour_of(
    state: &AppState,
    community: CommunityId,
    members: &[Member],
    user: Option<UserId>,
) -> Option<u32> {
    let member = members.iter().find(|m| Some(m.user_id) == user)?;
    let roles = state.roles.roles.get(&community)?;
    member.role_ids.iter().find_map(|id| {
        roles
            .iter()
            .find(|r| &r.id == id)
            .map(|r| r.color)
            .filter(|c| *c != 0)
    })
}

/// Whether the row of message `msg` is the one the reply bar aims at (`target`).
fn is_replying(
    msg: Option<dilla_client::state::MessageId>,
    target: Option<dilla_client::state::MessageId>,
) -> bool {
    msg.is_some() && msg == target
}

/// Where Up, Down, Home and End move from row `from` of `count` (Conversation.tsx `rowKey`: the arrows stop at the
/// ends), `None` for any other key.
pub fn arrow_target(key: &str, from: usize, count: usize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    match key {
        "up" => Some(from.saturating_sub(1)),
        "down" => Some((from + 1).min(count - 1)),
        "home" => Some(0),
        "end" => Some(count - 1),
        _ => None,
    }
}

/// MessageRow.css `:focus-visible`: the ring shows for focus in the row that the keyboard put there.
pub(crate) fn shows_ring(focused_in: bool, keyboard_focus: bool) -> bool {
    focused_in && keyboard_focus
}

/// MessageRow.css `:focus-visible { outline-offset: -2px }`: the focus ring drawn inside the row.
pub(crate) fn inset_ring() -> Vec<gpui::BoxShadow> {
    let mut ring = dilla_desktop_ui::metrics::focus_ring();
    for s in &mut ring {
        s.inset = true;
    }
    ring
}

/// The log of `channel`, `width` wide, kept at its end through `scroll` while `pinned`. Each row's
/// [`slots::message_extras`] sits under its body. `on_earlier` is the "load earlier" button's press.
#[allow(clippy::too_many_arguments)]
pub fn render(
    state: &Arc<AppState>,
    channel: &Channel,
    clock: Clock,
    width: f32,
    scroll: &ScrollHandle,
    pinned: bool,
    on_wheel: OnWheel,
    on_earlier: OnEarlier,
    ctx: &SlotCx,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    #[cfg(feature = "test-hooks")]
    super::redraws::drew(
        window.window_handle().window_id(),
        super::redraws::Panel::Timeline,
        cx,
    );
    let ui = ui::ui(window, cx);
    let density = Density::of(window, cx);
    ui.update(cx, |u, _| u.ctx = Some(ctx.clone()));
    if ui.read(cx).follows_the_log() {
        // Not in this frame: the dialogs of this one are drawn already.
        let ui = ui.clone();
        window.defer(cx, move |window, cx| {
            ui.update(cx, |u, cx| u.read_anew(window, cx));
        });
    }
    // Release lets go of this window's message state's client at once (review M5), not when the window next draws.
    if let Some(client) = &ctx.client {
        crate::release::hold(
            client,
            &ui,
            move |u, _| {
                // The client comes from the slot's ctx, read before it is cleared: the closure holds no Rc.
                let client = u.ctx.take().and_then(|ctx| ctx.client);
                u.editing.clear();
                if let (Some(channel), Some(client)) = (u.pins.take(), client) {
                    client.messages().close_pins(channel);
                }
                u.deleting = None;
                // Review M10: a delete in flight at release must not block the next dialog (`ask_delete` waits for it).
                u.deleting_busy = false;
                u.menu = None;
                u.selection = None;
                u.shift_from = None;
            },
            cx,
        );
    }
    #[cfg(test)]
    DRAWN_LOGS.with(|n| n.set(n.get() + 1));
    let book = author_book(state, channel);
    let members: &[Member] = &book;
    let names = ui::RowMemo::names_print(
        members,
        state.account.user_id,
        &state.account.username,
        &channel_labels(state, channel.community_id),
    )
    .wrapping_add(ui::RowMemo::emoji_print(state, channel.community_id));
    let memo = ui.read(cx).rows.clone();
    memo.begin(channel.id);
    let zone = zone_for(clock);
    let live = ctx.client.is_some();
    let items: Vec<&TimelineItem> = state.log_items(channel.id).collect();
    let body_width = width - CONTENT_X - ROW_RIGHT;
    // Task 20's private results: the rows only this device shows, after the conversation's last message. They are rows
    // of the log too (MessageLog.tsx `d-message-log__rows`), so with one shown the last message is no longer the log's
    // last child and keeps its attachments slot.
    // Task 36c: the log mounts for a channel and its read state (Conversation.tsx `logKey`). A new mount makes what lives in
    // the rows (file cards, reaction chips, poll cards and voters) enter again with them, so it is known before they draw.
    let ready = state.timelines.contains_key(&channel.id);
    // Each window's log is its own (final review I1): its keys never move another window's entrances.
    let window_id = window.window_handle().window_id();
    motion::set_scope(cx, window_id, LOG_SCOPE);
    if ui.read(cx).log.remounts((channel.id, ready)) {
        motion::remount_log(cx, window_id, LOG_SCOPE);
        ui.update(cx, |u, _| {
            // A shown blocked message stays shown until its view closes (T15).
            u.revealed.clear();
            // A menu is of one message, and the next conversation has another at its place. The large view closes its own.
            (u.menu, u.row_menu) = (None, None);
            u.file_menu.take_if(|m| !m.large);
            u.restored.clear(window);
            u.mounting = true;
        });
        // For the frame that mounts the log: [`MessageUi::keep_focus`].
        let mounted = ui.clone();
        window.defer(cx, move |_, cx| {
            mounted.update(cx, |u, _| u.mounting = false)
        });
    }
    let privates = crate::screens::commands::private_results(ctx, width, window, cx);
    // The marker the view opened with (captured before the channel was read): where the "new messages" divider sits.
    let unread = unread_in(state, channel.id);
    let newest = items.iter().filter_map(|i| i.seq).max().unwrap_or(0);
    let opened = opened_at(ui.read(cx).opened, channel.id, ready.then_some(newest));
    ui.update(cx, |u, _| u.opened = opened);
    let marker = state
        .dividers
        .get(&dilla_client::state::DividerKey {
            channel: channel.id,
            thread: None,
        })
        .copied();
    let tint_after = marker.or(opened.map(|(_, seq)| seq));
    let (marks, ends_restored) = restored_marks(&items, clock);
    let mut shown = Vec::with_capacity(items.len());
    let revealed_blocked = ui.read(cx).revealed.clone();
    for (n, item) in items.iter().enumerate() {
        let prev = n.checked_sub(1).map(|p| items[p]);
        // A blocked person's message draws one line until it is shown (T15): none of its text is parsed, laid out or
        // given extras, and nothing of it reaches a screen reader.
        if is_one_line(state, item, &revealed_blocked) {
            shown.push(Shown {
                item,
                grouped: false,
                marks: false,
                divider: starts_day(prev, item, clock).then(|| day_label(item.ts, clock)),
                new_divider: unread == UnreadAt::Row(n),
                mark: marks[n],
                last: false,
                body: Plan::Text {
                    parts: Rc::new(Vec::new()),
                    color: color::FG_3,
                    height: 0.0,
                },
                extras: None,
                extras_height: 0.0,
                before: None,
                before_height: 0.0,
                group: format!("message-row-{}", item.key),
                index: n,
                collapsed: true,
            });
            continue;
        }
        let body_color = match item.state {
            TimelineItemState::Ok => color::FG_BODY,
            TimelineItemState::Pending => color::FG_2,
            // MessageRow.css colours only a pending body; a failed one keeps `--fg-body` (its head mark is the danger).
            TimelineItemState::Failed => color::FG_BODY,
            _ => color::FG_3,
        };
        // Only an empty attachments slot is hidden in the last row; one with cards keeps its gap and margin.
        let last = n + 1 == items.len() && item.attachments.is_empty() && privates.is_empty();
        let (extras, extras_height) = slots::message_extras(item, ctx, last, window, cx);
        let (before, before_height) = slots::message_before_head(item, ctx, window, cx)
            .map_or((None, 0.0), |b| (Some(b.element), b.height));
        ui.update(cx, |u, cx| u.settle_edit(ctx, item, window, cx));
        let open = ui.read(cx).editing.get(&item.key).map(|e| e.open(cx));
        let laid = if let Some(open) = open {
            let lines = editor::lines_of(&open.input.read(cx).value(), body_width);
            let el = editor::editor(&item.key, &open, &ui, body_width, window, cx);
            Plan::Editor(Laid {
                height: editor::height(lines),
                elements: vec![el],
                map: Default::default(),
            })
        } else {
            // A plain row's parts and height come from the window's row memo: an unchanged row parses nothing.
            let emoji = emoji_images::resolver(window_id, state, channel.community_id, cx);
            let (parts, height) = row_text(
                &memo,
                names,
                state,
                members,
                channel.community_id,
                item,
                live,
                &zone,
                body_width,
                &emoji,
            );
            Plan::Text {
                parts,
                color: body_color,
                height,
            }
        };
        let grouped = grouped_in_log(state, prev, item, clock, &revealed_blocked);
        shown.push(Shown {
            item,
            grouped,
            marks: grouped && marks_head(state, channel.community_id, item),
            divider: starts_day(prev, item, clock).then(|| day_label(item.ts, clock)),
            new_divider: unread == UnreadAt::Row(n),
            mark: marks[n],
            last,
            body: laid,
            extras: Some(extras),
            extras_height,
            before,
            before_height,
            group: format!("message-row-{}", item.key),

            index: n,
            collapsed: false,
        });
    }
    memo.end(items.len());
    // The rows are built: what is drawn after them is in no log.
    motion::end_scope(cx);
    // A DM's log: its channel record is the DM's (Shell.tsx: the at-sign and the DM's name).
    let dm = state.dms.get(channel.id).is_some();
    // Conversation.tsx:396-399: the "load earlier" button in the welcome's place while the history has more.
    let head = log_head(state.timelines.get(&channel.id));
    let head_texts = head_text(&channel.name, dm);
    let (title, body_lines) = welcome_lines(&head_texts, width, density);
    let head_height = match head {
        LogHead::Earlier => EARLIER_HEIGHT + f32::from(density.group_gap()),
        LogHead::Welcome => welcome_height(title.len(), body_lines.len(), density),
        // A log not read yet is one muted line, not a welcome.
        LogHead::Loading => 0.0,
    };
    let waiting = state
        .messages
        .waiting
        .contains(&channel.id)
        .then(|| waiting_note(width));
    let waiting_height = waiting.as_ref().map_or(0.0, |n| n.height);
    // Conversation.tsx:394-395: the note under the welcome when the loaded log is empty; while the log loads, its one
    // muted line in the note's style (loading, or waiting for the connection).
    let note = match head {
        LogHead::Welcome => empty_note(
            state,
            channel.id,
            dm,
            shown.len() + privates.len(),
            state.timelines.contains_key(&channel.id),
        ),
        // The end of the log says why nothing is read.
        LogHead::Loading if waiting.is_some() => None,
        LogHead::Loading => Some(loading_key(
            state.link(),
            state.messages.unavailable.get(&channel.id),
        )),
        LogHead::Earlier => None,
    }
    .map(|key| (key, empty_note_lines(key, width)));
    let head_height = head_height + note.as_ref().map_or(0.0, |(_, (_, h))| *h);
    let shapes: Vec<RowShape> = shown.iter().map(Shown::shape).collect();
    let (_, rows_end) = row_tops(0.0, &shapes, density);
    let privates_height: f32 = privates.iter().map(|(_, h)| *h).sum();
    let end_line = if ends_restored { restored::LINE } else { 0.0 };
    let content =
        LOG_TOP + head_height + LOG_BOTTOM + rows_end + end_line + privates_height + waiting_height;
    // Chromium's scroll range is whole pixels: the content's height rounds, and at the end that rounding sits below the
    // last row. A log shorter than its viewport keeps to the viewport's bottom (`margin-top: auto`).
    let viewport = f32::from(scroll.bounds().size.height);
    let height = content.round();
    // `margin-top: auto` puts a shorter log's content at the viewport's bottom in layout units: its rows end on the
    // bottom padding exactly, not on the rounded scroll height.
    let lift = (viewport - content).max(0.0);
    // The scrolled box: the viewport exactly for a shorter log (no sub-pixel scroll range from `content`'s rounding),
    // else the rounded content (T28 parity review m1).
    let inner = if lift > 0.0 { viewport } else { height };
    let mut placer = Placer {
        out: Vec::new(),
        density,
    };
    let mut y = lift + LOG_TOP;
    if head == LogHead::Earlier {
        // The button keeps to the log's top (`align-self: center`); the rows below it take the free room
        // (`.d-message-log__rows { margin-top: auto }`).
        placer.block(
            0.0,
            LOG_TOP,
            div().w(px(width)).flex().justify_center().child(
                Button::new("log-earlier", t("shell.log.earlier"))
                    .variant(ButtonVariant::Ghost)
                    .on_click(move |_, _, cx| on_earlier(cx)),
            ),
        );
        y += head_height;
    } else {
        if head == LogHead::Welcome {
            let glyph = if dm { IconName::AtSign } else { IconName::Hash };
            y += placer.welcome(y, glyph, (title, body_lines), head_texts, width);
        }
        if let Some((key, (lines, height))) = note {
            let lh = dilla_desktop_ui::text::root_line_height(text::SM);
            let text_height = height - EMPTY_NOTE_BOTTOM;
            let inner_width = (width - 2.0 * WELCOME_X).max(1.0);
            placer.block(
                WELCOME_X,
                y,
                dilla_desktop_ui::a11y::paragraph(
                    t(key).to_owned(),
                    div().w(px(inner_width)).h(px(text_height)),
                ),
            );
            for l in lines {
                placer.line(l, WELCOME_X, y);
                y += lh;
            }
            y += EMPTY_NOTE_BOTTOM;
        }
    }
    let (tops, rows_bottom) = row_tops(y, &shapes, density);
    // The "new messages" divider's top: above its row, under the row's day divider.
    let unread_top = match unread {
        UnreadAt::Row(i) => tops.get(i).map(|top| top - divider_height(density)),
        // Above the first row: the first unread message is in rows the log does not hold yet.
        UnreadAt::Earlier => Some(0.0),
        UnreadAt::None => None,
    };
    // What the log was last drawn with, to keep the reader's place when earlier rows come in front.
    let first_key = items.first().map(|i| i.key.clone());
    let (prev_first, prev_height) = {
        let u = ui.read(cx);
        (u.prev_first.clone(), u.prev_height)
    };
    // A jump (from the pins or a reply) brings its row into view and leaves the end.
    // A pressed reply line (11) asks for its original: the log scrolls to it and flashes it, as the pins' jump does.
    // Task 28 item 11 (Conversation.tsx): a message this log has not loaded is not jumped to; the conversation says so.
    if let Some(msg) = crate::screens::threads::take_jump(window, cx) {
        match items.iter().find(|i| i.msg_id == Some(msg)) {
            Some(found) => {
                let key = found.key.clone();
                ui.update(cx, |u, cx| u.jump_to(key, cx));
            }
            None => {
                let id = channel.id;
                ui.update(cx, |u, cx| u.not_loaded(id, cx));
            }
        }
    }
    let jump = ui.update(cx, |u, _| u.jump.take());
    let jumped = jump
        .as_deref()
        .and_then(|key| shown.iter().position(|s| s.item.key == key));
    // The keyboard's row (Package 11): the log's order, its active row (the newest unless one was chosen), and a row
    // the arrows moved to brought into view with the least scroll.
    let order: std::rc::Rc<Vec<String>> =
        std::rc::Rc::new(shown.iter().map(|s| s.item.key.clone()).collect());
    // Task 5 (Decision D7): the rows that hold text to select, and the selection checked against this frame before any
    // row is drawn: another channel's goes, and a log selection whose endpoint row left the log or changed its body.
    let selectable: std::rc::Rc<Vec<String>> = std::rc::Rc::new(
        shown
            .iter()
            .filter(|s| !s.collapsed && !matches!(s.body, Plan::Editor(_)))
            .map(|s| s.item.key.clone())
            .collect(),
    );
    let (selection, drag_scrolled) = ui.update(cx, |u, _| {
        u.geometry.borrow_mut().begin_frame();
        let print_of = |key: &str| {
            items
                .iter()
                .find(|i| i.key == key)
                .map(|i| ui::RowMemo::body_print(i))
        };
        let stale = u.selection.as_ref().is_some_and(|s| {
            s.channel != channel.id
                || (s.pane == Pane::Log
                    && (s.ordered(&selectable).is_none() || s.prints_changed(print_of)))
        });
        if stale {
            u.selection = None;
        }
        (u.selection.clone(), std::mem::take(&mut u.drag_scrolled))
    });
    // A log drag's autoscroll moves the offset itself: the log does not snap back to its end under it, and once it has
    // moved, the host learns whether the log is still at its end.
    let dragging = selection
        .as_ref()
        .is_some_and(|s| s.dragging && s.pane == Pane::Log);
    let pinned = pinned && !dragging;
    if drag_scrolled {
        let follow = on_wheel.clone();
        cx.defer(move |cx| follow(false, cx));
    }
    let active = ui.update(cx, |u, _| {
        u.row_focus.retain(|k, _| order.contains(k));
        u.links.retain(&order);
        if u.row_menu
            .as_ref()
            .is_some_and(|m| m.pane == Pane::Log && !order.contains(&m.row))
        {
            u.row_menu = None;
        }
        u.file_focus.retain(|(k, _), _| order.contains(k));
        if (u.file_menu.as_ref()).is_some_and(|m| !m.stands_in(&items)) {
            u.file_menu = None;
        }
        u.active
            .clone()
            .filter(|k| order.contains(k))
            .or_else(|| order.last().cloned())
    });
    // Its rows enter once, from the frame the log first holds them, and the log asks for frames while any of it is still
    // moving. The private results are `.d-message-row`s of the log too (BotResult.tsx:60): they enter and count in the stagger.
    let now = cx.background_executor().now();
    let reduced = cx.reduce_motion();
    let enter_keys: Vec<String> = order
        .iter()
        .cloned()
        .chain((0..privates.len()).map(|n| format!("private-{n}")))
        .collect();
    let entering = ui.update(cx, |u, _| {
        u.enter_log((channel.id, ready), &enter_keys, now, reduced)
    });
    if entering.running {
        window.request_animation_frame();
    }
    // Where restored history is marked: over its row, from the row up under or over the day, and under the last row.
    let mut placed: Vec<Placed> = (shown.iter().enumerate())
        .filter(|(_, s)| s.mark != Mark::None)
        .map(|(n, s)| Placed::new(&items, n, s.mark, s.above(tops[n], density).0))
        .collect();
    if ends_restored {
        let bar = (rows_bottom, rows_bottom + end_line);
        placed.push(Placed::new(&items, items.len(), Mark::UpTo, bar));
    }
    let now_at = -f32::from(scroll.offset().y);
    let (lost, show) = ui.update(cx, |u, _| {
        let lost = u.restored.keep(&placed, window);
        let view = (now_at, now_at + viewport);
        let show = (u.restored.to_show(&placed, view)).filter(|_| viewport > 0.0);
        (lost, show.map(|p| (p.top, p.bottom, p.place.row.is_none())))
    });
    if lost && let Some(log) = ui.read(cx).log_focus.clone() {
        // The focus went with a mark. Not on to the message field: an Enter that was meant for the mark would send the draft.
        window.defer(cx, move |window, cx| log.focus(window, cx));
    }
    let reveal = ui.update(cx, |u, _| u.reveal.take());
    let row = reveal.as_deref().and_then(|key| {
        let i = shown.iter().position(|s| s.item.key == key)?;
        let bottom = tops[i] + shapes[i].height(density);
        Some((tops[i], bottom, i + 1 == shown.len()))
    });
    let revealed = row.or(show).map(|(top, bottom, last)| {
        let now = now_at;
        let max = (inner - viewport).max(0.0);
        let to = if top < now {
            Some((top - REVEAL_MARGIN).max(0.0))
        } else if bottom > now + viewport {
            Some((bottom - viewport + REVEAL_MARGIN).min(max))
        } else {
            None
        };
        (to, last)
    });
    if let Some((to, last)) = revealed {
        if let Some(to) = to {
            scroll.set_offset(gpui::point(len(0.), px(-to)));
        }
        // Away from the newest message the log leaves the end; on it, it follows the end again (as the wheel does).
        let follow = on_wheel.clone();
        cx.defer(move |cx| follow(!last, cx));
    }
    if revealed.is_some() {
        // The keyboard's row set the offset above; the end is not re-pinned under it.
    } else if let Some(at) = jumped {
        let max = (inner - viewport).max(0.0);
        let r = &shapes[at];
        let centre = ui.update(cx, |u, _| std::mem::take(&mut u.centre));
        let target = if centre {
            centred_offset(tops[at], r.height(density), viewport, inner)
        } else {
            (tops[at] - 48.0).max(0.0)
        };
        scroll.set_offset(gpui::point(len(0.), px(-target.min(max))));
        if centre {
            // The search hit's row takes the focus (its handle is made here when the row has not been drawn yet).
            let key = shown[at].item.key.clone();
            let handle = ui.update(cx, |u, cx| {
                u.row_focus
                    .entry(key)
                    .or_insert_with(|| cx.focus_handle())
                    .clone()
            });
            window.focus(&handle, cx);
        }
        // The log leaves the end. Its host (the shell) is drawing this log right now, so it hears of it once the frame is
        // done: an update of it from here would be a re-entrant update (a panic).
        let leave_end = on_wheel.clone();
        cx.defer(move |cx| leave_end(true, cx));
    } else if pinned && viewport > 0.0 {
        scroll.set_offset(gpui::point(len(0.), px(-(height - viewport).max(0.0))));
    } else if pinned {
        scroll.scroll_to_bottom();
    } else {
        // Earlier rows put in front (MessageLog.tsx:103-114): the offset moves by the added height, so the rows in view
        // stay put.
        let now = -f32::from(scroll.offset().y);
        let to = anchored_offset(
            prev_first.as_deref(),
            first_key.as_deref(),
            prev_height,
            inner,
            now,
            pinned,
        );
        if to != now {
            let max = (inner - viewport).max(0.0);
            scroll.set_offset(gpui::point(len(0.), px(-to.min(max))));
        }
    }
    ui.update(cx, |u, _| {
        u.prev_first = first_key;
        u.prev_height = inner;
    });
    let row_cx = RowCx {
        state,
        members,
        community: channel.community_id,
        clock,
        live: ctx.client.is_some(),
        width,
        order: order.clone(),
        active: active.clone(),
        density,
        now,
        channel: channel.id,
        selectable: selectable.clone(),
        selection,
        fill: gpui_component::Theme::global(cx).selection,
        tint_after,
    };
    // Only the rows near the viewport are drawn (a screen above and below it): the rest keep their height from the memo.
    let at = if jumped.is_some() || revealed.is_some() {
        -f32::from(scroll.offset().y)
    } else if pinned && viewport > 0.0 {
        (height - viewport).max(0.0)
    } else {
        -f32::from(scroll.offset().y)
    };
    let (from, to) = (at - viewport, at + 2.0 * viewport);
    // The voice channels of the "started music" cards that intersect the viewport (not the screen above and below it,
    // which is only drawn): the player is read for these while the Bot is in the room (Decision D10).
    let mut cards_on_screen = std::collections::BTreeSet::new();
    let buttons = restored::Buttons::new(&ui, (at, at + viewport.max(1.0)));
    // A mark is drawn as a row is, near the viewport; the one that has the focus or the popover always is.
    let near = |p: &Placed, cx: &App| {
        viewport <= 0.0 || (p.bottom >= from && p.top <= to) || ui.read(cx).restored.holds(&p.place)
    };
    let mut marks = placed.iter().peekable();
    for (s, top) in shown.into_iter().zip(tops) {
        let own = marks.next_if(|p| p.place.row.as_ref() == Some(&s.item.key));
        let own = own.filter(|p| near(p, cx));
        if s.mark == Mark::Day {
            if let (Some(own), Some(label)) = (own, s.divider.clone()) {
                placer.restored_day(width, label, &buttons, own, cx);
            }
        } else {
            if let Some(own) = own {
                placer.restored_line(width, &buttons, own, cx);
            }
            if let Some(label) = s.divider.clone() {
                placer.divider(s.above(top, density).1, width, label);
            }
        }
        if s.new_divider {
            placer.new_divider(
                top - divider_height(density),
                width,
                t("messages.newDivider").to_owned(),
            );
        }
        let bottom = top + s.shape().height(density);
        let editing = matches!(s.body, Plan::Editor(_));
        // The active row is always drawn: it is the log's tab stop wherever the log is scrolled.
        let keyed = active.as_deref() == Some(s.item.key.as_str());
        if viewport > 0.0 && !editing && !keyed && (bottom < from || top > to) {
            continue;
        }
        if (viewport <= 0.0 || (bottom >= at && top <= at + viewport))
            && readable(s.item)
            && let Some(marker) = announcement_in(state, channel.community_id, s.item)
        {
            cards_on_screen.insert(marker.voice_channel);
        }
        let base = snap_px(top);
        let el = draw_row(&row_cx, s, top, base, &ui, ctx, window, cx);
        placer.out.push(el);
    }
    crate::screens::bot_admin::player::card_on_screen(
        window.window_handle().window_id(),
        cards_on_screen,
        state,
        ctx.client.as_ref(),
        crate::screens::bot_admin::player::clock_ms(ctx.clock),
        cx,
    );
    if let Some(end) = marks.next().filter(|p| near(p, cx)) {
        placer.restored_line(width, &buttons, end, cx);
    }
    let mut private_top = rows_bottom + end_line;
    for (n, (el, h)) in privates.into_iter().enumerate() {
        let id: &'static str = PRIVATE_RESULT_IDS
            .get(n)
            .copied()
            .unwrap_or("private-result");
        let mut block = div()
            .absolute()
            .left(len(0.))
            .top(px(private_top.round()))
            .child(
                div()
                    .id(id)
                    .debug_selector(move || id.to_owned())
                    .w(px(width))
                    .h(px(h))
                    .child(el),
            );
        // MessageRow.css:8 through BotResult's own `d-message-row`: it rises in as a message row does.
        if !reduced
            && let Some((elapsed, delay)) = ui.read(cx).log.of(&format!("private-{n}"), now)
            && elapsed < delay + token::ENTER
        {
            let (opacity, offset) =
                motion::rise_after_at(elapsed, delay, token::ENTER, token::EASE_OUT);
            block = block.top(px(private_top.round() + offset)).opacity(opacity);
        }
        placer.out.push(block.into_any_element());
        private_top += h;
    }
    if let Some(note) = waiting {
        placer.out.push(draw_waiting(note, private_top, width));
    }
    if let Some(own) = (placed.iter()).find(|p| ui.read(cx).restored.is_open(&p.place)) {
        // Over all that the log draws.
        placer.out.push(buttons.note(own, width, cx));
    }
    let pager = scroll.clone();
    let focus = ui.update(cx, |u, cx| {
        if u.log_focus.is_none() {
            let made = cx.focus_handle();
            u.latch_on_focus_in(&made, |u| &mut u.log_keyboard_focus, window, cx);
            u.keep_focus(window, cx);
            u.log_focus = Some(made);
        }
        u.log_focus.clone().expect("made above")
    });
    let to_focus = focus.clone();
    // MessageLog.tsx: `role="log"` named "messages in #general" (a DM's by its name). A new message from someone else
    // in the open log is read out through the window's announcer (`announce_new`), as the web's `aria-live`.
    let target = if state.dms.get(channel.id).is_some() {
        channel.name.clone()
    } else {
        format!("#{}", channel.name)
    };
    let unavailable = state.messages.unavailable.contains_key(&channel.id) || waiting_height > 0.0;
    let earlier = ui.read(cx).loading_earlier == Some(channel.id);
    let busy = log_busy(head, unavailable, earlier);
    let log = div().id("message-log").a11y(
        Role::Log,
        t("shell.log.label").replace("#{channel}", &target),
    );
    let log = if busy {
        log.node_props(|n| n.set_busy())
    } else {
        log
    };
    let to_top = (scroll.clone(), on_wheel.clone(), focus.clone(), ui.clone());
    // "Jump to first unread" shows while the divider is above the viewport, in the log's top edge.
    let pill = (viewport > 0.0 && unread_top.is_some_and(|top| top < at)).then(|| {
        let ui = ui.clone();
        div()
            .absolute()
            .top(px(PILL_TOP))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(crate::tracked_box(
                "jump-unread",
                Button::new("jump-unread", t("messages.jumpUnread"))
                    .variant(ButtonVariant::Accent)
                    .on_click(move |_, window, cx| {
                        let id = window.window_handle().window_id();
                        ui.update(cx, |u, cx| u.jump_to_first_unread(id, cx))
                    }),
            ))
    });
    let jump_unread = (focus.clone(), ui.clone());
    let copier: Copier = (ui.clone(), state.clone(), channel.clone(), clock, live);
    let escaper = ui.clone();
    let log = super::messages::ui::latch_modality(log, &ui, |u| &mut u.log_keyboard_focus)
        // Decision D7 (R14): a window-level capture clears the selection on any left press (`press_clearer`, below).
        // R44: Escape clears a selection in the bubble path, after a menu or the inline editor took theirs. A row's own
        // key handler does it before its Escape to the composer; this one covers the log itself holding the focus.
        .on_key_down(move |event, _, cx| {
            selection::escape_clears(&escaper, Pane::Log, event, cx);
        })
        .key_context("MessageLog")
        .track_focus(&focus)
        .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
            // A focusable control inside (a reaction chip, a button) took the focus on this press already (GPUI marks
            // that with prevent_default): it keeps it. A press on the log's own surface focuses the log.
            if !window.default_prevented() {
                window.focus(&to_focus, cx);
            }
        })
        .size_full()
        .bg(color::BG)
        .overflow_y_scroll()
        .track_scroll(scroll)
        .on_scroll(move |event, _window, cx| {
            on_wheel(event.delta.pixel_delta(len(20.)).y > len(0.), cx);
        })
        // The log itself focused (a press on its surface): Up and Down go to its active row, as the web's log does.
        .on_key_down({
            let (ui, active) = (ui.clone(), active.clone());
            let log = focus.clone();
            move |event, window, cx| {
                let k = &event.keystroke;
                if !log.is_focused(window)
                    || k.modifiers.modified()
                    || !matches!(k.key.as_str(), "up" | "down")
                {
                    return;
                }
                let Some(key) = active.clone() else {
                    return;
                };
                cx.stop_propagation();
                let h = ui.update(cx, |u, cx| {
                    u.reveal = Some(key.clone());
                    cx.notify();
                    u.row_focus
                        .entry(key)
                        .or_insert_with(|| cx.focus_handle())
                        .clone()
                });
                window.focus(&h, cx);
            }
        })
        .on_action(move |_: &PageUp, _, _| page(&pager, -1.0))
        // Ctrl/Cmd+C with a selection in this log copies it (Decision D9); without one the chord goes on. The macOS Edit
        // menu's Copy (`input::Copy`) does the same (R35), and the row menu's Copy dispatches `CopySelection`.
        .on_action({
            let copier = copier.clone();
            move |_: &CopySelection, window, cx| {
                if !copy_log_selection(&copier, window, cx) {
                    cx.propagate();
                }
            }
        })
        .on_action(move |_: &gpui_component::input::Copy, window, cx| {
            if !copy_log_selection(&copier, window, cx) {
                cx.propagate();
            }
        })
        // Shift+PageUp: the first unread message, from the log or a row of it (not from a field inside the log).
        .on_action(move |_: &JumpUnread, window, cx| {
            let (log, ui) = &jump_unread;
            let ours = log.is_focused(window)
                || ui.read(cx).row_focus.values().any(|h| h.is_focused(window));
            if !ours {
                cx.propagate();
                return;
            }
            let id = window.window_handle().window_id();
            ui.update(cx, |u, cx| u.jump_to_first_unread(id, cx));
        })
        .on_action({
            let pager = scroll.clone();
            move |_: &PageDown, _, _| page(&pager, 1.0)
        })
        // Ctrl+Home scrolls the log to its top, as the browser scrolls the web's focused log (Ruling R16), where "load
        // earlier" sits; the log leaves the end. Only the log or a row holding the focus takes it: in a field inside the
        // log (the inline editor) it is the field's, as a textarea keeps it on the web.
        .on_action(move |_: &LogTop, window, cx| {
            let (scroll, leave_end, log, ui) = &to_top;
            let ours = log.is_focused(window)
                || ui.read(cx).row_focus.values().any(|h| h.is_focused(window));
            if !ours {
                cx.propagate();
                return;
            }
            scroll.set_offset(gpui::point(len(0.), len(0.)));
            leave_end(true, cx);
        })
        .child({
            let content = div().relative().w_full().h(px(inner)).children(placer.out);
            // MessageLog.css:3-4: a channel switch fades the log in while it rises 6px.
            match entering.log {
                Some((opacity, offset)) => content.top(px(offset)).opacity(opacity),
                None => content,
            }
        });
    // Part C wave 4: while history a member shared is on its way, a small non-blocking line over the log's foot, read out
    // politely as it appears (as the archive's "Restoring your history"); the log keeps working under it.
    let importing = import_line(state, channel.id).map(|said| {
        div()
            .absolute()
            .bottom(px(PILL_TOP))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .id("history-importing")
                    .a11y(Role::Status, said)
                    .live(dilla_desktop_ui::a11y::Live::Polite)
                    .px_3()
                    .py_1()
                    .rounded(radius::PILL)
                    .bg(color::SURFACE_2)
                    .child(line(
                        said,
                        text::XS,
                        dilla_desktop_ui::text::root_line_height(text::XS),
                        color::FG_2,
                    )),
            )
    });
    // Task 5: the log's visible box and scroll, recorded for the drag (its autoscroll and its clamp), and the drag's
    // window-level listeners.
    let pane_geom = {
        let (geometry, scroll) = (ui.read(cx).geometry.clone(), scroll.clone());
        gpui::canvas(
            move |bounds, _, _| {
                geometry.borrow_mut().panes.push(PaneGeom {
                    pane: Pane::Log,
                    bounds,
                    scroll,
                    order: selectable,
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    };
    div()
        .relative()
        .size_full()
        .child(log)
        .child(pane_geom)
        .children(pill)
        .children(importing)
        .child(selection::drag_tracker(&ui))
        .child(selection::press_clearer(&ui))
}

gpui::actions!(
    message_log,
    [
        PageUp,
        PageDown,
        LogTop,
        JumpUnread,
        FocusComposer,
        CopySelection
    ]
);

/// What the log's copy needs: the window's message state, the open channel, the clock and whether a client runs.
type Copier = (gpui::Entity<MessageUi>, Arc<AppState>, Channel, Clock, bool);

/// Copies a non-empty selection of this log's channel as [`selection_text`] makes it and announces "Copied"
/// ([`selection::copy_and_announce`]). `false` when there is nothing to copy (the key goes on).
fn copy_log_selection(copier: &Copier, window: &mut Window, cx: &mut App) -> bool {
    let (ui, state, channel, clock, live) = copier;
    let text = {
        let u = ui.read(cx);
        let g = u.geometry.borrow();
        u.selection
            .as_ref()
            .filter(|s| s.pane == Pane::Log && s.channel == channel.id)
            .and_then(|s| {
                let order = g.pane(Pane::Log)?.order.clone();
                let book = author_book(state, channel);
                let items: Vec<&TimelineItem> = state.log_items(channel.id).collect();
                selection_text(
                    s,
                    &order,
                    state,
                    &book,
                    channel.community_id,
                    &items,
                    *clock,
                    *live,
                    &|key| log_revealed(key, cx),
                )
            })
    };
    match text {
        Some(text) => {
            selection::copy_and_announce(text, window, cx);
            true
        }
        None => false,
    }
}

/// `item`'s whole body as the log shows it (names for mentions, markdown as shown; [`body::copy_text`]): what Copy text
/// copies. `None` when the channel is not known or the copy is empty.
pub(crate) fn item_copy_text(
    ctx: &SlotCx,
    item: &TimelineItem,
    revealed: Rc<std::collections::HashSet<u16>>,
) -> Option<String> {
    let channel = ctx.state.channel(ctx.channel?)?;
    let book = author_book(&ctx.state, channel);
    let zone = zone_for(ctx.clock);
    let parts = body_parts(
        &ctx.state,
        &book,
        channel.community_id,
        item,
        ctx.client.is_some(),
        &zone,
    );
    Some(body::copy_text_revealed(&parts, revealed)).filter(|t| !t.is_empty())
}

/// The log's row menu entries for `item`: every [`slots::message_actions`] entry, in order (Copy text first).
fn log_entries(item: &TimelineItem, ctx: &SlotCx) -> Vec<row_menu::Entry> {
    slots::message_actions(item, ctx)
        .into_iter()
        .map(|a| {
            let (run, ctx) = (a.run.clone(), ctx.clone());
            row_menu::Entry {
                item: actions::menu_item(&a.id, a.label),
                run: std::rc::Rc::new(move |window, cx| run(&ctx, window, cx)),
            }
        })
        .collect()
}

/// The selection's text (Decision D1) from the model: every row in the span, drawn or not. `order` is the pane's
/// selectable rows ([`selection::PaneGeom::order`]); each row's author, time, day and copy text are made from `items` as
/// the log draws them, then [`selection::selection_copy`] cuts and joins them. `revealed` answers a row's revealed
/// spoilers: a hidden one copies as `||spoiler||` (Jonas, 2026-12-17).
#[allow(clippy::too_many_arguments)]
pub(crate) fn selection_text(
    sel: &LogSelection,
    order: &[String],
    state: &AppState,
    members: &[Member],
    community: CommunityId,
    items: &[&TimelineItem],
    clock: Clock,
    live: bool,
    revealed: &dyn Fn(&str) -> Rc<std::collections::HashSet<u16>>,
) -> Option<String> {
    let zone = zone_for(clock);
    let at = |secs: i64| zone_of(clock, secs);
    selection::selection_copy(sel, order, |key| {
        let item = items.iter().find(|i| i.key == key)?;
        let parts = body_parts(state, members, community, item, live, &zone);
        Some(selection::RowSource {
            author: author(state, members, Some(community), item),
            when: format::time_in(item.ts, &at),
            day: day_label(item.ts, clock),
            text: body::copy_text_revealed(&parts, revealed(key)),
        })
    })
}

/// The spoilers of the log's row `key` the reader has revealed (what its draw shows).
pub(crate) fn log_revealed(key: &str, cx: &App) -> Rc<std::collections::HashSet<u16>> {
    cx.try_global::<crate::screens::messages::spoilers::Revealed>()
        .map(|r| r.of(key))
        .unwrap_or_default()
}

/// PageUp and PageDown scroll the log by a viewport less a few lines.
fn page(scroll: &ScrollHandle, direction: f32) {
    let view = f32::from(scroll.bounds().size.height);
    let step = (view - 3.0 * body_line()).max(view / 2.0) * direction;
    let max = f32::from(scroll.max_offset().y);
    let now = -f32::from(scroll.offset().y);
    let next = (now + step).clamp(0.0, max);
    scroll.set_offset(gpui::point(len(0.), px(-next)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::state::messages::{REMOVAL_UNVERIFIED, REMOVED_BY_MODERATOR};
    use dilla_client::state::{DeviceId, TimelineItemState, UserId};

    /// The focus ring shows only for focus in the row that the keyboard put there (`:focus-visible`).
    #[test]
    fn the_ring_needs_keyboard_focus() {
        assert!(shows_ring(true, true));
        assert!(!shows_ring(true, false));
        assert!(!shows_ring(false, true));
    }

    /// A jump's flash beats everything else on the row, a pointer over the row included (a CSS animation beats `:hover`):
    /// only a row with nothing else to show gets a hover style, and a flashing row never does.
    #[test]
    fn the_flash_beats_the_hover_and_every_other_fill() {
        for replying in [false, true] {
            for mention in [false, true] {
                for focused in [false, true] {
                    assert_eq!(row_fill(true, replying, mention, focused), RowFill::Flash);
                }
            }
        }
        assert_eq!(row_fill(false, false, false, false), RowFill::Hover);
        assert_eq!(row_fill(false, true, true, true), RowFill::Replying);
        assert_eq!(row_fill(false, false, true, true), RowFill::Mention);
        assert_eq!(row_fill(false, false, false, true), RowFill::Focused);
    }

    /// A mention keeps its bar but is tinted only while unread: after the marker, or the newest row at opening.
    #[test]
    fn a_mention_is_tinted_only_while_unread() {
        let mut m = item(2, 12);
        m.mention = true;
        let fill =
            |item: &TimelineItem, after| row_fill(false, false, mention_unread(item, after), false);
        assert_eq!(fill(&m, Some(10)), RowFill::Mention);
        m.seq = Some(9);
        assert_eq!(fill(&m, Some(10)), RowFill::Hover);
        // The marker's own row counts as read.
        m.seq = Some(10);
        assert_eq!(fill(&m, Some(10)), RowFill::Hover);
        m.seq = Some(12);
        assert_eq!(fill(&m, None), RowFill::Hover);
    }

    /// A caught-up channel has no marker: the newest row at opening is the threshold, kept while the view stays and
    /// replaced after a visit elsewhere.
    #[test]
    fn a_mention_arriving_in_a_caught_up_channel_is_tinted_until_the_view_leaves() {
        let (a, b) = (ChannelId([1; 16]), ChannelId([2; 16]));
        let mut m = item(2, 6);
        m.mention = true;
        // The rows are not loaded yet: nothing is taken.
        assert_eq!(opened_at(None, a, None), None);
        let opened = opened_at(None, a, Some(5));
        assert_eq!(opened, Some((a, 5)));
        // A later draw keeps it, whatever is newest now.
        assert_eq!(opened_at(opened, a, Some(6)), opened);
        assert!(mention_unread(&m, opened.map(|(_, s)| s)));
        m.seq = Some(5);
        assert!(!mention_unread(&m, opened.map(|(_, s)| s)));
        // Another channel drops it (not yet loaded), and coming back takes the newest, 6.
        assert_eq!(opened_at(opened, b, None), None);
        let back = opened_at(None, a, Some(6));
        m.seq = Some(6);
        assert!(!mention_unread(&m, back.map(|(_, s)| s)));
        // The marker wins over the opening threshold.
        assert_eq!(Some(3).or(back.map(|(_, s)| s)), Some(3));
    }

    #[test]
    fn the_bar_follows_the_reply_then_the_mention() {
        assert_eq!(row_bar(false, true), Some(color::MENTION));
        assert_eq!(row_bar(true, true), Some(color::ACCENT));
        assert_eq!(row_bar(true, false), Some(color::ACCENT));
        assert_eq!(row_bar(false, false), None);
    }

    fn item(sender: u8, ts: u64) -> TimelineItem {
        TimelineItem {
            provenance: Default::default(),
            previews: Vec::new(),
            key: format!("s{ts}"),
            state: TimelineItemState::Ok,
            reason: String::new(),
            sender_user: Some(UserId([sender; 16])),
            sender_device: Some(DeviceId([sender; 16])),
            own: false,
            bot: false,
            ts,
            body: "hi".into(),
            msg_id: None,
            seq: Some(ts),
            edited: false,
            reply: None,
            reactions: Vec::new(),
            pinned: false,
            attachments: Vec::new(),
            mention: false,
            actions: Vec::new(),
        }
    }

    /// Part C wave 3 (R56): a row restored from the archive says so in its details (the row's spoken name), and only
    /// there: the painted head marks never carry the label, and a live or shared row says nothing of it.
    #[test]
    fn an_archive_row_says_so_in_its_details() {
        use dilla_client::state::Provenance;
        let state = AppState::default();
        let clock = Clock::Fixed { now: 30, utc: true };
        let spoken = |p: Provenance| {
            let mut row = item(7, 10);
            row.provenance = p;
            let said = spoken_item(&state, &[], CommunityId([1; 16]), &row, clock, false);
            (said, head_marks(&row))
        };
        let (live, _) = spoken(Provenance::Live);
        let (archive, marks) = spoken(Provenance::Archive);
        assert!(!live.contains(t("archive.label")), "{live}");
        assert!(archive.contains(t("archive.label")), "{archive}");
        assert!(
            !marks.iter().any(|m| m == t("archive.label")),
            "no label in the log row itself"
        );
        let (shared, _) = spoken(Provenance::Shared { by: None });
        assert!(!shared.contains(t("archive.label")), "{shared}");
    }

    fn mira() -> Member {
        Member {
            user_id: UserId([3; 16]),
            username: "mira".into(),
            display: "Mira".into(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        }
    }

    /// A row as the store keeps one a member shared: provenance 2, `by` the sharer.
    fn shared_row(sender: u8, ts: u64, by: Option<u8>) -> TimelineItem {
        let mut row = item(sender, ts);
        row.provenance = dilla_client::state::Provenance::Shared {
            by: by.map(|b| UserId([b; 16])),
        };
        row
    }

    /// The core's gap row: unreadable, `E_HISTORY_GAP`, no sender, provenance 2 with no sharer.
    fn gap_row(ts: u64) -> TimelineItem {
        let mut row = shared_row(1, ts, None);
        row.state = TimelineItemState::CannotRead;
        row.reason = dilla_client::state::messages::HISTORY_GAP.to_owned();
        row.sender_user = None;
        row.sender_device = None;
        row.body = String::new();
        row
    }

    /// Part C wave 4 (Task 29): a shared row carries "Shared by <name>", the sharer named as an author is; one the book
    /// does not hold reads "a former member", and no row ever shows an id.
    #[test]
    fn a_shared_row_names_its_sharer() {
        let state = AppState::default();
        let members = [mira()];
        let row = shared_row(7, 10, Some(3));
        assert_eq!(
            shared_mark(&state, &members, &row).as_deref(),
            Some("Shared by Mira")
        );
        let left = shared_row(7, 10, Some(4));
        let said = shared_mark(&state, &members, &left).expect("still labelled");
        assert_eq!(
            said,
            tf("history.sharedBy", &[("name", t("admin.member.former"))])
        );
        assert!(!said.contains(&UserId([4; 16]).hex()[..8]), "{said}");
        // The row's own author is a different person: the caption names the sharer, not the author.
        assert!(!said.contains("Mira"));
        assert!(
            marks_head(&state, CommunityId([1; 16]), &row),
            "a follow-up keeps a head line for it"
        );
    }

    /// What a person who left wrote, pinned, answered and reacted with stands under words in every place, and a deleted
    /// account's under its own.
    #[test]
    fn no_old_message_shows_an_id() {
        use crate::screens::dms::names::tests::world;
        let here = CommunityId([10; 16]);
        let mut s = world();
        let channel = Channel {
            id: ChannelId([20; 16]),
            community_id: here,
            kind: 0,
            mode: 0,
            name: "general".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: Default::default(),
            private: false,
        };
        s.channels = vec![channel.clone()];
        let s = Arc::new(s);
        let book = author_book(&s, &channel);
        for (user, want) in [
            (7, "a former member"),
            (5, "a deleted account"),
            (3, "Cleo"),
        ] {
            let id = UserId([user; 16]);
            let row = item(user, 5);
            assert_eq!(author(&s, &book, Some(here), &row), want, "the log");
            let clock = Clock::Fixed { now: 30, utc: true };
            let said = spoken_item(&s, &book, here, &row, clock, false);
            assert!(
                said.contains(want) && !said.contains(&id.hex()[..8]),
                "{said}"
            );
            let ctx = crate::slots::SlotCx {
                state: s.clone(),
                community: Some(here),
                channel: Some(channel.id),
                ..Default::default()
            };
            let reactors = crate::screens::reactions::reactor_names(&ctx, &[id]);
            assert_eq!(reactors, [want], "a reaction");
            let thread = crate::screens::dms::names::name_in(&s, Some(channel.id), id);
            let in_a_dm = crate::screens::dms::names::name_in(&s, None, id);
            match user {
                5 | 3 => assert_eq!(in_a_dm, want, "a reply in a DM"),
                _ => assert_eq!(in_a_dm, id.hex()[..8], "nothing is known in a DM"),
            }
            assert_eq!(thread, want, "a thread");
            let pin = crate::screens::messages::dialogs::name_of(&s, channel.id, Some(id));
            assert_eq!(pin, want, "a pin");
            let shared = shared_mark(&s, &book, &shared_row(3, 10, Some(user))).unwrap();
            assert_eq!(shared, tf("history.sharedBy", &[("name", want)]));
        }
        // Two people who left are two blocks, though they read alike.
        let clock = Clock::Fixed { now: 30, utc: true };
        assert!(!grouped_with_above(Some(&item(7, 5)), &item(8, 6), clock));
    }

    /// A shared row whose store recorded no sharer is still a shared row: the caption and the announcement say "Shared by
    /// a former member", the existing string, never an id.
    #[test]
    fn a_shared_row_with_no_recorded_sharer_says_a_former_member() {
        let state = AppState::default();
        let members = [mira()];
        let row = shared_row(7, 10, None);
        let caption = tf("history.sharedBy", &[("name", t("admin.member.former"))]);
        assert_eq!(
            shared_mark(&state, &members, &row).as_deref(),
            Some(caption.as_str())
        );
        assert!(marks_head(&state, CommunityId([1; 16]), &row));
        let clock = Clock::Fixed { now: 30, utc: true };
        let said = spoken_item(&state, &members, CommunityId([1; 16]), &row, clock, false);
        assert!(said.contains(&format!("({caption})")), "{said}");
    }

    /// A live row and an archive row have no caption (the archive's is the screen reader's, R56).
    #[test]
    fn a_live_row_has_no_label() {
        use dilla_client::state::Provenance;
        let state = AppState::default();
        let members = [mira()];
        for p in [Provenance::Live, Provenance::Archive] {
            let mut row = item(7, 10);
            row.provenance = p;
            assert_eq!(shared_mark(&state, &members, &row), None, "{p:?}");
            assert!(!marks_head(&state, CommunityId([1; 16]), &row), "{p:?}");
        }
        assert_eq!(
            shared_mark(&state, &members, &gap_row(10)),
            None,
            "the gap names nobody"
        );
    }

    /// A shared row's details name the sharer (the painted caption is the same text), so a screen reader hears who
    /// shared it; a live row's do not, and the gap row's name is its sentence.
    #[test]
    fn the_label_is_read_aloud() {
        let state = AppState::default();
        let members = [mira()];
        let clock = Clock::Fixed { now: 30, utc: true };
        let say = |row: &TimelineItem| {
            spoken_item(&state, &members, CommunityId([1; 16]), row, clock, false)
        };
        assert!(say(&shared_row(7, 10, Some(3))).contains("(Shared by Mira)"));
        assert!(!say(&item(7, 10)).contains("Shared by"));
        assert_eq!(say(&gap_row(10)), t("history.gap"));
        let mut unchecked = gap_row(10);
        unchecked.reason = dilla_client::state::messages::HISTORY_UNCHECKED.to_owned();
        assert_eq!(say(&unchecked), "Some messages could not be checked yet.");
    }

    /// The gap row sits between the ranges, where the core put it, as one short line: it never groups with a row
    /// either side, is one line tall like a collapsed row, and a blocked person's row is still one line too.
    #[test]
    fn a_gap_row_sits_between_the_ranges() {
        let state = AppState::default();
        let none = std::collections::HashSet::new();
        let clock = Clock::Fixed { now: 30, utc: true };
        let (before, gap, after) = (shared_row(7, 10, Some(3)), gap_row(11), item(7, 12));
        assert!(is_one_line(&state, &gap, &none));
        assert!(!is_one_line(&state, &before, &none));
        assert!(!is_one_line(&state, &after, &none));
        assert!(!grouped_with_above(Some(&before), &gap, clock));
        assert!(
            !grouped_with_above(Some(&gap), &after, clock),
            "the next row keeps its head"
        );
        let shape = RowShape {
            grouped: false,
            marks: false,
            last: false,
            before: 0.0,
            body: 0.0,
            extras: 0.0,
            divider: false,
            new_divider: false,
            restored_line: false,
            collapsed: true,
        };
        assert_eq!(shape.height(Density::Regular), collapsed_height());
        assert_eq!(t("history.gap"), "Some earlier messages weren’t shared");
    }

    /// The import's line is non-blocking and calm: while parts download and while it waits for another try it reads
    /// "Getting earlier messages…"; done, or ended for good, it says nothing, and no code is ever shown.
    #[test]
    fn a_waiting_import_reads_as_loading_not_failed() {
        use dilla_client::state::messages::SharedImport;
        let ch = ChannelId([5; 16]);
        let with = |s: Option<SharedImport>| {
            let mut state = AppState::default();
            if let Some(s) = s {
                state.shared_imports.insert(ch, s);
            }
            import_line(&state, ch)
        };
        let loading = Some(t("history.loading"));
        assert_eq!(
            with(Some(SharedImport::Importing { done: 1, total: 3 })),
            loading
        );
        for waiting in [
            "NOT_CLAIMANT",
            "REQUEST_UNREAD",
            "DOWNLOAD_FAILED",
            "FINGERPRINTS_FAILED",
        ] {
            assert_eq!(
                with(Some(SharedImport::Failed(waiting))),
                loading,
                "{waiting}"
            );
        }
        assert_eq!(with(Some(SharedImport::Failed("OVERSIZED"))), None);
        assert_eq!(
            with(Some(SharedImport::Done {
                imported: 5,
                gaps: 1
            })),
            None
        );
        assert_eq!(with(None), None);
        let mut other = AppState::default();
        other.shared_imports.insert(
            ChannelId([6; 16]),
            SharedImport::Importing { done: 0, total: 1 },
        );
        assert_eq!(import_line(&other, ch), None, "another channel's import");
    }

    /// T15: a blocked person's stored message is one collapsed line, whatever it says; the own, an unblocked person's, a
    /// pending and a removed one are drawn as before; and a collapsed row is one body line tall, however long its text.
    #[test]
    fn a_blocked_persons_message_is_collapsed_until_shown() {
        let mut state = AppState::default();
        let none = std::collections::HashSet::new();
        let theirs = item(7, 10);
        assert!(!is_collapsed(&state, &theirs, &none), "not blocked yet");
        state.blocked.insert(UserId([7; 16]));
        assert!(is_collapsed(&state, &theirs, &none));
        assert!(!is_collapsed(&state, &item(8, 11), &none), "another person");
        let mut own = item(7, 12);
        own.own = true;
        assert!(!is_collapsed(&state, &own, &none), "never the own");
        let mut pending = item(7, 13);
        pending.state = TimelineItemState::Pending;
        assert!(!is_collapsed(&state, &pending, &none));
        let mut gone = item(7, 14);
        gone.state = TimelineItemState::Deleted;
        assert!(!is_collapsed(&state, &gone, &none), "a removal note stays");
        let shape = |collapsed| RowShape {
            grouped: false,
            marks: false,
            last: false,
            before: 0.0,
            body: 400.0,
            extras: 60.0,
            divider: false,
            new_divider: false,
            restored_line: false,
            collapsed,
        };
        assert_eq!(shape(true).height(Density::Regular), collapsed_height());
        assert!(shape(false).height(Density::Regular) > 3.0 * collapsed_height());
        assert_eq!(t("block.collapsed"), "Blocked message — show");
    }

    /// T15 fix round 1: with two blocked messages in a row, showing the second one gives it its own head (name, time), as the
    /// collapsed line above it has none to group under; revealed, both group as before.
    #[test]
    fn a_row_under_a_collapsed_one_keeps_its_head() {
        let mut state = AppState::default();
        state.blocked.insert(UserId([7; 16]));
        let (first, second) = (item(7, 10), item(7, 20));
        let clock = Clock::Fixed { now: 30, utc: true };
        assert!(
            grouped_with_above(Some(&first), &second, clock),
            "same sender, close in time"
        );
        let mut shown = std::collections::HashSet::new();
        shown.insert(second.key.clone());
        let groups = |shown: &std::collections::HashSet<String>| {
            grouped_in_log(&state, Some(&first), &second, clock, shown)
        };
        assert!(
            !groups(&shown),
            "the first is collapsed: the second shows a head"
        );
        shown.insert(first.key.clone());
        assert!(groups(&shown), "both shown: grouped as any run");
    }

    /// T15: showing one blocked message shows that row only (by its key), and the person's other messages stay collapsed;
    /// unblocking draws them all.
    #[test]
    fn show_reveals_only_that_message() {
        let mut state = AppState::default();
        state.blocked.insert(UserId([7; 16]));
        let (first, second) = (item(7, 10), item(7, 20));
        let mut shown = std::collections::HashSet::new();
        assert!(is_collapsed(&state, &first, &shown) && is_collapsed(&state, &second, &shown));
        shown.insert(first.key.clone());
        assert!(!is_collapsed(&state, &first, &shown), "shown");
        assert!(is_collapsed(&state, &second, &shown), "the next one is not");
        state.blocked.clear();
        assert!(!is_collapsed(
            &state,
            &second,
            &std::collections::HashSet::new()
        ));
    }

    /// Shell.tsx:1788-1793: a search hit's row goes to the middle of the viewport, within the log's ends.
    #[test]
    fn a_search_hit_is_centred() {
        assert_eq!(centred_offset(1000.0, 40.0, 600.0, 3000.0), 720.0);
        assert_eq!(centred_offset(100.0, 40.0, 600.0, 3000.0), 0.0);
        assert_eq!(centred_offset(2950.0, 40.0, 600.0, 3000.0), 2400.0);
    }

    #[test]
    fn runs_fold_within_seven_minutes_of_the_row_above() {
        let clock = Clock::Fixed {
            now: 1_794_476_484,
            utc: true,
        };
        let a = item(1, 1_794_470_000);
        let b = item(1, 1_794_470_000 + GROUP_SECONDS);
        let c = item(1, 1_794_470_000 + 2 * GROUP_SECONDS + 1);
        let d = item(2, 1_794_470_000 + 2 * GROUP_SECONDS + 2);
        assert!(!grouped_with_above(None, &a, clock));
        assert!(grouped_with_above(Some(&a), &b, clock));
        assert!(!grouped_with_above(Some(&b), &c, clock));
        assert!(!grouped_with_above(Some(&c), &d, clock));
    }

    #[test]
    fn a_new_day_never_folds_into_the_run_above_and_starts_a_divider() {
        let clock = Clock::Fixed {
            now: 1_794_476_484,
            utc: true,
        };
        // 2026-11-11 23:59:00 UTC and 2026-11-12 00:01:00 UTC: two minutes apart, two days.
        let late = item(1, 1_794_441_540);
        let early = item(1, 1_794_441_660);
        assert!(starts_day(None, &late, clock));
        assert!(starts_day(Some(&late), &early, clock));
        assert!(!grouped_with_above(Some(&late), &early, clock));
        // The same day does not start one.
        let next = item(1, 1_794_441_600 + 3_000);
        assert!(!starts_day(Some(&early), &next, clock));
    }

    #[test]
    fn an_authors_name_takes_the_first_role_colour_they_have() {
        use dilla_client::state::roles::RoleSummary;
        let community = CommunityId([9; 16]);
        let role = |n: u8, color: u32| RoleSummary {
            id: [n; 16],
            name: format!("r{n}"),
            color,
            position: u32::from(n),
            hoist: false,
            mentionable: false,
            allow: 0,
            deny: 0,
            members: 0,
        };
        let mut state = AppState::default();
        state.roles.roles.insert(
            community,
            vec![role(1, 0), role(2, 0x5aa8e6), role(3, 0xff0000)],
        );
        let member = |id: u8, roles: Vec<[u8; 16]>| Member {
            user_id: UserId([id; 16]),
            username: "u".into(),
            display: "U".into(),
            kind: 0,
            role_ids: roles,
            status_msg: String::new(),
            bio: String::new(),
        };
        let members = [
            member(1, vec![[1; 16], [2; 16], [3; 16]]),
            member(2, vec![[1; 16]]),
        ];
        let of =
            |u: Option<u8>| name_colour_of(&state, community, &members, u.map(|n| UserId([n; 16])));
        assert_eq!(
            of(Some(1)),
            Some(0x005a_a8e6),
            "the first coloured role, not the last"
        );
        assert_eq!(of(Some(2)), None, "a role with no colour");
        assert_eq!(of(Some(3)), None, "not a member");
        assert_eq!(of(None), None, "no author");
    }

    #[test]
    fn only_the_row_the_reply_bar_aims_at_is_replying() {
        use dilla_client::state::MessageId;
        let (a, b) = (MessageId([1; 16]), MessageId([2; 16]));
        assert!(is_replying(Some(a), Some(a)));
        assert!(!is_replying(Some(a), Some(b)));
        assert!(!is_replying(Some(a), None));
        assert!(!is_replying(None, None), "a row with no id is never it");
    }

    #[test]
    fn a_reply_and_an_unreadable_row_keep_their_own_head() {
        let clock = Clock::Fixed {
            now: 1_794_476_484,
            utc: true,
        };
        let a = item(1, 1_794_470_000);
        let mut reply = item(1, 1_794_470_010);
        reply.reply = Some(dilla_client::state::messages::ReplyRef {
            msg_id: dilla_client::state::MessageId([3; 16]),
            state: dilla_client::state::messages::Quoted::Shown,
            sender_user: None,
            excerpt: String::new(),
            seq: None,
        });
        assert!(!grouped_with_above(Some(&a), &reply, clock));
        let mut gone = item(1, 1_794_470_020);
        gone.state = TimelineItemState::Deleted;
        assert!(!grouped_with_above(Some(&a), &gone, clock));
        let mut unknown = item(1, 1_794_470_030);
        unknown.sender_user = None;
        assert!(!grouped_with_above(Some(&a), &unknown, clock));
    }

    #[test]
    fn heights_come_from_the_css() {
        // The reference's DOM: 54.89 for a row, 49.89 for the log's last row, 75.03 for two lines; 131 for the welcome.
        let lh = body_line();
        assert!(
            (row_height(false, false, false, 0.0, lh, 0.0, Density::Regular) - 54.890_625).abs()
                < 1e-4
        );
        assert!(
            (row_height(false, false, true, 0.0, lh, 0.0, Density::Regular) - 49.890_625).abs()
                < 1e-4
        );
        assert!(
            (row_height(false, false, false, 0.0, 2.0 * lh, 0.0, Density::Regular) - 75.031_25)
                .abs()
                < 1e-4
        );
        assert_eq!(welcome_height(1, 1, Density::Regular), 131.0);
        assert_eq!(divider_height(Density::Regular), 23.0);
    }

    /// Task 19b: the head, the marks' line, the divider and the welcome take the density's `--line-height`; the body
    /// keeps its 1.55 and the gutter's time its 1.5, so a row moves only by its head line.
    #[test]
    fn the_density_steps_the_lines_that_take_the_root_line_height() {
        let lh = body_line();
        let (c, r) = (Density::Compact, Density::Regular);
        assert_eq!(head_line(c), line_height(text::SM, 1.4));
        assert_eq!(meta_line(c), line_height(text::META, 1.4));
        assert_eq!(gutter_line(), line_height(text::META, 1.5));
        let compact = row_height(false, false, false, 0.0, lh, 0.0, c);
        let regular = row_height(false, false, false, 0.0, lh, 0.0, r);
        assert!(compact < regular);
        assert!((regular - compact - (head_line(r) - head_line(c))).abs() < 1e-4);
        // A plain follow-up has no head line: the same at every density.
        assert_eq!(
            row_height(true, false, false, 0.0, lh, 0.0, c),
            row_height(true, false, false, 0.0, lh, 0.0, r)
        );
        assert_eq!(
            divider_height(c),
            2.0 * DIVIDER_PAD + line_height(text::MICRO, 1.4)
        );
        assert!(welcome_height(1, 1, c) < welcome_height(1, 1, r));
        assert!(welcome_height(1, 1, Density::Cozy) > welcome_height(1, 1, r));
    }

    #[test]
    fn days_are_named_like_the_web_log() {
        let now = 1_794_476_484; // 2026-11-12 09:41 UTC
        let clock = Clock::Fixed { now, utc: true };
        assert_eq!(day_label(now - 60, clock), "today");
        assert_eq!(day_label(now - 86_400, clock), "yesterday");
        // An older day is the date, in the region's form.
        let older = day_label(now - 10 * 86_400, clock);
        assert!(older.contains("2026") && older.contains('2'), "{older}");
    }

    #[test]
    fn authors_are_named_like_the_web() {
        const HERE: CommunityId = CommunityId([1; 16]);
        let mut s = AppState::default();
        s.account.user_id = Some(UserId([9; 16]));
        s.account.username = "me".into();
        let member = Member {
            user_id: UserId([1; 16]),
            username: "ada".into(),
            display: "Ada L".into(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        };
        let members = [member];
        assert_eq!(author(&s, &members, Some(HERE), &item(1, 5)), "Ada L");
        assert_eq!(author(&s, &members, Some(HERE), &item(9, 5)), "me");
        assert_eq!(
            author(&s, &members, Some(HERE), &item(7, 5)),
            UserId([7; 16]).hex()[..8],
            "the list of this server is not read"
        );
        s.members.insert(HERE, members.to_vec());
        assert_eq!(
            author(&s, &members, Some(HERE), &item(7, 5)),
            "a former member"
        );
        let mut anon = item(1, 5);
        anon.sender_user = None;
        assert_eq!(
            author(&s, &members, Some(HERE), &anon),
            tf("shell.message.unknownAuthor", &[("id", "01010101")])
        );
    }

    #[test]
    fn mentions_are_pills_by_who_they_name() {
        let mut s = AppState::default();
        s.account.user_id = Some(UserId([9; 16]));
        s.account.username = "me".into();
        let everyone = mention_pill(&s, &[], "everyone", true);
        assert!(everyone.broadcast && everyone.me && everyone.label == "@everyone");
        let me = mention_pill(&s, &[], &UserId([9; 16]).hex(), false);
        assert!(me.me && me.label == "@me");
        let unknown = mention_pill(&s, &[], &UserId([4; 16]).hex(), true);
        assert!(!unknown.me && unknown.user.is_none());
    }

    /// The viewer (9) in community 7 with a text channel #general ([5; 16]) and a voice channel #secret-plans ([6; 16]);
    /// `owner` owns the community (the owner may see every channel; anyone else has no known bits here).
    fn channel_world(owner: u8) -> (AppState, CommunityId) {
        let community = CommunityId([7; 16]);
        let mut s = AppState::default();
        s.account.user_id = Some(UserId([9; 16]));
        s.account.username = "me".into();
        s.communities.push(dilla_client::state::Community {
            id: community,
            name: "Midgard".into(),
            owner: UserId([owner; 16]),
            policy_version: 0,
        });
        for (n, name, kind) in [(5u8, "general", 0u8), (6, "secret-plans", 1)] {
            s.channels.push(Channel {
                id: ChannelId([n; 16]),
                community_id: community,
                kind,
                mode: 0,
                name: name.into(),
                topic: String::new(),
                parent_id: None,
                position: u32::from(n),
                slowmode: 0,
                text_group_id: None,
                group: Default::default(),
                private: false,
            });
        }
        (s, community)
    }

    /// A `<#id>` of a channel the viewer may see is a `#name` pill that opens it: its press area is the body's link.
    #[test]
    fn a_visible_channel_pill_names_it_and_opens_it() {
        let (s, community) = channel_world(9);
        let id = ChannelId([6; 16]);
        let i = item_with_body(&format!("meet in <#{}>", id.hex()));
        let parts = body_parts(&s, &[], community, &i, false, &UTC);
        let [Body::Text(_), Body::Mention(pill)] = &parts[..] else {
            panic!("a text and a pill: {parts:?}");
        };
        assert_eq!(pill.label, "#secret-plans");
        assert_eq!(pill.channel, Some(id), "the pill opens the channel");
        assert!(!pill.me && !pill.broadcast && pill.user.is_none());
        assert_eq!(
            crate::screens::messages::links::hrefs(&parts, &Default::default()).len(),
            1,
            "it is a press area and a tab stop, as a link is"
        );
        assert_eq!(body::copy_text(&parts), "meet in #secret-plans");
        assert_eq!(spoken_body(&parts), "meet in channel secret-plans");
        // In another community's message it is unknown.
        let other = body_parts(&s, &[], CommunityId([1; 16]), &i, false, &UTC);
        assert!(
            matches!(&other[1], Body::Mention(p) if p.label == "#unknown" && p.channel.is_none())
        );
    }

    /// A `<#id>` the viewer may not see (no known bits), or of no channel, is `#unknown` and opens nothing: no label, copy
    /// or spoken text holds the name or any part of the id.
    #[test]
    fn a_hidden_channel_pill_is_unknown_and_inert() {
        let (s, community) = channel_world(1);
        let hidden = ChannelId([6; 16]);
        let gone = "cd".repeat(16);
        let i = item_with_body(&format!("<#{}> and <#{gone}>", hidden.hex()));
        let parts = body_parts(&s, &[], community, &i, false, &UTC);
        let pills: Vec<&Pill> = parts
            .iter()
            .filter_map(|p| match p {
                Body::Mention(p) => Some(p),
                _ => None,
            })
            .collect();
        assert_eq!(pills.len(), 2);
        for p in &pills {
            assert_eq!(p.label, "#unknown");
            assert_eq!(p.channel, None, "an unknown pill opens nothing");
        }
        assert!(crate::screens::messages::links::hrefs(&parts, &Default::default()).is_empty());
        let copy = body::copy_text(&parts);
        assert_eq!(copy, "#unknown and #unknown");
        let spoken = spoken_body(&parts);
        for shown in [copy, spoken] {
            assert!(!shown.contains("secret"), "{shown}");
            assert!(
                !shown.contains("0606") && !shown.contains("cdcd"),
                "{shown}"
            );
        }
        // A category is never linked, even for its owner.
        let (mut owned, community) = channel_world(9);
        owned.channels[1].kind = 2;
        let parts = body_parts(&owned, &[], community, &i, false, &UTC);
        assert!(
            matches!(&parts[0], Body::Mention(p) if p.label == "#unknown" && p.channel.is_none())
        );
    }

    /// The click checks the view again: a pill drawn while the reader could see the channel opens nothing once the view is
    /// gone (here the reader no longer owns the community and has no known bits), nor for a channel no longer listed or a
    /// category.
    #[test]
    fn a_pill_click_after_the_view_is_revoked_opens_nothing() {
        let (s, community) = channel_world(9);
        let id = ChannelId([6; 16]);
        let i = item_with_body(&format!("<#{}>", id.hex()));
        let parts = body_parts(&s, &[], community, &i, false, &UTC);
        assert!(matches!(&parts[0], Body::Mention(p) if p.channel == Some(id)));
        assert!(may_open_channel(&s, id), "visible: the click opens it");
        let mut revoked = s.clone();
        revoked.communities[0].owner = UserId([1; 16]);
        assert!(!may_open_channel(&revoked, id), "revoked since the draw");
        let mut gone = s.clone();
        gone.channels.retain(|c| c.id != id);
        assert!(!may_open_channel(&gone, id), "no longer listed");
        let mut category = s.clone();
        category.channels[1].kind = 2;
        assert!(!may_open_channel(&category, id), "a category");
    }

    /// A rename of a linked channel, or a change of what the viewer may see, changes the names a log's pills are made from,
    /// so a remembered row is made again.
    #[test]
    fn a_renamed_channel_repaints_its_pill() {
        let (s, community) = channel_world(9);
        let print = |s: &AppState| {
            ui::RowMemo::names_print(
                &[],
                s.account.user_id,
                &s.account.username,
                &channel_labels(s, community),
            )
        };
        let before = print(&s);
        assert_eq!(before, print(&s.clone()), "the same names print the same");
        let mut renamed = s.clone();
        renamed.channels[1].name = "open-plans".into();
        assert_ne!(before, print(&renamed), "a rename repaints");
        let (hidden, _) = channel_world(1);
        assert_ne!(before, print(&hidden), "losing the view repaints");
    }

    /// A community "harbour" voice channel, the Bot "Glenn" (kind 1) and Ada (kind 0), and a Bot's announcement for a track
    /// Ada asked for in it.
    fn music_world() -> (AppState, CommunityId, TimelineItem) {
        let community = CommunityId([7; 16]);
        let mut s = AppState::default();
        s.channels.push(Channel {
            id: ChannelId([8; 16]),
            community_id: community,
            kind: 1,
            mode: 0,
            name: "harbour".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: Default::default(),
            private: false,
        });
        let member = |user: u8, name: &str, kind: u8| Member {
            user_id: UserId([user; 16]),
            username: name.to_lowercase(),
            display: name.to_owned(),
            kind,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        };
        s.members
            .insert(community, vec![member(1, "Ada", 0), member(9, "Glenn", 1)]);
        let mut i = item(9, 5);
        i.bot = true;
        i.body = format!(
            "Now playing\n[dilla-music:v1:{}:{}:{}]",
            "08".repeat(16),
            "01".repeat(16),
            "0a".repeat(16)
        );
        (s, community, i)
    }

    /// MessageItem.tsx:180-181: the Bot's announcement reads "{name} started music in {room}", whatever text it carries; the
    /// same body edited, or from a member of kind 0, is text.
    #[test]
    fn a_bot_music_announcement_reads_started_music() {
        let (s, community, i) = music_world();
        let members = s.members[&community].clone();
        assert_eq!(
            body_parts(&s, &members, community, &i, false, &UTC),
            [Body::Text("Ada started music in harbour".into())]
        );
        // A room this viewer cannot see is "a voice channel".
        let mut unseen = s.clone();
        unseen.channels.clear();
        assert_eq!(
            body_parts(&unseen, &members, community, &i, false, &UTC),
            [Body::Text("Ada started music in a voice channel".into())]
        );
        let verbatim = |item: &TimelineItem| {
            body_parts(&s, &members, community, item, false, &UTC)
                == body_parts(
                    &s,
                    &members,
                    community,
                    &item_with_body(&item.body),
                    false,
                    &UTC,
                )
        };
        let mut edited = i.clone();
        edited.edited = true;
        assert!(verbatim(&edited), "an edited post stays text");
        let mut member = i.clone();
        member.sender_user = Some(UserId([1; 16]));
        member.bot = false;
        assert!(verbatim(&member), "a member's post stays text");
    }

    /// Review Focus 4: the announcement is the Bot's alone. A forged marker (a member's post, a credential that claims a Bot
    /// with no Bot member row, an edit, a poll post) is no announcement and keeps its body, marker line included.
    #[test]
    fn a_forged_music_marker_stays_text() {
        let (s, community, i) = music_world();
        let members = s.members[&community].clone();
        assert!(
            announcement_marker(&i, Some(1)).is_some(),
            "the Bot's own post"
        );
        let mut member_post = i.clone();
        member_post.bot = false;
        let mut edited = i.clone();
        edited.edited = true;
        let mut poll = i.clone();
        poll.body = format!("{}\n[dilla-poll:v1:{}]", i.body, "ab".repeat(16));
        let forged = [
            ("a member's post", member_post, Some(1)),
            ("the claim of a member of kind 0", i.clone(), Some(0)),
            ("the claim of no member", i.clone(), None),
            ("an edited post", edited, Some(1)),
            ("a poll post", poll, Some(1)),
        ];
        for (what, item, kind) in forged {
            assert!(announcement_marker(&item, kind).is_none(), "{what}");
        }
        // The row's text agrees: it shows the body as it is.
        let mut kind0 = i.clone();
        kind0.sender_user = Some(UserId([1; 16]));
        assert_eq!(
            body_parts(&s, &members, community, &kind0, false, &UTC),
            body_parts(
                &s,
                &members,
                community,
                &item_with_body(&kind0.body),
                false,
                &UTC
            ),
            "a kind-0 member's claim"
        );
        assert!(announcement_in(&s, community, &kind0).is_none());
        assert!(announcement_in(&s, community, &i).is_some());
    }

    /// Integration 3, step 5 (Task 21's `decode_webhook_label` in Task 9's row): a webhook post is the community's pinned
    /// Bot user's unedited message ending in its label line. The row shows "via webhook <name>" in its head and the text
    /// before the label as its body; the same body from anyone else, or edited, stays text.
    #[test]
    fn a_webhook_post_of_the_pinned_bot_reads_via_webhook() {
        use dilla_client::state::bot::{BotCatalogView, BotStatus, BotStatusState};
        let community = CommunityId([7; 16]);
        let bot = UserId([9; 16]);
        let mut s = AppState::default();
        s.bot.catalogs.insert(
            community,
            BotCatalogView {
                revision: 1,
                commands: Vec::new(),
                status: BotStatus {
                    state: BotStatusState::Ready,
                    since: None,
                },
                bot_channels: None,
                bot_user: Some(bot),
                fingerprint: None,
            },
        );
        let mut i = item(9, 5);
        i.bot = true;
        i.body = format!(
            "Deploy done\n[dilla-webhook:v1:{}:CI%20bot]",
            "ab".repeat(16)
        );
        let label = webhook_of(&s, community, &i).expect("the pinned Bot's webhook post");
        assert_eq!(
            (label.text.as_str(), label.name.as_str()),
            ("Deploy done", "CI bot")
        );
        assert_eq!(
            via_mark(&s, community, &i).as_deref(),
            Some("via webhook CI bot")
        );
        assert_eq!(
            body_parts(&s, &[], community, &i, false, &UTC),
            body_parts(
                &s,
                &[],
                community,
                &item_with_body("Deploy done"),
                false,
                &UTC
            ),
            "the body is the text before the label"
        );
        let mut edited = i.clone();
        edited.edited = true;
        assert!(
            webhook_of(&s, community, &edited).is_none(),
            "an edited post stays text"
        );
        let mut other = i.clone();
        other.sender_user = Some(UserId([4; 16]));
        assert!(
            webhook_of(&s, community, &other).is_none(),
            "anyone else's stays text"
        );
        assert!(
            webhook_of(&s, CommunityId([1; 16]), &i).is_none(),
            "another community's Bot is not this one's"
        );
    }

    /// Integration 3, final review I3 (log-model.ts `groupedWithAbove` and MessageRow.css): two webhook posts in a row
    /// group as on the web (one sender, the pinned Bot user), and the follow-up still shows its own "via webhook
    /// <name>": a grouped row whose head shows a mark keeps a head line of its marks, so it is taller than a plain
    /// follow-up and its body starts under that line.
    #[test]
    fn a_grouped_webhook_post_keeps_its_via_label() {
        use dilla_client::state::bot::{BotCatalogView, BotStatus, BotStatusState};
        let community = CommunityId([7; 16]);
        let mut s = AppState::default();
        s.bot.catalogs.insert(
            community,
            BotCatalogView {
                revision: 1,
                commands: Vec::new(),
                status: BotStatus {
                    state: BotStatusState::Ready,
                    since: None,
                },
                bot_channels: None,
                bot_user: Some(UserId([9; 16])),
                fingerprint: None,
            },
        );
        let post = |ts: u64, name: &str| {
            let mut i = item(9, ts);
            i.bot = true;
            i.body = format!("text\n[dilla-webhook:v1:{}:{name}]", "ab".repeat(16));
            i
        };
        let (ci, alerts) = (post(5, "CI"), post(65, "Alerts"));
        let clock = Clock::Fixed {
            now: 1_794_476_484,
            utc: true,
        };
        assert!(
            grouped_with_above(Some(&ci), &alerts, clock),
            "they group, as on the web"
        );
        assert!(
            marks_head(&s, community, &alerts),
            "the follow-up keeps a head of its marks"
        );
        assert_eq!(
            via_mark(&s, community, &alerts).as_deref(),
            Some("via webhook Alerts")
        );
        assert!(
            !marks_head(&s, community, &item(9, 70)),
            "a plain follow-up has none"
        );
        let lh = body_line();
        assert!(
            row_height(true, true, false, 0.0, lh, 0.0, Density::Regular)
                > row_height(true, false, false, 0.0, lh, 0.0, Density::Regular)
        );
        assert!(
            body_offset(true, true, Density::Regular) > body_offset(true, false, Density::Regular)
        );
        assert_eq!(
            body_offset(true, true, Density::Regular),
            FOLLOW_PAD + meta_line(Density::Regular) + MAIN_GAP
        );
    }

    const UTC: jiff::tz::TimeZone = jiff::tz::TimeZone::UTC;

    /// MessageItem.poll.test.tsx's world: the Bot (a kind-1 member) posts a poll of `bob`'s, the poll held or not.
    fn poll_world(held: bool) -> (AppState, CommunityId, TimelineItem) {
        let (mut s, community, mut i) = music_world();
        s.members.get_mut(&community).unwrap().push(Member {
            user_id: UserId([2; 16]),
            username: "bob".into(),
            display: String::new(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        });
        s.account.user_id = Some(UserId([1; 16]));
        let id = dilla_client::state::MessageId([4; 16]);
        i.msg_id = Some(id);
        i.body = format!(
            "Raid?\nBridge\nHarbour\nVote with /poll vote.\nCloses: <t:1800003600:R>\n[dilla-poll:v1:{}]",
            "ab".repeat(16)
        );
        if held {
            s.bot.polls.insert(
                id,
                dilla_client::state::bot::PollView {
                    id: [0xab; 16],
                    channel: ChannelId([8; 16]),
                    thread: None,
                    creator: UserId([2; 16]),
                    question: "Raid?".into(),
                    answers: vec!["Bridge".into(), "Harbour".into()],
                    multi: false,
                    created_at: 0,
                    due_at: 0,
                    closed: false,
                    counts: vec![0, 0],
                    my_choices: None,
                    revision: 1,
                    previews: vec![Vec::new(), Vec::new()],
                    distinct: 0,
                    capped: false,
                },
            );
        }
        (s, community, i)
    }

    fn poll_text(s: &AppState, community: CommunityId, i: &TimelineItem, live: bool) -> String {
        let members = s.members[&community].clone();
        spoken_body(&body_parts(s, &members, community, i, live, &UTC))
    }

    /// MessageItem.tsx:163-182: a verified poll post reads who asked, the poll's creator and not the Bot.
    #[test]
    fn a_verified_poll_post_reads_who_asked() {
        let (s, community, i) = poll_world(true);
        assert_eq!(poll_text(&s, community, &i, true), "bob asked:");
    }

    /// A post whose card is being verified shows no text: the card's loading line stands for it. A read the web gave up
    /// (or is retrying after giving up) shows the text again.
    #[test]
    fn a_poll_post_being_verified_shows_no_text() {
        let (mut s, community, i) = poll_world(false);
        assert_eq!(poll_text(&s, community, &i, true), "");
        let id = i.msg_id.unwrap();
        s.bot.poll_checks.insert(id, PollCheck::Pending);
        assert_eq!(poll_text(&s, community, &i, true), "");
        for gave_up in [
            PollCheck::GaveUp(ChannelId([8; 16])),
            PollCheck::Retry(ChannelId([8; 16])),
        ] {
            s.bot.poll_checks.insert(id, gave_up);
            assert!(poll_text(&s, community, &i, true).contains("Vote with /poll vote."));
        }
    }

    #[test]
    fn an_unverified_poll_post_shows_its_text_with_local_time() {
        let (s, community, i) = poll_world(false);
        let text = poll_text(&s, community, &i, false);
        assert!(text.contains("Vote with /poll vote."), "{text}");
        assert!(text.contains("Closes: Fri 15 Jan, 09:00 UTC"), "{text}");
        assert!(
            !text.contains("<t:") && !text.contains("[dilla-poll"),
            "{text}"
        );
        // A poll post of a sender who is no Bot member is plain text, marker line and tag included.
        let mut forged = i.clone();
        forged.sender_user = Some(UserId([1; 16]));
        forged.bot = false;
        assert_eq!(
            poll_body(&forged, &s, Some(community), true, &UTC),
            PollBody::NoMarker
        );
        assert!(poll_text(&s, community, &forged, true).contains("[dilla-poll"));
    }

    /// Decrypted text never goes in Debug: only the variant and the lengths do.
    #[test]
    fn a_poll_body_debug_redacts_its_text() {
        for body in [
            PollBody::Asked("secret-name".into()),
            PollBody::Fallback("secret text".into()),
        ] {
            let shown = format!("{body:?}");
            assert!(!shown.contains("secret"), "{shown}");
        }
        assert_eq!(format!("{:?}", PollBody::Pending), "Pending");
    }

    /// MessageLog.tsx's polite log: a pending poll is announced with the card's loading line, and again, with "{name}
    /// asked:", once it verifies.
    #[test]
    fn a_pending_poll_is_announced_loading_and_again_when_verified() {
        let (mut s, _, i) = poll_world(false);
        let channel = s.channels[0].clone();
        let mut earlier = item(1, 1);
        earlier.key = "first".into();
        let id = i.msg_id.unwrap();
        let tl = Timeline {
            channel_id: channel.id,
            group: Default::default(),
            items: vec![earlier, i.clone()],
            has_earlier: false,
        };
        s.timelines.insert(channel.id, tl);
        let clock = Clock::Fixed { now: 0, utc: true };
        let seen = Some((channel.id, "first".to_owned()));
        let (key, text) = arrival(&s, &channel, clock, seen.as_ref()).expect("a new row");
        let text = text.expect("announced");
        assert!(text.ends_with(": Loading poll…"), "{text}");
        // The same state again says nothing.
        assert!(arrival(&s, &channel, clock, Some(&key)).is_none());
        // The poll verifies: the row's new text is announced.
        let held = poll_world(true).0.bot.polls[&id].clone();
        s.bot.polls.insert(id, held);
        let (_, text) = arrival(&s, &channel, clock, Some(&key)).expect("a change");
        assert!(text.expect("announced").ends_with(": bob asked:"));
    }

    /// The log reads out what other people write: a message the viewer sent from another of their devices is their own.
    #[test]
    fn only_another_persons_message_is_announced() {
        let (mut s, _, _) = poll_world(false);
        let channel = s.channels[0].clone();
        s.account.user_id = Some(UserId([9; 16]));
        let clock = Clock::Fixed { now: 0, utc: true };
        let seen = Some((channel.id, "first".to_owned()));
        for (sender, own, announced) in [(1, false, true), (9, false, false), (9, true, false)] {
            let mut last = item(sender, 2);
            last.own = own;
            let key = last.key.clone();
            let tl = Timeline {
                channel_id: channel.id,
                group: Default::default(),
                items: vec![last],
                has_earlier: false,
            };
            s.timelines.insert(channel.id, tl);
            let (heard, text) = arrival(&s, &channel, clock, seen.as_ref()).expect("a new row");
            assert_eq!(text.is_some(), announced, "from {sender}, own {own}");
            // Remembered either way, so it is not read out later.
            assert!(heard.1.starts_with(&key));
        }
    }

    #[test]
    fn an_edited_poll_post_shows_its_text() {
        let (s, community, mut i) = poll_world(true);
        i.edited = true;
        let text = poll_text(&s, community, &i, true);
        assert!(text.contains("Vote with /poll vote."), "{text}");
        assert!(!text.contains("bob asked:"), "{text}");
    }

    /// The fallback keeps a tag it cannot turn into a time, and only a final marker line is removed.
    #[test]
    fn the_poll_fallback_keeps_what_it_cannot_read() {
        let marker = format!("[dilla-poll:v1:{}]", "ab".repeat(16));
        let text = poll_fallback(
            &format!("a <t:x:R> <t:99999999999999999999:R> <t:1:Z> <t:\n{marker}"),
            &UTC,
        );
        assert_eq!(text, "a <t:x:R> <t:99999999999999999999:R> <t:1:Z> <t:");
        let mid = format!("{marker}\nmore");
        assert_eq!(poll_fallback(&mid, &UTC), mid);
        assert_eq!(poll_fallback(&marker, &UTC), "");
    }

    fn item_with_body(body: &str) -> TimelineItem {
        let mut i = item(9, 5);
        i.body = body.into();
        i
    }

    #[test]
    fn the_head_marks_are_edited_pinned_and_the_send_state() {
        let mut i = item(1, 5);
        assert!(head_marks(&i).is_empty());
        i.edited = true;
        i.pinned = true;
        i.state = TimelineItemState::Pending;
        assert_eq!(head_marks(&i), ["edited", "pinned", "sending…"]);
    }

    /// Another area's part under a message (reactions, cards, a poll, a reply chip) moves every row below it down by
    /// exactly its height, and the log's content grows by it.
    #[test]
    fn extras_height_moves_the_next_row_down() {
        let lh = body_line();
        let row = |extras: f32, last: bool| RowShape {
            grouped: false,
            marks: false,
            last,
            before: 0.0,
            body: lh,
            extras,
            divider: false,
            new_divider: false,
            restored_line: false,
            collapsed: false,
        };
        let follow = RowShape {
            grouped: true,
            marks: false,
            last: true,
            before: 0.0,
            body: 2.0 * lh,
            extras: 0.0,
            divider: true,
            new_divider: false,
            restored_line: false,
            collapsed: false,
        };
        let (plain, plain_end) = row_tops(
            12.0,
            &[row(0.0, false), row(0.0, false), follow],
            Density::Regular,
        );
        let (with, with_end) = row_tops(
            12.0,
            &[row(0.0, false), row(26.5, false), follow],
            Density::Regular,
        );
        assert_eq!(with[0], plain[0]);
        assert_eq!(with[1], plain[1], "the row with extras starts where it did");
        assert!(
            (with[2] - plain[2] - 26.5).abs() < 1e-4,
            "the next row moves down by the extras' height"
        );
        assert!((with_end - plain_end - 26.5).abs() < 1e-4);
    }

    /// A body of code cards and quotes makes its row as tall as its blocks: the log follows the body's height.
    #[test]
    fn a_taller_body_moves_the_next_row_down() {
        let lh = body_line();
        let one = RowShape {
            grouped: false,
            marks: false,
            last: false,
            before: 0.0,
            body: lh,
            extras: 0.0,
            divider: false,
            new_divider: false,
            restored_line: false,
            collapsed: false,
        };
        let tall = RowShape {
            body: lh + 70.0,
            ..one
        };
        let (a, _) = row_tops(0.0, &[one, one], Density::Regular);
        let (b, _) = row_tops(0.0, &[tall, one], Density::Regular);
        assert!((b[1] - a[1] - 70.0).abs() < 1e-4);
    }

    /// Conversation.tsx:396-399: "load earlier" while the history has more, the welcome only at its true start, and
    /// neither before the timeline is read.
    #[test]
    fn the_welcome_waits_for_the_start_of_the_history() {
        let timeline = |has_earlier| dilla_client::state::Timeline {
            channel_id: ChannelId([1; 16]),
            group: Default::default(),
            items: Vec::new(),
            has_earlier,
        };
        assert_eq!(log_head(None), LogHead::Loading);
        assert_eq!(log_head(Some(&timeline(true))), LogHead::Earlier);
        assert_eq!(log_head(Some(&timeline(false))), LogHead::Welcome);
    }

    /// A channel still waiting for its history says so (loading, or waiting for the connection when the gateway is
    /// down) and never draws the welcome of an empty channel; a loaded empty channel keeps its welcome.
    #[test]
    fn a_waiting_channel_says_so_and_is_not_welcomed() {
        let welcome = head_text("general", false);
        assert_eq!(welcome.0, "Welcome to #general");
        assert_eq!(
            t(loading_key(ConnectionStatus::Online, None)),
            t("shell.log.loading")
        );
        for link in [ConnectionStatus::Offline, ConnectionStatus::Connecting] {
            assert_eq!(loading_key(link, None), "shell.log.waiting");
        }
        for text in [
            t(loading_key(ConnectionStatus::Online, None)),
            t("shell.log.waiting"),
        ] {
            assert!(!text.contains("Welcome") && !text.contains("start of"));
        }
        // The log draws that line as one muted note (the empty note's style), never as the welcome block.
        assert_eq!(
            loading_key(ConnectionStatus::Online, None),
            "shell.log.loading"
        );
        assert_eq!(
            loading_key(ConnectionStatus::Offline, None),
            "shell.log.waiting"
        );
        let (lines, height) = empty_note_lines(loading_key(ConnectionStatus::Online, None), 600.0);
        assert_eq!(lines.len(), 1);
        assert!(height < welcome_height(1, 0, Density::Regular));
    }

    /// A channel that cannot be shown says why, connected or not, for as long as it cannot.
    #[test]
    fn a_channel_that_cannot_be_shown_says_why() {
        let refused = TimelineUnavailable::FeedRefused {
            status: 403,
            code: "E_FORBIDDEN".into(),
        };
        let invalid = TimelineUnavailable::FeedInvalid {
            code: "E_REMOVAL_FEED".into(),
        };
        let ch = ChannelId([1; 16]);
        let mut s = AppState::default();
        for (why, key) in [
            (refused, "shell.log.feedRefused"),
            (invalid, "shell.log.feedInvalid"),
        ] {
            s.messages.unavailable.insert(ch, why.clone());
            for link in [ConnectionStatus::Online, ConnectionStatus::Offline] {
                assert_eq!(loading_key(link, s.messages.unavailable.get(&ch)), key);
            }
            assert!(!t(key).contains(why.code()), "no code in the text");
        }
        s.messages.unavailable.remove(&ch);
        assert_eq!(
            loading_key(ConnectionStatus::Online, s.messages.unavailable.get(&ch)),
            "shell.log.loading"
        );
    }

    /// A log is busy while it is read, not when it says why it cannot be shown.
    #[test]
    fn a_log_that_cannot_be_shown_is_not_busy() {
        assert!(log_busy(LogHead::Loading, false, false));
        assert!(log_busy(LogHead::Welcome, false, true));
        assert!(!log_busy(LogHead::Welcome, false, false));
        assert!(!log_busy(LogHead::Loading, true, false));
    }

    /// A deleted row says so, that a moderator removed it, or that this device could not check who did.
    #[test]
    fn a_deleted_row_says_who_removed_it() {
        let (s, community, _) = poll_world(false);
        for (reason, key) in [
            ("", "shell.message.deleted"),
            (REMOVAL_UNVERIFIED, "shell.message.deletedUnverified"),
            (REMOVED_BY_MODERATOR, "shell.message.deletedByModerator"),
        ] {
            let mut gone = item(7, 10);
            gone.state = TimelineItemState::Deleted;
            gone.reason = reason.into();
            assert_eq!(
                body_parts(&s, &[], community, &gone, false, &UTC),
                [Body::Text(t(key).into())]
            );
        }
    }

    /// Conversation.tsx:394-395: the note under the welcome, `emptyMade` for a channel this client made, none in a DM, with
    /// rows or while the log loads.
    #[test]
    fn an_empty_channel_says_older_messages_are_not_shown() {
        let mut s = AppState::default();
        let ch = ChannelId([1; 16]);
        assert_eq!(empty_note(&s, ch, false, 0, true), Some("shell.log.empty"));
        s.made_channels.insert(ch);
        assert_eq!(
            empty_note(&s, ch, false, 0, true),
            Some("shell.log.emptyMade")
        );
        assert_eq!(empty_note(&s, ch, true, 0, true), None);
        assert_eq!(empty_note(&s, ch, false, 1, true), None);
        assert_eq!(empty_note(&s, ch, false, 0, false), None);
    }

    /// MessageLog.tsx:103-114: rows put in front move the offset by the added height, so the rows in view stay put.
    #[test]
    fn earlier_rows_put_in_front_keep_the_reader_in_place() {
        assert_eq!(
            anchored_offset(Some("k5"), Some("k0"), 1000.0, 1600.0, 40.0, false),
            640.0
        );
        // The same first row: nothing was put in front.
        assert_eq!(
            anchored_offset(Some("k5"), Some("k5"), 1000.0, 1600.0, 40.0, false),
            40.0
        );
        // Pinned: the pin path sets the offset.
        assert_eq!(
            anchored_offset(Some("k5"), Some("k0"), 1000.0, 1600.0, 40.0, true),
            40.0
        );
        // The first draw has nothing to keep.
        assert_eq!(
            anchored_offset(None, Some("k0"), 0.0, 1600.0, 0.0, false),
            0.0
        );
        // A message arriving at the bottom in the same frame as the earlier page: the whole growth is added, as the web
        // adds it.
        assert_eq!(
            anchored_offset(Some("k5"), Some("k0"), 1000.0, 1640.0, 40.0, false),
            680.0
        );
    }

    // Desktop polish 1, Task 2: the log's per-frame cost, proven by counting work.

    fn person(user: u8, name: &str) -> Member {
        Member {
            user_id: UserId([user; 16]),
            username: name.to_lowercase(),
            display: name.to_owned(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        }
    }

    /// Server 1 ("Midgard") with #general (channel 2), Ada (1) and Bo (2), and `rows` messages in #general: plain
    /// markdown, some naming Ada, some code.
    fn long_log(rows: usize) -> AppState {
        let community = CommunityId([1; 16]);
        let mut s = AppState::default();
        s.communities.push(dilla_client::state::Community {
            id: community,
            name: "Midgard".into(),
            owner: UserId([9; 16]),
            policy_version: 0,
        });
        s.channels.push(Channel {
            id: ChannelId([2; 16]),
            community_id: community,
            kind: 0,
            mode: 0,
            name: "general".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: Default::default(),
            private: false,
        });
        s.members
            .insert(community, vec![person(1, "Ada"), person(2, "Bo")]);
        let ada = UserId([1; 16]).hex();
        let items = (0..rows)
            .map(|n| {
                let mut i = item(1 + (n % 2) as u8, 1_000 + n as u64 * 60);
                i.body = match n % 4 {
                    0 => format!("row {n} **bold** and _em_"),
                    1 => format!("hi <@{ada}>, row {n}"),
                    2 => format!("row {n} with `code`"),
                    _ => format!("a longer row {n} that wraps across the width of the log, more than once at a narrow one"),
                };
                i
            })
            .collect();
        s.timelines.insert(
            ChannelId([2; 16]),
            Timeline {
                channel_id: ChannelId([2; 16]),
                group: Default::default(),
                items,
                has_earlier: false,
            },
        );
        s
    }

    /// The log's prep of every row's body, as [`render`] does it: (parts, height) per row.
    fn prep(memo: &ui::RowMemo, s: &Arc<AppState>, width: f32) -> Vec<(Rc<Vec<Body>>, f32)> {
        let channel = s.channels[0].clone();
        let book = author_book(s, &channel);
        let names = ui::RowMemo::names_print(
            &book,
            s.account.user_id,
            &s.account.username,
            &channel_labels(s, channel.community_id),
        );
        memo.begin(channel.id);
        let items = &s.timelines[&channel.id].items;
        let out = items
            .iter()
            .map(|i| {
                row_text(
                    memo,
                    names,
                    s,
                    &book,
                    channel.community_id,
                    i,
                    false,
                    &UTC,
                    width,
                    &markdown::no_emoji,
                )
            })
            .collect();
        memo.end(items.len());
        out
    }

    /// A row as a fresh parse and layout gives it, with no memo.
    fn fresh(s: &AppState, i: &TimelineItem, width: f32) -> (Vec<Body>, f32) {
        let book = build_book(s, book_place(s, &s.channels[0]));
        let parts = body_parts(s, &book, s.channels[0].community_id, i, false, &UTC);
        let height = if parts.is_empty() {
            body_line()
        } else {
            body::layout(&parts, width, color::FG_BODY).height
        };
        (parts, height)
    }

    fn drawn_logs() -> usize {
        DRAWN_LOGS.with(std::cell::Cell::get)
    }

    fn book_builds() -> usize {
        BOOK_BUILDS.with(std::cell::Cell::get)
    }

    /// A 2000-row log drawn twice at the same width parses no body the second time: each plain row's parts and height
    /// come from the window's row memo.
    #[gpui::test]
    fn a_second_draw_parses_nothing(cx: &mut gpui::TestAppContext) {
        use crate::screens::shell::ShellView;
        cx.update(crate::install);
        let state = Arc::new(long_log(2000));
        let (_shell, vcx) = cx.add_window_view(move |window, cx| {
            ShellView::new(
                state,
                None,
                None,
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        vcx.run_until_parked();
        let drawn = drawn_logs();
        assert!(drawn > 0, "the log was drawn");
        let parsed = markdown::parse_count();
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        assert!(drawn_logs() > drawn, "the log was drawn again");
        assert_eq!(
            markdown::parse_count(),
            parsed,
            "the second draw parsed no body"
        );
    }

    /// An edited body, a renamed member and a new width each lay out again only the rows they change, and those rows are
    /// what a fresh parse and layout give.
    #[test]
    fn an_edited_or_renamed_row_lays_out_again() {
        let memo = ui::RowMemo::default();
        let mut s = long_log(8);
        let first = prep(&memo, &Arc::new(s.clone()), 400.0);
        let p = markdown::parse_count();
        let again = prep(&memo, &Arc::new(s.clone()), 400.0);
        assert_eq!(
            markdown::parse_count(),
            p,
            "an unchanged log parses nothing"
        );
        assert_eq!(first, again);

        let ch = ChannelId([2; 16]);
        // One row edited: that row alone parses again.
        s.timelines.get_mut(&ch).unwrap().items[2].body =
            "row 2, edited ```rust\nfn main() {}\n```".into();
        let state = Arc::new(s.clone());
        let p = markdown::parse_count();
        let rows = prep(&memo, &state, 400.0);
        assert_eq!(markdown::parse_count(), p + 1, "only the edited row");
        let items = &state.timelines[&ch].items;
        let (parts, height) = fresh(&state, &items[2], 400.0);
        assert_eq!(*rows[2].0, parts);
        assert_eq!(rows[2].1, height);

        // Ada renamed: only the rows that name her (1 and 5) parse again, and their pills say her new name.
        s.members.get_mut(&CommunityId([1; 16])).unwrap()[0].display = "Ada Lovelace".into();
        let state = Arc::new(s.clone());
        let p = markdown::parse_count();
        let rows = prep(&memo, &state, 400.0);
        assert_eq!(
            markdown::parse_count(),
            p + 2,
            "only the rows that name her"
        );
        let items = &state.timelines[&ch].items;
        for n in [1, 5] {
            let (parts, height) = fresh(&state, &items[n], 400.0);
            assert!(spoken_body(&parts).contains("@Ada Lovelace"));
            assert_eq!(*rows[n].0, parts);
            assert_eq!(rows[n].1, height);
        }

        // A new width: every row lays out again, each as tall as a fresh layout in it.
        let p = markdown::parse_count();
        let rows = prep(&memo, &state, 150.0);
        assert_eq!(markdown::parse_count(), p + 8, "every row at the new width");
        for (n, i) in items.iter().enumerate() {
            let (parts, height) = fresh(&state, i, 150.0);
            assert_eq!(*rows[n].0, parts);
            assert_eq!(rows[n].1, height, "row {n}");
        }
        assert!(
            rows[3].1 > first[3].1,
            "the long row wraps more at the narrow width"
        );
    }

    /// The memo keeps at most twice the loaded rows, and forgets another channel's rows.
    #[test]
    fn the_row_memo_keeps_twice_the_loaded_rows() {
        let memo = ui::RowMemo::default();
        let s = long_log(4);
        prep(&memo, &Arc::new(s.clone()), 400.0);
        assert_eq!(memo.len(), 4);
        // Every row edited, then again: the old entries go once there are more than twice the rows.
        let mut s2 = s.clone();
        for i in &mut s2.timelines.get_mut(&ChannelId([2; 16])).unwrap().items {
            i.key.push('b');
        }
        prep(&memo, &Arc::new(s2.clone()), 400.0);
        assert_eq!(memo.len(), 8, "within twice the rows");
        for i in &mut s2.timelines.get_mut(&ChannelId([2; 16])).unwrap().items {
            i.key.push('c');
        }
        prep(&memo, &Arc::new(s2), 400.0);
        assert_eq!(memo.len(), 4, "past twice the rows, only this draw's");
        // Another channel: the first channel's rows are forgotten.
        let mut other = s.clone();
        other.channels[0].id = ChannelId([3; 16]);
        let tl = other.timelines.remove(&ChannelId([2; 16])).unwrap();
        other.timelines.insert(ChannelId([3; 16]), tl);
        memo.begin(ChannelId([3; 16]));
        assert!(memo.is_empty());
        prep(&memo, &Arc::new(other), 400.0);
        assert_eq!(memo.len(), 4);
    }

    /// A DM's author book is built once per state (not per draw) and keeps each person's first row, as the per-draw
    /// build did; a new state builds it again.
    #[test]
    fn the_dm_book_is_built_once_per_state() {
        let mut s = AppState::default();
        for (n, name) in [(1u8, "Midgard"), (5, "Asgard")] {
            s.communities.push(dilla_client::state::Community {
                id: CommunityId([n; 16]),
                name: name.into(),
                owner: UserId([9; 16]),
                policy_version: 0,
            });
        }
        s.members.insert(
            CommunityId([1; 16]),
            vec![person(1, "Ada"), person(2, "Bo")],
        );
        s.members.insert(
            CommunityId([5; 16]),
            vec![person(1, "Ada Two"), person(3, "Cy")],
        );
        let dm = ChannelId([50; 16]);
        s.dms.list = Some(vec![dilla_client::state::dms::DmSummary {
            id: dm,
            kind: dilla_client::state::dms::DM_KIND_PAIR,
            members: vec![UserId([1; 16]), UserId([9; 16])],
            deleted: Vec::new(),
            group: Default::default(),
        }]);
        let channel = Channel {
            id: dm,
            community_id: CommunityId([0; 16]),
            kind: 0,
            mode: 0,
            name: "Ada".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: Default::default(),
            private: false,
        };
        let state = Arc::new(s);
        let built = book_builds();
        let one = author_book(&state, &channel);
        let two = author_book(&state, &channel);
        assert_eq!(
            book_builds(),
            built + 1,
            "two draws of one state build it once"
        );
        assert!(Arc::ptr_eq(&one, &two));
        let names: Vec<&str> = one.iter().map(|m| m.display.as_str()).collect();
        assert_eq!(names, ["Ada", "Bo", "Cy"], "each person's first row");
        // `set_state` brings a new state: the book is built again.
        let next = Arc::new((*state).clone());
        let three = author_book(&next, &channel);
        assert_eq!(book_builds(), built + 2);
        assert_eq!(*three, *one);
    }

    /// A release (`forget_memos`) empties every window's row memo and the author books: they hold decrypted bodies and
    /// member names.
    #[test]
    fn a_release_forgets_the_row_memo() {
        let memo = ui::RowMemo::default();
        let state = Arc::new(long_log(6));
        prep(&memo, &state, 400.0);
        assert_eq!(memo.len(), 6);
        let built = book_builds();
        crate::screens::messages::forget_memos();
        assert!(memo.is_empty(), "the row memo is empty");
        author_book(&state, &state.channels[0]);
        assert_eq!(book_builds(), built + 1, "the book is built again");
        let p = markdown::parse_count();
        prep(&memo, &state, 400.0);
        assert_eq!(markdown::parse_count(), p + 6, "the rows parse again");
    }

    /// Items 1 to 6, the 4th the reader's own.
    fn six() -> Vec<TimelineItem> {
        (1..=6)
            .map(|n| {
                let mut i = item(2, n);
                i.own = n == 4;
                i
            })
            .collect()
    }

    /// The divider sits above the first message from someone else the reader has not read: the own message at 4 is
    /// skipped, 5 is the first.
    #[test]
    fn divider_sits_above_the_first_unread_from_someone_else() {
        let items = six();
        assert_eq!(divider_before(&items, None, 3), Some(4));
        assert_eq!(items[4].seq, Some(5));
        // A message that does not read (a removed one) does not open it either.
        let mut odd = six();
        odd[4].state = TimelineItemState::Deleted;
        assert_eq!(divider_before(&odd, None, 3), Some(5));
    }

    /// Moderation Task 5: what the reader sent from another device is not new to them (the core counts it unread nowhere).
    #[test]
    fn my_message_from_another_device_does_not_open_the_divider() {
        let mut items = six();
        items[4].sender_user = Some(UserId([8; 16]));
        assert!(!items[4].own);
        assert_eq!(divider_before(&items, Some(UserId([8; 16])), 3), Some(5));
    }

    /// The same through the state the log reads: the viewer is the signed-in account.
    #[test]
    fn the_logs_divider_goes_by_the_signed_in_account() {
        let (mut s, _, _) = poll_world(false);
        let channel = s.channels[0].id;
        s.account.user_id = Some(UserId([8; 16]));
        let key = dilla_client::state::DividerKey {
            channel,
            thread: None,
        };
        s.dividers.insert(key, 3);
        let mut items = six();
        items[4].sender_user = s.account.user_id;
        let tl = Timeline {
            channel_id: channel,
            group: Default::default(),
            items,
            has_earlier: false,
        };
        s.timelines.insert(channel, tl);
        assert_eq!(unread_in(&s, channel), UnreadAt::Row(5));
    }

    #[test]
    fn no_divider_when_nothing_is_unread() {
        let items = six();
        assert_eq!(
            divider_before(&items, None, 3),
            Some(4),
            "with the marker before it, there is one"
        );
        assert_eq!(divider_before(&items, None, 6), None);
        // Only the reader's own message is after the marker.
        assert_eq!(divider_before(&items[..4], None, 3), None);
        assert_eq!(divider_before(&[], None, 0), None);
    }

    /// The marker the view opened with does not move as messages arrive, so neither does the divider's place.
    #[test]
    fn the_divider_stays_put_as_messages_arrive() {
        let mut items = six();
        let before = divider_before(&items, None, 3);
        assert_eq!(before, Some(4));
        items.push(item(2, 7));
        items.push(item(3, 8));
        assert_eq!(divider_before(&items, None, 3), before);
    }

    /// Until the rows hold the read boundary the first unread may be further back: the divider is not drawn at the first
    /// loaded row then, and "jump to first unread" loads earlier.
    #[test]
    fn the_divider_waits_for_the_read_boundary() {
        let held: Vec<TimelineItem> = (4..=6).map(|n| item(2, n)).collect();
        assert_eq!(unread_among(&held, None, true, 2), UnreadAt::Earlier);
        assert_eq!(unread_among(&held, None, false, 2), UnreadAt::Row(0));
        assert_eq!(unread_among(&six(), None, true, 3), UnreadAt::Row(4));
        assert_eq!(unread_among(&six(), None, true, 6), UnreadAt::None);
    }

    /// The divider takes a line of its own above its row, under the row's day divider.
    #[test]
    fn the_new_divider_moves_its_row_down_by_one_divider() {
        let lh = body_line();
        let one = RowShape {
            grouped: false,
            marks: false,
            last: false,
            before: 0.0,
            body: lh,
            extras: 0.0,
            divider: false,
            new_divider: false,
            restored_line: false,
            collapsed: false,
        };
        let marked = RowShape {
            new_divider: true,
            ..one
        };
        let (plain, _) = row_tops(0.0, &[one, one], Density::Regular);
        let (with, _) = row_tops(0.0, &[one, marked], Density::Regular);
        assert_eq!(with[0], plain[0]);
        assert!((with[1] - plain[1] - divider_height(Density::Regular)).abs() < 1e-4);
    }

    /// Task 5 (Ruling R10): a row the log's selection covers lays out a fill behind exactly its selected chars, in the
    /// colour it is given (the theme's `selection`, read at draw time); a row outside it, an empty selection and another
    /// pane's draw nothing more.
    #[test]
    fn a_selected_row_lays_out_its_fill_in_the_theme_selection_colour() {
        use crate::screens::messages::selection::{TextPoint, Unit, selection_rects};
        let order: Vec<String> = vec!["a".into(), "b".into(), "c".into()];
        let point = |key: &str, offset| TextPoint {
            key: key.into(),
            offset,
        };
        let mut sel = LogSelection {
            channel: ChannelId([1; 16]),
            pane: Pane::Log,
            anchor: point("a", 6),
            head: point("b", 6),
            unit: Unit::Char,
            dragging: false,
            anchor_span: 6..6,
            anchor_print: 0,
            head_print: 0,
        };
        let fill = gpui::hsla(0.6, 0.5, 0.5, 0.4);
        assert_eq!(
            selected_in(Some(&sel), "b", &order, fill),
            Some((0..6, fill))
        );
        assert_eq!(selected_in(Some(&sel), "c", &order, fill), None);
        let laid_of = |selected| {
            let parts = markdown::parse_markdown(
                "hello brave new world",
                &|t| Pill {
                    label: t.to_owned(),
                    me: false,
                    broadcast: false,
                    user: None,
                    channel: None,
                },
                &markdown::no_emoji,
            );
            Plan::Text {
                parts: Rc::new(parts),
                color: color::FG_BODY,
                height: body_line(),
            }
            .laid(600.0, 0.0, None, None, selected)
        };
        let plain = laid_of(None);
        let first = selected_in(Some(&sel), "a", &order, fill);
        let (range, colour) = first.clone().expect("the anchor's row");
        assert_eq!(colour, fill);
        let selected = laid_of(first);
        // One fill behind "brave new world" (one run on one line), and the same map as unselected.
        assert_eq!(selected.elements.len(), plain.elements.len() + 1);
        assert_eq!(selection_rects(&selected.map.runs, &range).len(), 1);
        assert_eq!(selected.map.text, plain.map.text);
        // Nothing more for an empty selection or a thread pane's.
        sel.head = point("a", 6);
        assert_eq!(selected_in(Some(&sel), "a", &order, fill), None);
        sel.head = point("b", 6);
        sel.pane = Pane::Thread(dilla_client::state::MessageId([2; 16]));
        assert_eq!(selected_in(Some(&sel), "a", &order, fill), None);
        assert_eq!(selected_in(None, "a", &order, fill), None);
    }
}
