//! Area **threads** (Task 11): the reply line, the reply bar, the thread pane and the thread count.
//!
//! Ports packages/web `ThreadView.tsx`, `thread-request.ts` and packages/ui `ReplyChip`, `ThreadPane` and the reply and
//! thread parts of `MessageRow`. The slots (`crate::slots`) call the hooks below; the pane itself is an entity
//! ([`view::PaneView`]) with a composer of its own.
//!
//! What the hooks cannot be handed by their signatures is kept in one [`Ui`] global: per window, the [`SlotCx`] its shell
//! last drew (the aside's hook gets only a route), its pane, its pending jump and the focus handles of its thread chips (a
//! closing pane gives focus back to its chip); and, in a fixture with no client, the open thread and the reply target a running client would keep in
//! `AppState::threads`.

use std::collections::HashMap;
use std::rc::Rc;

use dilla_client::state::messages::{Gone, Quoted, ReplyRef};
use dilla_client::state::{
    AppState, ChannelId, CommunityId, MessageId, TimelineItem, TimelineItemState, UserId,
    threads::{OpenThread, ReplyTarget},
};
use dilla_desktop_ui::IconName;
use dilla_desktop_ui::components::threads::{
    ReplyBar, ReplyLine, ReplyState, ThreadChip, reply_line, thread_chip,
};
use gpui::{
    AnyElement, App, AppContext as _, Entity, FocusHandle, Global, IntoElement, ParentElement,
    Window, WindowId, div,
};

use crate::router::Route;
use crate::screens::messages::row_menu;
use crate::screens::shell::Clock;
use crate::slots::{Extra, MessageAction, SlotCx};
use crate::strings::{t, tf};
use crate::{format, tracked_box, tracked_focus};
use dilla_client::Area;

pub mod keys;
mod pills;
mod view;

pub use view::PaneView;
pub(crate) use view::{Act, collapsed_line};

/// The width the shell gives the aside column's content, once it says so ([`set_pane_width`]).
struct PaneWidth(f32);

/// The shell tells the threads pane how wide its aside is (it is the shared, resizable aside width), so the rows wrap
/// where the pane's edge is whatever width the person dragged it to.
pub fn set_pane_width(window: WindowId, width: f32, cx: &mut App) {
    crate::per_window::set(window, Some(PaneWidth(width)), cx);
}

/// How wide the pane is drawn: the aside's width, or the pane's default until the shell says.
pub(crate) fn pane_width(window: &Window, cx: &App) -> f32 {
    crate::per_window::get::<PaneWidth>(window.window_handle().window_id(), cx).map_or_else(
        || f32::from(dilla_desktop_ui::components::threads::pane::width()),
        |w| w.0,
    )
}

/// The longest excerpt the reply bar and the reply line keep (shell-model.ts `excerpt`, `max = 120`).
const EXCERPT_MAX: usize = 120;

/// shell-model.ts `excerpt`: line breaks become spaces, at most 120 characters.
pub fn excerpt(body: &str) -> String {
    body.replace(['\r', '\n'], " ")
        .chars()
        .take(EXCERPT_MAX)
        .collect()
}

/// The line a reply quote or the reply bar shows for a message's text: mention markup as names, then the excerpt (the
/// names first, so a cut never lands inside a token).
fn reply_quote(
    state: &AppState,
    channel: Option<ChannelId>,
    community: Option<CommunityId>,
    body: &str,
) -> String {
    excerpt(&super::messages::mentions::preview_text(
        state, channel, community, body,
    ))
}

/// [`reply_quote`] of an excerpt the core made (a reply's, a thread root's).
pub(super) fn excerpt_line(
    state: &AppState,
    channel: Option<ChannelId>,
    community: Option<CommunityId>,
    excerpt_text: &str,
) -> String {
    excerpt(&super::messages::mentions::excerpt_text(
        state,
        channel,
        community,
        excerpt_text,
    ))
}

/// One window's part of the area: its shell's view, its thread pane and the original a reply line in it asked for.
/// Keyed by window, so with two instances open a thread reply typed in one window is never sent through the other's
/// client or into its thread.
#[derive(Default)]
struct PerWindow {
    /// The view this window's shell last drew ([`sync`]).
    ctx: Option<SlotCx>,
    pane: Option<Entity<PaneView>>,
    /// A reply line was pressed: the message to scroll to and flash. This window's log (Task 9) takes it.
    jump: Option<MessageId>,
    /// This window's thread chips' focus handles, by root: Enter and Space press one, and a closing pane gives focus
    /// back to it (never to a chip of the same thread drawn in another window).
    chips: HashMap<MessageId, FocusHandle>,
    /// The channel whose thread list this window shows (the header's Threads button opened it). It stays set while a thread
    /// opened from the list is shown, so closing that thread returns to the list (Ruling T9-b).
    list: Option<ChannelId>,
    /// The root of the open thread when it was opened from the list; a thread opened from a chip closes back to its chip.
    via_list: Option<MessageId>,
    /// The list row the next draw gives the focus (a thread opened from it closed).
    list_focus: Option<MessageId>,
    /// The list was just opened: its first row (or its close button) takes the focus when it draws.
    list_focus_first: bool,
    /// A thread was opened from the list: the pane's close button takes the focus the row held when it draws.
    pane_focus: bool,
    /// The header's Threads button: closing the list or a thread gives the focus back to it.
    button: Option<FocusHandle>,
    /// This window's list view.
    list_view: Option<Entity<view::ListView>>,
}

/// What the area keeps between frames.
#[derive(Default)]
struct Ui {
    windows: HashMap<WindowId, PerWindow>,
    /// The channel each client (by the address of its `Rc<Client>`) was asked to keep the summaries of: one per client, so
    /// leaving a channel untracks it, and one client's channel is never another's.
    tracked: HashMap<usize, ChannelId>,
    /// With no client (a fixture): the open thread and the reply target.
    local_open: Option<OpenThread>,
    local_replying: Option<ReplyTarget>,
}

impl Global for Ui {}

fn ui(cx: &mut App) -> &mut Ui {
    cx.default_global::<Ui>()
}

/// Lets go of `client` (Forget, sign-out: `crate::release::release_client`): every window whose view held it drops its
/// part (the view, the pane drawn for it, its jump and chips), and its tracked channel goes.
pub fn release(client: &std::rc::Rc<dilla_client::Client>, cx: &mut App) {
    let u = ui(cx);
    u.tracked.remove(&(std::rc::Rc::as_ptr(client) as usize));
    u.windows.retain(|_, w| {
        !w.ctx.as_ref().is_some_and(|ctx| {
            ctx.client
                .as_ref()
                .is_some_and(|c| std::rc::Rc::ptr_eq(c, client))
        })
    });
}

fn wid(window: &Window) -> WindowId {
    window.window_handle().window_id()
}

fn per_window(window: WindowId, cx: &mut App) -> &mut PerWindow {
    ui(cx).windows.entry(window).or_default()
}

/// Asks the client to keep `ctx.channel`'s thread summaries.
fn remember(ctx: &SlotCx, cx: &mut App) {
    let mut change = None;
    {
        let u = ui(cx);
        if let (Some(client), Some(channel)) = (&ctx.client, ctx.channel) {
            let key = Rc::as_ptr(client) as usize;
            let old = u.tracked.insert(key, channel);
            if old != Some(channel) {
                change = Some((client.clone(), old, channel));
            }
        }
    }
    if let Some((client, old, channel)) = change {
        let threads = client.threads();
        // The route left the old channel: its summaries are no longer kept.
        if let Some(old) = old {
            threads.untrack(old);
        }
        threads.track(channel);
    }
}

/// `window`'s shell view, each time it draws (the shell calls it before its slots): that window's pane reads this one,
/// never another window's. Windows that are gone are let go (with the client their view held).
pub fn sync(ctx: &SlotCx, window: &Window, cx: &mut App) {
    remember(ctx, cx);
    let live: std::collections::HashSet<WindowId> =
        cx.windows().iter().map(|w| w.window_id()).collect();
    let here = wid(window);
    ui(cx).windows.retain(|w, _| *w == here || live.contains(w));
    let before = per_window(here, cx).ctx.as_ref().and_then(|c| c.channel);
    if before != ctx.channel {
        // The list belongs to the channel it listed, and so do the focus the list and its thread were to take.
        if let Some(listed) = reset_list(here, cx) {
            unlist_if_unused(ctx, listed, cx);
        }
        left_conversation(ctx, before, cx);
    }
    per_window(here, cx).ctx = Some(ctx.clone());
}

/// The focus handle of `window`'s header Threads button (the shell gives it each time it draws).
pub fn set_button(button: &FocusHandle, window: &Window, cx: &mut App) {
    per_window(wid(window), cx).button = Some(button.clone());
}

/// This window's shell left the conversation `before` for `ctx`'s: a thread of `before` closes, as the web's does when
/// its conversation changes (Shell.tsx:391). A thread of another channel is not this window's to close (another window
/// of the same client may show it).
fn left_conversation(ctx: &SlotCx, before: Option<ChannelId>, cx: &mut App) {
    let Some(open) = open_anywhere(ctx, cx) else {
        return;
    };
    if Some(open.channel) != before {
        return;
    }
    match &ctx.client {
        Some(client) => client.threads().close(),
        None => ui(cx).local_open = None,
    }
}

/// Whether `ctx`'s view in `window` shows a thread or the channel's thread list: the header draws its Threads button
/// pressed.
pub fn is_open(ctx: &SlotCx, window: WindowId, cx: &mut App) -> bool {
    open_of(ctx, cx).is_some() || list_shown(ctx, window, cx)
}

/// Whether the thread list is what `window`'s aside shows: asked for, for the channel shown, with no thread open.
fn list_shown(ctx: &SlotCx, window: WindowId, cx: &mut App) -> bool {
    ctx.channel.is_some()
        && per_window(window, cx).list == ctx.channel
        && open_of(ctx, cx).is_none()
}

/// Escape in the channel composer: the reply aimed at `ctx`'s channel is cancelled. True when there was one.
pub fn cancel_reply(ctx: &SlotCx, cx: &mut App) -> bool {
    let aimed = replying_of(ctx, cx).is_some_and(|t| Some(t.channel) == ctx.channel);
    if aimed {
        set_replying(None, ctx, cx);
    }
    aimed
}

/// Whether the viewer may send in `ctx`'s channel: MessageItem.tsx `canSend` (unknown bits allow, as the web does).
fn can_send_in(ctx: &SlotCx) -> bool {
    ctx.channel
        .map(|c| ctx.state.threads.can_send(c))
        .unwrap_or(true)
}

/// Whether the message a reply names is no longer readable here (deleted, removed, cannot be read): the bar must not keep
/// its excerpt, so the target is dropped.
fn original_gone(ctx: &SlotCx, target: &ReplyTarget) -> bool {
    ctx.state
        .timelines
        .get(&target.channel)
        .and_then(|t| t.items.iter().find(|i| i.msg_id == Some(target.msg_id)))
        .is_some_and(|i| !readable(i))
}

/// Lets go of `window`'s part as it closes (`windows::on_closed`): its pane and the view (with its client) it held.
pub fn window_closed(window: WindowId, cx: &mut App) {
    if cx.has_global::<Ui>()
        && let Some(gone) = ui(cx).windows.remove(&window)
        && let (Some(channel), Some(ctx)) = (gone.list, gone.ctx)
    {
        unlist_if_unused(&ctx, channel, cx);
    }
}

/// Forgets what `window` shows of the list: the channel it listed, the thread opened from it and the focus either was to
/// take. Answers the channel it listed.
fn reset_list(window: WindowId, cx: &mut App) -> Option<ChannelId> {
    let w = per_window(window, cx);
    w.via_list = None;
    w.list_focus = None;
    w.list_focus_first = false;
    w.pane_focus = false;
    w.list.take()
}

/// No window of `ctx`'s client shows `channel`'s list any more: the client stops reading it on a refresh.
fn unlist_if_unused(ctx: &SlotCx, channel: ChannelId, cx: &mut App) {
    let Some(client) = &ctx.client else {
        return;
    };
    let used = ui(cx)
        .windows
        .values()
        .any(|w| w.list == Some(channel) && w.ctx.as_ref().is_some_and(|c| same_client(c, ctx)));
    if !used {
        client.threads().unlist(channel);
    }
}

/// The [`SlotCx`] `window`'s shell last drew.
fn current(window: WindowId, cx: &mut App) -> Option<SlotCx> {
    ui(cx).windows.get(&window)?.ctx.clone()
}

/// The field of `window`'s thread composer and the root whose draft it holds, while its pane shows a thread.
pub fn composer_of(window: WindowId, cx: &App) -> Option<(FocusHandle, MessageId)> {
    let pane = cx.try_global::<Ui>()?.windows.get(&window)?.pane.as_ref()?;
    pane.read(cx).composer(cx)
}

/// The channel `window`'s shell last drew (`None` before it drew, or where it shows no conversation): what a command that
/// finished after an `await` checks the conversation it was typed in against (CommandHost.tsx `isCurrent`).
pub fn channel_of(window: WindowId, cx: &mut App) -> Option<ChannelId> {
    current(window, cx)?.channel
}

/// The open thread of `ctx`'s view: the client's, or a fixture's own, and only while its channel is the one shown. The web
/// draws a thread only beside its own conversation (Shell.tsx:1478 `side.channelId === targetId`), so a thread of another
/// channel is no pane here: nothing of it is drawn, and its composer runs nothing against the shown server.
fn open_of(ctx: &SlotCx, cx: &mut App) -> Option<OpenThread> {
    open_anywhere(ctx, cx).filter(|open| Some(open.channel) == ctx.channel)
}

/// The open thread, whichever channel it is in.
fn open_anywhere(ctx: &SlotCx, cx: &mut App) -> Option<OpenThread> {
    if ctx.client.is_some() {
        ctx.state.threads.open
    } else {
        ui(cx).local_open
    }
}

/// The reply target: the client's, or a fixture's own.
pub(crate) fn replying_of(ctx: &SlotCx, cx: &mut App) -> Option<ReplyTarget> {
    if ctx.client.is_some() {
        ctx.state.threads.replying.clone()
    } else {
        ui(cx).local_replying.clone()
    }
}

/// Opens the thread of `root` in `channel` (a chip, a search hit, a mention).
pub fn open_thread(channel: ChannelId, root: MessageId, ctx: &SlotCx, cx: &mut App) {
    // The list this channel's windows showed gives way, and the thread closes back to where it was opened from, not to the
    // list. A window of the same client on another channel keeps its own.
    let windows: Vec<WindowId> = ui(cx)
        .windows
        .iter()
        .filter(|(_, w)| {
            w.ctx
                .as_ref()
                .is_some_and(|c| same_client(c, ctx) && c.channel == Some(channel))
        })
        .map(|(id, _)| *id)
        .collect();
    for id in windows {
        reset_list(id, cx);
    }
    unlist_if_unused(ctx, channel, cx);
    show_thread(channel, root, ctx, cx);
}

/// Whether `a` and `b` are the views of one client (or both fixtures).
fn same_client(a: &SlotCx, b: &SlotCx) -> bool {
    match (&a.client, &b.client) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

fn show_thread(channel: ChannelId, root: MessageId, ctx: &SlotCx, cx: &mut App) {
    let open = OpenThread { channel, root };
    match &ctx.client {
        Some(client) => drop(client.threads().open(channel, root)),
        None => ui(cx).local_open = Some(open),
    }
    cx.refresh_windows();
}

/// A list row was pressed: the thread opens, and closing it returns to the list with the row focused (Ruling T9-b).
fn open_from_list(root: MessageId, window: &mut Window, cx: &mut App) {
    let here = wid(window);
    let Some(ctx) = current(here, cx) else {
        return;
    };
    let Some(channel) = ctx.channel else {
        return;
    };
    let w = per_window(here, cx);
    w.via_list = Some(root);
    w.pane_focus = true;
    show_thread(channel, root, &ctx, cx);
}

/// Closes the aside, a thread or the list, with no way back to a list: the Members button does.
pub fn close_aside(window: &mut Window, cx: &mut App) {
    let here = wid(window);
    let listed = reset_list(here, cx);
    close_thread(window, cx);
    if let (Some(channel), Some(ctx)) = (listed, current(here, cx)) {
        unlist_if_unused(&ctx, channel, cx);
    }
    cx.refresh_windows();
}

/// Closes the open thread. One opened from the list returns to the list with its row focused; any other gives focus back to
/// the thread's chip, if it is on screen.
pub fn close_thread(window: &mut Window, cx: &mut App) {
    let Some(ctx) = current(wid(window), cx) else {
        return;
    };
    let Some(open) = open_of(&ctx, cx) else {
        return;
    };
    // Its selection goes with it (Ruling R27).
    view::forget_selection(window, cx);
    crate::screens::reactions::picker::close_thread_grid(window, cx, false);
    match &ctx.client {
        Some(client) => client.threads().close(),
        None => ui(cx).local_open = None,
    }
    let here = wid(window);
    let w = per_window(here, cx);
    if w.via_list.take() == Some(open.root) && w.list.is_some() {
        w.list_focus = Some(open.root);
    } else {
        // The list under a thread opened from a chip goes too: the client stops reading it once no window lists it.
        let listed = w.list.take();
        if let Some(handle) = w.chips.get(&open.root).cloned() {
            window.focus(&handle, cx);
        }
        if let Some(channel) = listed {
            unlist_if_unused(&ctx, channel, cx);
        }
    }
    cx.refresh_windows();
}

/// The list's × and Escape: the list (or the thread shown over it) closes and the Threads button has the focus.
fn close_list(window: &mut Window, cx: &mut App) {
    close_aside(window, cx);
    if let Some(button) = per_window(wid(window), cx).button.clone() {
        window.focus(&button, cx);
    }
}

/// Whether `f` is in the pane, as it was last drawn: the pane's own action reaches it.
pub fn holds(f: &FocusHandle, window: &Window) -> bool {
    window.is_action_available_in(&keys::ClosePane, f)
}

/// Opens or closes the aside of the shell whose view is `ctx`. The channel header's button (Task 8) calls it: with a
/// thread or the list shown it closes them and the focus returns to the button; otherwise it lists the channel's threads
/// (a Discord-like list, Jonas 2026-12-10; this reverses wave B's Q9, which reopened the last thread with no list).
pub fn toggle_pane(ctx: &SlotCx, window: &mut Window, cx: &mut App) {
    let here = wid(window);
    if is_open(ctx, here, cx) {
        close_list(window, cx);
        return;
    }
    let Some(channel) = ctx.channel else {
        return;
    };
    let w = per_window(here, cx);
    w.list = Some(channel);
    w.via_list = None;
    w.list_focus_first = true;
    // Read again, so a thread that began since the last refresh is in it.
    if let Some(client) = &ctx.client {
        drop(client.threads().list(channel));
    }
    cx.refresh_windows();
}

/// Aims the composer at `target` (or at nothing).
pub fn set_replying(target: Option<ReplyTarget>, ctx: &SlotCx, cx: &mut App) {
    match &ctx.client {
        Some(client) => client.threads().set_replying(target),
        None => ui(cx).local_replying = target,
    }
    cx.refresh_windows();
}

/// What a send from the channel composer takes along: the message it replies to, once. The shell's send (Task 8 and 9)
/// calls it with the channel it sends to; a reply sends through [`dilla_client::features::threads::Threads::reply`].
pub fn take_reply(ctx: &SlotCx, channel: ChannelId, cx: &mut App) -> Option<MessageId> {
    let target = replying_of(ctx, cx).filter(|t| t.channel == channel)?;
    set_replying(None, ctx, cx);
    // A reply to a message that has since gone is not sent as one.
    (!original_gone(ctx, &target)).then_some(target.msg_id)
}

/// The message a pressed reply line in `window` asked to see, once. That window's log scrolls to it and flashes it
/// (Task 9).
pub fn take_jump(window: &Window, cx: &mut App) -> Option<MessageId> {
    ui(cx).windows.get_mut(&wid(window))?.jump.take()
}

/// Who wrote what a reply answers: the reply line's name, and the reply bar's.
fn reply_author(ctx: &SlotCx, sender: Option<UserId>) -> String {
    sender.map_or_else(String::new, |user| {
        crate::screens::dms::names::name_in(&ctx.state, ctx.channel, user)
    })
}

/// `HH:MM` in the clock's zone.
pub(crate) fn time_of(ts: u64, clock: Clock) -> String {
    match clock {
        Clock::Fixed { utc: true, .. } => format::time_in(ts, &|_| jiff::tz::Offset::UTC),
        _ => format::time(ts),
    }
}

fn readable(item: &TimelineItem) -> bool {
    matches!(
        item.state,
        TimelineItemState::Ok | TimelineItemState::Pending | TimelineItemState::Failed
    )
}

/// What the line quotes; for an original that is gone, the same as its row says.
pub(crate) fn quoted(
    state: &AppState,
    channel: Option<ChannelId>,
    community: Option<CommunityId>,
    reply: &ReplyRef,
) -> String {
    let key = match reply.state {
        Quoted::Shown => return excerpt_line(state, channel, community, &reply.excerpt),
        Quoted::Missing => "shell.message.replyMissing",
        Quoted::Gone(Gone::ByModerator) => "shell.message.replyDeletedByModerator",
        Quoted::Gone(Gone::Unverified) => "shell.message.replyDeletedUnverified",
        Quoted::Gone(Gone::ByAuthor) => "shell.message.replyDeleted",
    };
    t(key).to_owned()
}

/// What the reply line says: its state, the original's author and its words. A blocked person's message is neither named
/// nor quoted (the phones' rule): the line reads "Blocked message".
fn reply_words(ctx: &SlotCx, reply: &ReplyRef) -> (ReplyState, String, String) {
    let blocked = |user| dilla_client::features::blocks::is_blocked(&ctx.state, user);
    let state = match reply.state {
        Quoted::Shown if reply.sender_user.is_some_and(blocked) => {
            return (
                ReplyState::Blocked,
                String::new(),
                t("shell.message.replyBlocked").to_owned(),
            );
        }
        Quoted::Shown => ReplyState::Ok,
        Quoted::Missing => ReplyState::Missing,
        Quoted::Gone(_) => ReplyState::Deleted,
    };
    let place = crate::screens::dms::names::place_of(&ctx.state, ctx.channel);
    let text = quoted(&ctx.state, ctx.channel, place, reply);
    (state, reply_author(ctx, reply.sender_user), text)
}

/// The reply line above a reply's head (`slots::message_extras`, first).
pub fn reply_chip(
    item: &TimelineItem,
    ctx: &SlotCx,
    window: &mut Window,
    cx: &mut App,
) -> Option<Extra> {
    let win = window.window_handle().window_id();
    remember(ctx, cx);
    let reply = item.reply.as_ref()?;
    let (state, author, text) = reply_words(ctx, reply);
    let target = reply.msg_id;
    let shown = reply.sender_user.filter(|_| state != ReplyState::Blocked);
    let mut line =
        ReplyLine::new("reply-line", author, text, state).picture(shown.and_then(|user| {
            crate::screens::avatars::user_picture(
                win,
                user,
                dilla_client::features::avatars::FetchPriority::Visible,
                cx,
            )
        }));
    let gone = |user| crate::screens::dms::names::is_gone_in(&ctx.state, ctx.channel, user);
    line = line.gone(reply.sender_user.is_some_and(gone));
    if state != ReplyState::Missing {
        line = line.on_jump(move |_, window, cx| {
            per_window(wid(window), cx).jump = Some(target);
            window.refresh();
        });
    }
    Some(Extra {
        element: tracked_box("reply-line", line).into_any_element(),
        height: reply_line::height(),
    })
}

/// A thread's reply count under its first message (`slots::message_extras`, after the reactions).
pub fn thread_count(
    item: &TimelineItem,
    ctx: &SlotCx,
    window: &mut Window,
    cx: &mut App,
) -> Option<Extra> {
    remember(ctx, cx);
    let (channel, root) = (ctx.channel?, item.msg_id?);
    let summary = ctx
        .state
        .threads
        .summary(channel, root)
        .filter(|s| s.count > 0)?;
    let label = if summary.count == 1 {
        t("thread.summary.one").to_owned()
    } else {
        tf(
            "thread.summary.other",
            &[("count", &summary.count.to_string())],
        )
    };
    let last = tf(
        "thread.summary.last",
        &[("time", &time_of(summary.last_ts, ctx.clock))],
    );
    let here = wid(window);
    let focus = per_window(here, cx)
        .chips
        .get(&root)
        .cloned()
        .unwrap_or_else(|| cx.focus_handle().tab_stop(true));
    per_window(here, cx).chips.insert(root, focus.clone());
    let opener = ctx.clone();
    let probe = focus.clone();
    let mut chip = ThreadChip::new("thread-chip", label).last(last);
    // The replies of others the reader has not read ("2 new", the activity list's count).
    if summary.unread > 0 {
        chip = chip.unread(tf(
            "activity.newCount",
            &[("n", &summary.unread.to_string())],
        ));
    }
    let chip = chip
        .focus(focus)
        .on_open(move |_, _, cx| open_thread(channel, root, &opener, cx));
    Some(Extra {
        element: tracked_focus("thread-chip", &probe, chip).into_any_element(),
        height: thread_chip::height(),
    })
}

/// This area's entries in the message toolbar and context menu: reply, and open the thread (a reply in a thread has none).
pub fn message_actions(item: &TimelineItem, ctx: &SlotCx) -> Vec<MessageAction> {
    // MessageItem.tsx: reply and thread lead to the composer, so a reader who cannot send there is not offered them, and
    // only a stored, readable message (`state ok`, a seq) can be replied to or threaded.
    let (Some(msg_id), true, true) = (
        item.msg_id,
        item.state == TimelineItemState::Ok && item.seq.is_some(),
        can_send_in(ctx),
    ) else {
        return Vec::new();
    };
    let target = (
        item.sender_user,
        reply_quote(
            &ctx.state,
            ctx.channel,
            crate::screens::dms::names::place_of(&ctx.state, ctx.channel),
            &item.body,
        ),
    );
    let reply = MessageAction {
        id: "reply".into(),
        label: "shell.message.reply",
        icon: IconName::Reply,
        area: Area::Threads,
        run: Rc::new(move |ctx, _window, cx| {
            // The bits may have changed since the menu was drawn.
            let Some(channel) = ctx.channel.filter(|_| can_send_in(ctx)) else {
                return;
            };
            set_replying(
                Some(ReplyTarget {
                    channel,
                    msg_id,
                    sender: target.0,
                    excerpt: target.1.clone(),
                }),
                ctx,
                cx,
            );
        }),
    };
    let thread = MessageAction {
        id: "thread".into(),
        label: "thread.open",
        icon: IconName::MessagesSquare,
        area: Area::Threads,
        run: Rc::new(move |ctx, _window, cx| {
            if let Some(channel) = ctx.channel.filter(|_| can_send_in(ctx)) {
                open_thread(channel, msg_id, ctx, cx);
            }
        }),
    };
    vec![reply, thread]
}

/// The "replying to" bar over the composer's box (`slots::composer_reply_bar`, first).
pub fn reply_bar(ctx: &SlotCx, _window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    remember(ctx, cx);
    let target = replying_of(ctx, cx).filter(|t| Some(t.channel) == ctx.channel)?;
    if original_gone(ctx, &target) {
        set_replying(None, ctx, cx);
        return None;
    }
    let name = reply_author(ctx, target.sender);
    let label = tf("shell.composer.replying", &[("name", &name)]);
    let cleared = ctx.clone();
    let bar = ReplyBar::new(
        "reply-bar",
        "reply-cancel",
        &label,
        &name,
        target.excerpt.clone(),
    )
    .wrap_cancel(|cancel| tracked_box("reply-cancel", cancel).into_any_element())
    .on_cancel(move |_, _, cx| set_replying(None, &cleared, cx));
    Some(
        div()
            .child(tracked_box("reply-bar", bar))
            .into_any_element(),
    )
}

/// Seasonal effects: the window draws no thread pane or list (a voice channel has no aside): they hold no ledge.
pub fn forget_ledges(window: WindowId, cx: &mut App) {
    let w = per_window(window, cx);
    let views = [
        w.pane.as_ref().map(Entity::entity_id),
        w.list_view.as_ref().map(Entity::entity_id),
    ];
    for id in views.into_iter().flatten() {
        dilla_desktop_ui::ledge::forget(window, id, cx);
    }
}

/// The thread pane (`slots::aside`): the open thread, else the channel's thread list while the header's button asked for
/// it, else `None`.
pub fn pane(_route: &Route, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let here = wid(window);
    let Some(ctx) = current(here, cx) else {
        forget_ledges(here, cx);
        return None;
    };
    let existing = per_window(here, cx).pane.clone();
    // Seasonal effects: a pane that is not drawn now holds no ledge (its view stays, cached, until it is drawn again).
    let thread_open = open_of(&ctx, cx).is_some();
    if !thread_open && let Some(view) = &existing {
        dilla_desktop_ui::ledge::forget(here, view.entity_id(), cx);
    }
    if (thread_open || !list_shown(&ctx, here, cx))
        && let Some(list) = per_window(here, cx).list_view.clone()
    {
        dilla_desktop_ui::ledge::forget(here, list.entity_id(), cx);
    }
    if open_of(&ctx, cx).is_none() {
        // A closed pane is unmounted in the web: its composer's picker starts empty the next time.
        if let Some(view) = existing {
            view.update(cx, |view, cx| view.closed(cx));
            view::forget_revealed(window, cx);
            view::forget_selection(window, cx);
        }
        if !list_shown(&ctx, here, cx) {
            return None;
        }
        let list = match per_window(here, cx).list_view.clone() {
            Some(list) => list,
            None => {
                let list = cx.new(|cx| view::ListView::new(window, cx));
                per_window(here, cx).list_view = Some(list.clone());
                list
            }
        };
        return Some(list.into_any_element());
    }
    let view = match existing {
        Some(view) => view,
        None => {
            let view = cx.new(|cx| PaneView::new(window, cx));
            per_window(here, cx).pane = Some(view.clone());
            view
        }
    };
    Some(view.into_any_element())
}

/// The pane row's copy text: [`view::thread_body`] for a stored row, the body for a pending or failed one, `None` for a note
/// row (deleted, cannot be read) and for a row with nothing to copy.
pub(crate) fn pane_copy_text(
    item: &TimelineItem,
    ctx: &SlotCx,
    thread: Option<MessageId>,
    revealed: &std::collections::HashSet<u16>,
) -> Option<String> {
    // Hidden until revealed (Jonas, 2026-12-17): a copy keeps a spoiler's `||` markers, with its text once this pane
    // revealed it and the word "spoiler" until then.
    let (kind, body, _, _) = view::row_text_spoilers(
        item,
        ctx,
        thread,
        &crate::screens::messages::mentions::SpoilerMode::Copy(revealed),
    );
    view::copyable(kind, &body).then_some(body)
}

/// The spoilers of the pane row `item` of `thread` that the pane has revealed.
pub(crate) fn pane_revealed(
    thread: Option<MessageId>,
    item: &TimelineItem,
    cx: &gpui::App,
) -> Rc<std::collections::HashSet<u16>> {
    view::revealed_of(thread, &item.key, cx)
}

/// The pane row's context menu entries (Decision D11): **Copy text** when the row has text, then the toolbar's own
/// actions ([`view::row_actions`]) in the toolbar's order, each running the code of its IconButton ([`view::mark_unread_row`],
/// [`view::edit_row`], [`view::delete_row`], `ask_moderate_remove`), and last Report. The root row has no Mark unread.
pub(crate) fn pane_entries(
    item: &TimelineItem,
    ctx: &SlotCx,
    thread: Option<MessageId>,
) -> Vec<row_menu::Entry> {
    use crate::screens::messages::actions::{self, MARK_UNREAD, MODERATE_REMOVE};
    let entry = |id: &str, label: &str, run: row_menu::Run| row_menu::Entry {
        item: actions::menu_item(id, label),
        run,
    };
    let mut out = Vec::new();
    if pane_copy_text(item, ctx, thread, &Default::default()).is_some() {
        let (item, ctx) = (item.clone(), ctx.clone());
        out.push(entry(
            actions::COPY_TEXT,
            "messages.menu.copyText",
            Rc::new(move |window, cx| {
                let revealed = pane_revealed(thread, &item, cx);
                if let Some(text) = pane_copy_text(&item, &ctx, thread, &revealed) {
                    crate::screens::messages::selection::copy_and_announce(text, window, cx);
                }
            }),
        ));
    }
    let offered = view::pane_actions(item, ctx, thread);
    let Some(channel) = ctx.channel else {
        return out;
    };
    for id in [MARK_UNREAD, "edit", "delete", MODERATE_REMOVE, "react"] {
        if !offered.contains(&id) {
            continue;
        }
        let (item, ctx) = (item.clone(), ctx.clone());
        out.push(match id {
            MARK_UNREAD => entry(
                id,
                "shell.message.markUnread",
                Rc::new(move |window, cx| {
                    if let Some(root) = thread {
                        view::mark_unread_row(&ctx, root, &item, window, cx);
                    }
                }),
            ),
            "edit" => entry(
                id,
                "shell.message.edit",
                Rc::new(move |window, cx| view::edit_row(&ctx, &item, window, cx)),
            ),
            "delete" => entry(
                id,
                "shell.message.delete",
                Rc::new(move |window, cx| view::delete_row(channel, &item, window, cx)),
            ),
            "react" => entry(
                id,
                "shell.message.react",
                Rc::new(move |window, cx| view::react_row(&ctx, &item, window, cx)),
            ),
            _ => entry(
                id,
                "shell.message.moderateRemove",
                Rc::new(move |window, cx| {
                    // The menu gave the row its focus back.
                    let row = window.focused(cx);
                    crate::screens::messages::actions::ask_moderate_remove(
                        &ctx, &item, row, window, cx,
                    )
                }),
            ),
        });
    }
    if crate::screens::messages::report::may_report(item, ctx) {
        let (item, ctx) = (item.clone(), ctx.clone());
        out.push(entry(
            actions::REPORT,
            "report.menu",
            Rc::new(move |window, cx| {
                // The menu gave the row its focus back.
                let row = window.focused(cx);
                crate::screens::messages::report::ask_report(&ctx, &item, row, window, cx);
            }),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::state::{Channel, ChannelGroupState, DeviceId, Member};
    use gpui::TestAppContext;
    use std::sync::Arc;

    /// A reply's or a thread root's excerpt, a search hit and the reply bar show nothing of a spoiler, wherever the cut or a
    /// line break falls; any other `||` stays as it was typed.
    #[test]
    fn an_excerpt_line_shows_nothing_of_a_spoiler() {
        use crate::screens::messages::mentions::excerpt_text;
        use dilla_client::features::notify::{self, EXCERPT_CHARS};
        let s = AppState::default();
        let core = |body: &str| notify::excerpt(body, EXCERPT_CHARS);
        for body in [
            "x".repeat(110) + "||secret||",
            "a || b\n||secret|| c".to_owned(),
        ] {
            assert!(!excerpt_line(&s, None, None, &core(&body)).contains("sec"));
            assert!(!excerpt_text(&s, None, None, &core(&body)).contains("sec"));
            assert!(!reply_quote(&s, None, None, &body).contains("sec"));
        }
        assert_eq!(
            excerpt_line(&s, None, None, &core("a ||b|| c")),
            "a spoiler c"
        );
        for short in ["run a || b", "`x || y`"] {
            assert_eq!(excerpt(short), short);
            assert_eq!(excerpt_line(&s, None, None, &core(short)), short);
        }
    }

    /// Review of A7, I-1: the people of a DM are not looked up in the server that was looked at before it.
    #[test]
    fn a_reply_in_a_dm_names_its_author() {
        use crate::screens::dms::names::tests::dm_from_another_server;
        let ctx = dm_from_another_server();
        let user = |n: u8| Some(UserId([n; 16]));
        assert_eq!(reply_author(&ctx, user(2)), "Mira");
        assert_eq!(reply_author(&ctx, user(1)), "Ada");
        assert_eq!(reply_author(&ctx, user(5)), "a deleted account");
    }

    /// A reply to a message of somebody this person blocked shows neither their name nor their words, as the phones do: the
    /// line reads "Blocked message". A reply to one that is gone says so, whoever wrote it.
    #[test]
    fn a_reply_to_a_blocked_persons_message_shows_neither_name_nor_words() {
        use crate::screens::dms::names::tests::dm_from_another_server;
        use dilla_client::state::messages::{Quoted, ReplyRef};
        let mut ctx = dm_from_another_server();
        let reply = ReplyRef {
            msg_id: MessageId([7; 16]),
            state: Quoted::Shown,
            sender_user: Some(UserId([2; 16])),
            excerpt: "cheap gold".into(),
            seq: Some(1),
        };
        let (state, author, text) = reply_words(&ctx, &reply);
        assert_eq!(
            (state, author.as_str(), text.as_str()),
            (ReplyState::Ok, "Mira", "cheap gold")
        );
        let mut s = (*ctx.state).clone();
        s.blocked.insert(UserId([2; 16]));
        ctx.state = Arc::new(s);
        assert_eq!(
            reply_words(&ctx, &reply),
            (
                ReplyState::Blocked,
                String::new(),
                "Blocked message".to_owned()
            )
        );
        let missing = ReplyRef {
            state: Quoted::Missing,
            ..reply
        };
        assert_eq!(reply_words(&ctx, &missing).0, ReplyState::Missing);
    }

    /// The reply quote and the reply bar show a mention as a name, an unknown one as "@unknown user".
    #[test]
    fn a_reply_quote_shows_a_mention_as_a_name() {
        let mut s = AppState::default();
        s.account.user_id = Some(UserId([0x25; 16]));
        s.account.username = "thim".into();
        let body = format!("<@{}> and <@{}>", UserId([0x25; 16]).hex(), "ee".repeat(16));
        assert_eq!(
            reply_quote(&s, None, None, &body),
            "@thim and @unknown user"
        );
    }

    #[test]
    fn an_excerpt_is_one_line_of_at_most_120_characters() {
        assert_eq!(excerpt("a\r\nb\nc"), "a  b c");
        assert_eq!(excerpt(&"x".repeat(300)).chars().count(), 120);
        assert_eq!(excerpt("åäö"), "åäö");
    }

    fn item(state: TimelineItemState, body: &str) -> TimelineItem {
        TimelineItem {
            provenance: Default::default(),
            previews: Vec::new(),
            key: "s1".into(),
            state,
            reason: String::new(),
            sender_user: Some(UserId([2; 16])),
            sender_device: Some(DeviceId([2; 16])),
            own: false,
            bot: false,
            ts: 1_794_481_700,
            body: body.into(),
            msg_id: Some(MessageId([7; 16])),
            seq: Some(1),
            edited: false,
            reply: None,
            reactions: Vec::new(),
            pinned: false,
            attachments: Vec::new(),
            mention: false,
            actions: Vec::new(),
        }
    }

    #[test]
    fn a_readable_message_offers_reply_and_thread_and_others_offer_nothing() {
        let ids = |i: &TimelineItem| {
            message_actions(i, &SlotCx::default())
                .iter()
                .map(|a| a.id.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&item(TimelineItemState::Ok, "hi")), ["reply", "thread"]);
        assert!(
            ids(&item(TimelineItemState::Pending, "hi")).is_empty(),
            "a pending message has no seq to reply to (MessageItem.tsx: ok, a msg id and a seq)"
        );
        assert!(ids(&item(TimelineItemState::Deleted, "")).is_empty());
        assert!(ids(&item(TimelineItemState::CannotRead, "")).is_empty());
        let mut unsent = item(TimelineItemState::Pending, "hi");
        unsent.msg_id = None;
        assert!(ids(&unsent).is_empty(), "no message id, nothing to name");
    }

    /// The toolbar's reply action aims the composer: the bar names the person and the excerpt, a send of the channel takes
    /// the target once, and another channel's send takes none.
    #[gpui::test]
    fn the_reply_action_aims_the_composer_once(cx: &mut TestAppContext) {
        let (community, channel, other) =
            (CommunityId([1; 16]), ChannelId([3; 16]), ChannelId([4; 16]));
        let mut state = AppState::default();
        state.members.insert(
            community,
            vec![Member {
                user_id: UserId([2; 16]),
                username: "bjorn".into(),
                display: "Björn".into(),
                kind: 0,
                role_ids: Vec::new(),
                status_msg: String::new(),
                bio: String::new(),
            }],
        );
        state.channels.push(Channel {
            id: channel,
            community_id: community,
            kind: 0,
            mode: 0,
            name: "general".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: ChannelGroupState::Active,
            private: false,
        });
        let ctx = SlotCx {
            state: Arc::new(state),
            community: Some(community),
            channel: Some(channel),
            ..SlotCx::default()
        };
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            assert!(reply_bar(&ctx, window, cx).is_none(), "no target, no bar");
            let reply = &message_actions(&item(TimelineItemState::Ok, "two\nlines"), &ctx)[0];
            (reply.run)(&ctx, window, cx);
            let target = replying_of(&ctx, cx).expect("aimed");
            assert_eq!(target.excerpt, "two lines");
            assert_eq!(target.msg_id, MessageId([7; 16]));
            assert!(reply_bar(&ctx, window, cx).is_some(), "the bar shows");
            assert_eq!(
                take_reply(&ctx, other, cx),
                None,
                "another channel takes none"
            );
            assert_eq!(take_reply(&ctx, channel, cx), Some(MessageId([7; 16])));
            assert!(reply_bar(&ctx, window, cx).is_none(), "taken once");
            assert_eq!(reply_author(&ctx, Some(UserId([2; 16]))), "Björn");
        });
    }

    fn ids_of(entries: &[row_menu::Entry]) -> Vec<String> {
        entries.iter().map(|e| e.item.id.to_string()).collect()
    }

    /// Ruling R22: a reply's menu is Copy text, then the toolbar's actions in its order (Mark unread first, no Mark unread on
    /// the root row); another person's message for a moderator offers Remove for everyone; Report is last on other
    /// people's.
    #[test]
    fn pane_entries_start_with_copy_text_then_the_toolbar_actions() {
        let root = MessageId([9; 16]);
        let mut own = item(TimelineItemState::Ok, "hello there");
        own.own = true;
        let (ctx, _) = channel_ctx(None);
        assert_eq!(
            ids_of(&pane_entries(&own, &ctx, Some(root))),
            ["copy-text", "mark-unread", "edit", "delete", "react"]
        );
        // The root row (the thread's own message) has no Mark unread.
        assert_eq!(
            ids_of(&pane_entries(&own, &ctx, Some(MessageId([7; 16])))),
            ["copy-text", "edit", "delete", "react"]
        );
        let other = item(TimelineItemState::Ok, "hello there");
        assert_eq!(
            ids_of(&pane_entries(&other, &ctx, Some(root))),
            ["copy-text", "mark-unread", "react", "report"]
        );
        // The community's owner holds every bit, manage_messages included.
        let (mut moderator, _) = channel_ctx(None);
        let mut state = (*moderator.state).clone();
        state.account.user_id = Some(UserId([5; 16]));
        state.communities.push(dilla_client::state::Community {
            id: CommunityId([1; 16]),
            name: "Midgard".into(),
            owner: UserId([5; 16]),
            policy_version: 0,
        });
        moderator.state = Arc::new(state);
        assert_eq!(
            ids_of(&pane_entries(&other, &moderator, Some(root))),
            [
                "copy-text",
                "mark-unread",
                "moderateRemove",
                "react",
                "report"
            ]
        );
        // Copy text is the row's text; a pending row offers only that.
        assert_eq!(
            pane_copy_text(&other, &ctx, Some(root), &Default::default()).as_deref(),
            Some("hello there")
        );
        let pending = item(TimelineItemState::Pending, "on its way");
        assert_eq!(
            ids_of(&pane_entries(&pending, &ctx, Some(root))),
            ["copy-text"]
        );
    }

    /// Final fixes D7 (Jonas, 2026-12-17): the pane's copy of a row takes a hidden spoiler as `||spoiler||` and a revealed
    /// one as its text with its markers.
    #[test]
    fn a_pane_copy_keeps_a_hidden_spoiler_hidden() {
        let (ctx, _) = channel_ctx(None);
        let root = Some(MessageId([9; 16]));
        let row = item(TimelineItemState::Pending, "a ||secret|| b");
        assert_eq!(
            pane_copy_text(&row, &ctx, root, &Default::default()).as_deref(),
            Some("a ||spoiler|| b")
        );
        assert_eq!(
            pane_copy_text(&row, &ctx, root, &std::collections::HashSet::from([0])).as_deref(),
            Some("a ||secret|| b")
        );
    }

    #[test]
    fn a_note_row_offers_no_copy_text() {
        let (ctx, _) = channel_ctx(None);
        let root = Some(MessageId([9; 16]));
        for state in [TimelineItemState::Deleted, TimelineItemState::CannotRead] {
            let note = item(state, "");
            assert_eq!(pane_copy_text(&note, &ctx, root, &Default::default()), None);
            assert!(pane_entries(&note, &ctx, root).is_empty());
        }
        // A stored row with no text has nothing to copy either.
        let blank = item(TimelineItemState::Ok, "  ");
        assert_eq!(
            pane_copy_text(&blank, &ctx, root, &Default::default()),
            None
        );
    }

    fn channel_ctx(bits: Option<u64>) -> (SlotCx, ChannelId) {
        let (community, channel) = (CommunityId([1; 16]), ChannelId([3; 16]));
        let mut state = AppState::default();
        state.channels.push(Channel {
            id: channel,
            community_id: community,
            kind: 0,
            mode: 0,
            name: "news".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: ChannelGroupState::Active,
            private: false,
        });
        if let Some(bits) = bits {
            state.threads.channel_bits.insert(channel, bits);
        }
        let ctx = SlotCx {
            state: Arc::new(state),
            community: Some(community),
            channel: Some(channel),
            ..SlotCx::default()
        };
        (ctx, channel)
    }

    /// MessageItem.tsx `canSend`: a read-only channel offers neither reply nor thread; unknown bits and the send bit allow.
    #[gpui::test]
    fn a_read_only_channel_offers_neither_action(cx: &mut TestAppContext) {
        use dilla_client::state::threads::SEND_MESSAGES;
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            let ids = |ctx: &SlotCx| {
                message_actions(&item(TimelineItemState::Ok, "hi"), ctx)
                    .iter()
                    .map(|a| a.id.to_string())
                    .collect::<Vec<_>>()
            };
            assert!(
                ids(&channel_ctx(Some(0)).0).is_empty(),
                "no send bit: nothing to offer"
            );
            let (allowed, _) = channel_ctx(Some(SEND_MESSAGES | 1));
            assert_eq!(ids(&allowed), ["reply", "thread"]);
            assert_eq!(
                ids(&channel_ctx(None).0),
                ["reply", "thread"],
                "unknown bits allow, as the web does"
            );
            // A menu drawn while sending was allowed does nothing once the bit is gone (re-checked when chosen).
            let reply = &message_actions(&item(TimelineItemState::Ok, "hi"), &allowed)[0];
            let (denied, _) = channel_ctx(Some(0));
            (reply.run)(&denied, window, cx);
            assert_eq!(replying_of(&denied, cx), None);
            // Escape cancels an aimed reply once.
            (reply.run)(&allowed, window, cx);
            assert!(cancel_reply(&allowed, cx));
            assert!(!cancel_reply(&allowed, cx));
        });
    }

    /// A reply bar over a message that has become unreadable drops its target and blanks the excerpt.
    #[gpui::test]
    fn the_reply_bar_drops_a_target_that_was_deleted(cx: &mut TestAppContext) {
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            let (ctx, channel) = channel_ctx(None);
            let mut readable_state = (*ctx.state).clone();
            readable_state.timelines.insert(
                channel,
                dilla_client::state::Timeline {
                    channel_id: channel,
                    group: ChannelGroupState::Active,
                    items: vec![item(TimelineItemState::Ok, "secret words")],
                    has_earlier: false,
                },
            );
            let ctx = SlotCx {
                state: Arc::new(readable_state.clone()),
                ..ctx
            };
            let reply = &message_actions(&item(TimelineItemState::Ok, "secret words"), &ctx)[0];
            (reply.run)(&ctx, window, cx);
            assert!(reply_bar(&ctx, window, cx).is_some());
            // The original is deleted: the bar goes, the target with it, and no send names it.
            let mut gone = readable_state;
            gone.timelines.get_mut(&channel).unwrap().items[0].state = TimelineItemState::Deleted;
            let ctx = SlotCx {
                state: Arc::new(gone),
                ..ctx
            };
            assert!(reply_bar(&ctx, window, cx).is_none());
            assert_eq!(replying_of(&ctx, cx), None, "the target was dropped");
            let target = ReplyTarget {
                channel,
                msg_id: MessageId([7; 16]),
                sender: None,
                excerpt: "secret words".into(),
            };
            set_replying(Some(target), &ctx, cx);
            assert_eq!(
                take_reply(&ctx, channel, cx),
                None,
                "a send is not a reply to a deleted message"
            );
        });
    }

    struct Blank;
    impl gpui::Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div()
        }
    }

    /// A window with a thread open in a channel whose only other member is "mira": its pane, the view it draws, the thread,
    /// her id, and what the pane sends.
    #[allow(clippy::type_complexity)]
    fn mira_pane(
        cx: &mut TestAppContext,
    ) -> (
        gpui::WindowHandle<Blank>,
        Entity<view::PaneView>,
        SlotCx,
        OpenThread,
        UserId,
        Rc<std::cell::RefCell<Vec<String>>>,
        gpui::Subscription,
    ) {
        use dilla_client::state::threads::SEND_MESSAGES;
        cx.update(crate::install);
        let (mut open_ctx, channel) = channel_ctx(Some(SEND_MESSAGES | 1));
        let mira = UserId([9; 16]);
        let community = open_ctx.community.expect("a server");
        let mut state = (*open_ctx.state).clone();
        state.members.insert(
            community,
            vec![Member {
                user_id: mira,
                username: "mira".into(),
                display: String::new(),
                kind: 0,
                role_ids: Vec::new(),
                status_msg: String::new(),
                bio: String::new(),
            }],
        );
        open_ctx.state = std::sync::Arc::new(state);
        let root = MessageId([7; 16]);
        let a = cx.add_window(|_, _| Blank);
        a.update(cx, |_, window, cx| {
            open_thread(channel, root, &open_ctx, cx);
            sync(&open_ctx, window, cx);
            pane(&Route::Root, window, cx).expect("the thread is open");
        })
        .unwrap();
        let id = a.window_id();
        let pane_a = a
            .update(cx, |_, _, cx| {
                ui(cx).windows.get(&id).unwrap().pane.clone().unwrap()
            })
            .unwrap();
        let sent = Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = sent.clone();
        let keep = cx.update(|cx| {
            cx.subscribe(&pane_a, move |_, e: &view::Sent, _| {
                log.borrow_mut().push(e.1.clone())
            })
        });
        (
            a,
            pane_a,
            open_ctx,
            OpenThread { channel, root },
            mira,
            sent,
            keep,
        )
    }

    /// A name typed in the thread's composer is posted as its mention token, as the channel's composer posts it.
    #[gpui::test]
    fn the_thread_composer_posts_mentions_as_tokens(cx: &mut TestAppContext) {
        use gpui_component::input::InputEvent;
        let (a, pane_a, _, _, mira, sent, _keep) = mira_pane(cx);
        a.update(cx, |_, window, cx| {
            pane_a.read(cx).input().update(cx, |s, cx| {
                s.set_value("hej @mira", window, cx);
                cx.emit(InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                });
            });
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(sent.borrow().as_slice(), [format!("hej <@{}>", mira.hex())]);
    }

    /// A member picked from the thread's list, with Enter or with Tab, reads `@mira ` in the field and is posted as her
    /// token; the send then leaves the list free to open for the next reply's `@` (the closed `@` of the pick is forgotten).
    #[gpui::test]
    fn a_picked_member_is_posted_as_a_token_and_the_list_opens_again(cx: &mut TestAppContext) {
        use gpui_component::input::InputEvent;
        let (a, pane_a, ctx, open, mira, sent, _keep) = mira_pane(cx);
        let lines = |cx: &mut TestAppContext| {
            a.update(cx, |_, window, cx| {
                pane_a.update(cx, |p, cx| p.mention_lines(&ctx, open, window, cx).len())
            })
            .unwrap()
        };
        let value = |cx: &mut TestAppContext| {
            a.update(cx, |_, _, cx| {
                pane_a.read(cx).input().read(cx).value().to_string()
            })
            .unwrap()
        };
        let set = |cx: &mut TestAppContext, text: &'static str| {
            a.update(cx, |_, window, cx| {
                pane_a.read(cx).input().update(cx, |s, cx| {
                    s.set_value(text, window, cx);
                    // The caret follows the typing, at the end of the one line.
                    s.set_cursor_position(
                        gpui_component::input::Position {
                            line: 0,
                            character: text.chars().count() as u32,
                        },
                        window,
                        cx,
                    );
                });
            })
            .unwrap();
        };
        let enter = |cx: &mut TestAppContext| {
            a.update(cx, |_, _, cx| {
                pane_a.read(cx).input().update(cx, |_, cx| {
                    cx.emit(InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    })
                });
            })
            .unwrap();
            cx.run_until_parked();
        };
        // Enter picks the open list's line, and a second Enter sends it as her token.
        set(cx, "hej @mi");
        assert_eq!(lines(cx), 1, "the list is open");
        enter(cx);
        assert_eq!(value(cx), "hej @mira ", "Enter picks");
        assert!(sent.borrow().is_empty(), "the pick sent nothing");
        enter(cx);
        assert_eq!(
            sent.borrow().as_slice(),
            [format!("hej <@{}> ", mira.hex())]
        );
        // The next reply's `@` opens the list again.
        set(cx, "hej @mi");
        assert_eq!(lines(cx), 1, "the list opens after the send");
        // Tab picks as well.
        let tabbed = a
            .update(cx, |_, window, cx| {
                pane_a.update(cx, |p, cx| p.mention_nav("tab", window, cx))
            })
            .unwrap();
        assert!(tabbed);
        assert_eq!(value(cx), "hej @mira ", "Tab picks");
    }

    /// Review C2: each window's thread pane reads and sends through its own shell's view. Window A (may send) drawn
    /// first and window B (read-only) last: Enter in A's pane still sends, under A's view; Enter in B's is refused.
    #[gpui::test]
    fn each_window_s_thread_pane_sends_through_its_own_view(cx: &mut TestAppContext) {
        use dilla_client::state::threads::SEND_MESSAGES;
        use gpui_component::input::InputEvent;
        let (allowed, channel) = channel_ctx(Some(SEND_MESSAGES | 1));
        let (read_only, _) = channel_ctx(Some(0));
        let root = MessageId([7; 16]);
        let a = cx.add_window(|_, _| Blank);
        let b = cx.add_window(|_, _| Blank);
        let draw = |ctx: &SlotCx, window: &mut Window, cx: &mut App| {
            sync(ctx, window, cx);
            pane(&Route::Root, window, cx).expect("the thread is open");
        };
        a.update(cx, |_, window, cx| {
            open_thread(channel, root, &allowed, cx);
            draw(&allowed, window, cx);
        })
        .unwrap();
        b.update(cx, |_, window, cx| draw(&read_only, window, cx))
            .unwrap();
        let sent = Rc::new(std::cell::RefCell::new(Vec::new()));
        let press = |handle: gpui::WindowHandle<Blank>, cx: &mut TestAppContext| {
            let id = handle.window_id();
            handle
                .update(cx, |_, window, cx| {
                    let pane = ui(cx).windows.get(&id).unwrap().pane.clone().unwrap();
                    let input = pane.read(cx).input();
                    input.update(cx, |s, cx| {
                        s.set_value("hello", window, cx);
                        cx.emit(InputEvent::PressEnter {
                            secondary: false,
                            shift: false,
                        });
                    });
                    pane
                })
                .unwrap()
        };
        let pane_a = press(a, cx);
        let log = sent.clone();
        let _keep = cx.update(|cx| {
            cx.subscribe(&pane_a, move |_, e: &view::Sent, _| {
                log.borrow_mut().push(e.1.clone())
            })
        });
        // The subscription is made after the first press: press again, now observed.
        press(a, cx);
        cx.run_until_parked();
        assert_eq!(
            sent.borrow().as_slice(),
            ["hello"],
            "A's pane sends under A's view, not B's (drawn last)"
        );
        let pane_b = press(b, cx);
        let log_b = Rc::new(std::cell::RefCell::new(0));
        let count = log_b.clone();
        let _keep_b = cx.update(|cx| {
            cx.subscribe(&pane_b, move |_, _: &view::Sent, _| {
                *count.borrow_mut() += 1
            })
        });
        press(b, cx);
        cx.run_until_parked();
        assert_eq!(*log_b.borrow(), 0, "B's read-only view refuses the send");
    }

    /// Draws the thread pane of its window under its view, as the shell's aside does.
    struct PaneHost(SlotCx);
    impl gpui::Render for PaneHost {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            sync(&self.0, window, cx);
            gpui::Styled::size_full(div()).children(pane(&Route::Root, window, cx))
        }
    }

    /// Task 2c fix round 1: a thread reply into a conversation the trust gate holds (a member whose identity changed) is
    /// paused as the channel's composer is: the paused line under the box with the gate's reason, and Enter sends nothing.
    /// The control: the same pane with the gate lifted sends the reply.
    #[gpui::test]
    fn a_changed_member_pauses_the_thread_reply(cx: &mut TestAppContext) {
        use dilla_client::state::threads::SEND_MESSAGES;
        use dilla_client::state::trust::{SendBlock, TrustBlock, TrustSummary};
        use gpui_component::input::InputEvent;
        cx.update(crate::install);
        let (open_ctx, channel) = channel_ctx(Some(SEND_MESSAGES | 1));
        let (me, mira) = (UserId([8; 16]), UserId([9; 16]));
        let member = |user_id| Member {
            user_id,
            username: "m".into(),
            display: String::new(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        };
        let mut held = (*open_ctx.state).clone();
        held.account.user_id = Some(me);
        held.members
            .insert(CommunityId([1; 16]), vec![member(me), member(mira)]);
        held.trust.loaded = true;
        held.trust.contacts.push(TrustSummary {
            user_id: mira,
            name: "Mira".into(),
            shared: true,
            umk: "aa".repeat(32),
            first_seen: 1,
            verified: false,
            changed_umk: Some("bb".repeat(32)),
            unlisted: false,
            removed_in: Vec::new(),
            blocked: None,
        });
        held.trust.send_blocks.insert(
            channel,
            SendBlock {
                code: TrustBlock::UmkChanged,
                own: false,
            },
        );
        assert_eq!(
            view::thread_block(&held, channel, 0),
            Some(view::ThreadBlock::Composer(
                crate::screens::messages::composing::Blocked::Trust("privacy.changed")
            ))
        );
        let held_ctx = SlotCx {
            state: Arc::new(held),
            ..open_ctx.clone()
        };
        let root = MessageId([7; 16]);
        let host_ctx = held_ctx.clone();
        let (host, vcx) = cx.add_window_view(move |_, _| PaneHost(host_ctx));
        let wid = vcx.update(|window, cx| {
            open_thread(channel, root, &held_ctx, cx);
            window.refresh();
            window.window_handle().window_id()
        });
        let draw = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        draw(vcx);
        assert!(
            vcx.debug_bounds("thread-composer-paused").is_some(),
            "the paused line is drawn"
        );
        let pane_view = vcx.update(|_, cx| ui(cx).windows.get(&wid).unwrap().pane.clone().unwrap());
        let sent = Rc::new(std::cell::Cell::new(0));
        let count = sent.clone();
        let _keep = vcx.update(|_, cx| {
            cx.subscribe(&pane_view, move |_, _: &view::Sent, _| {
                count.set(count.get() + 1)
            })
        });
        let press = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| {
                let input = pane_view.read(cx).input();
                input.update(cx, |s, cx| {
                    s.set_value("hello", window, cx);
                    cx.emit(InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    });
                });
            });
            vcx.run_until_parked();
        };
        press(vcx);
        assert_eq!(sent.get(), 0, "Enter sends nothing while the gate holds");
        // The control: the gate lifted, the same Enter sends.
        host.update(vcx, |h, _| h.0 = open_ctx.clone());
        draw(vcx);
        assert!(vcx.debug_bounds("thread-composer-paused").is_none());
        press(vcx);
        assert_eq!(sent.get(), 1, "the open pane sends the reply");
    }

    /// Review N4: a thread chip's focus handle is its window's. The same thread drawn in two windows (two accounts on one
    /// server) has a chip in each, and a closing pane in A gives focus back to A's chip, never B's.
    #[gpui::test]
    fn each_window_keeps_its_own_thread_chips(cx: &mut TestAppContext) {
        use dilla_client::state::threads::ThreadSummary;
        let (ctx, channel) = channel_ctx(None);
        let root = MessageId([7; 16]);
        let mut state = (*ctx.state).clone();
        state.threads.summaries.insert(
            channel,
            std::iter::once((
                root,
                ThreadSummary {
                    count: 2,
                    last_ts: 1,
                    unread: 0,
                    mentions: 0,
                },
            ))
            .collect(),
        );
        let ctx = SlotCx {
            state: Arc::new(state),
            ..ctx
        };
        let a = cx.add_window(|_, _| Blank);
        let b = cx.add_window(|_, _| Blank);
        for w in [a, b] {
            w.update(cx, |_, window, cx| {
                thread_count(&item(TimelineItemState::Ok, "root"), &ctx, window, cx)
                    .expect("the chip draws");
            })
            .unwrap();
        }
        let chip = |w: gpui::WindowHandle<Blank>, cx: &mut TestAppContext| {
            let id = w.window_id();
            cx.update(|cx| {
                ui(cx)
                    .windows
                    .get(&id)
                    .and_then(|p| p.chips.get(&root).cloned())
            })
            .expect("a chip handle")
        };
        assert_ne!(chip(a, cx), chip(b, cx), "each window has its own chip");
    }

    /// A window with the list open and focus requests pending, as the header button leaves it.
    fn listing(window: WindowId, channel: ChannelId, cx: &mut App) {
        let w = per_window(window, cx);
        w.list = Some(channel);
        w.via_list = Some(MessageId([5; 16]));
        w.list_focus = Some(MessageId([5; 16]));
        w.list_focus_first = true;
        w.pane_focus = true;
    }

    fn quiet(window: WindowId, cx: &mut App) -> bool {
        let w = per_window(window, cx);
        w.list.is_none()
            && w.via_list.is_none()
            && w.list_focus.is_none()
            && !w.list_focus_first
            && !w.pane_focus
    }

    /// Moving to another channel closes the list (it belongs to the channel it listed) and drops the focus the list and its
    /// thread were still to take, so the next list does not start with a stale request.
    #[gpui::test]
    fn a_channel_change_closes_the_list_and_forgets_its_focus(cx: &mut TestAppContext) {
        let (ctx, x) = channel_ctx(None);
        let other = SlotCx {
            channel: Some(ChannelId([9; 16])),
            ..ctx.clone()
        };
        let w = cx.add_window(|_, _| Blank);
        w.update(cx, |_, window, cx| {
            sync(&ctx, window, cx);
            let id = wid(window);
            listing(id, x, cx);
            assert!(list_shown(&ctx, id, cx));
            sync(&other, window, cx);
            assert!(quiet(id, cx), "list and focus requests are gone");
            assert!(!is_open(&other, id, cx));
        })
        .unwrap();
    }

    /// Closing the aside (the Members button, Escape, the header button) forgets the pending focus with the list.
    #[gpui::test]
    fn closing_the_aside_forgets_the_pending_focus(cx: &mut TestAppContext) {
        let (ctx, x) = channel_ctx(None);
        let w = cx.add_window(|_, _| Blank);
        w.update(cx, |_, window, cx| {
            sync(&ctx, window, cx);
            let id = wid(window);
            listing(id, x, cx);
            close_aside(window, cx);
            assert!(quiet(id, cx));
        })
        .unwrap();
    }

    /// Opening a thread (a chip, a hit) clears the list of this channel's windows only: another window of the same client
    /// on another channel keeps its list.
    #[gpui::test]
    fn opening_a_thread_leaves_another_channels_window_its_list(cx: &mut TestAppContext) {
        let (ctx_x, x) = channel_ctx(None);
        let y = ChannelId([9; 16]);
        let ctx_y = SlotCx {
            channel: Some(y),
            ..ctx_x.clone()
        };
        let a = cx.add_window(|_, _| Blank);
        let b = cx.add_window(|_, _| Blank);
        a.update(cx, |_, window, cx| sync(&ctx_x, window, cx))
            .unwrap();
        b.update(cx, |_, window, cx| sync(&ctx_y, window, cx))
            .unwrap();
        cx.update(|cx| {
            listing(a.window_id(), x, cx);
            listing(b.window_id(), y, cx);
            open_thread(x, MessageId([7; 16]), &ctx_x, cx);
            assert!(
                quiet(a.window_id(), cx),
                "the channel's own window gives way"
            );
            assert_eq!(
                per_window(b.window_id(), cx).list,
                Some(y),
                "the other keeps its list"
            );
        });
    }

    /// Task 28 item 12 (ThreadView.tsx's MessageItem rows): an own, stored message of the thread offers Edit and Delete;
    /// another's, or one not stored yet, offers neither.
    #[test]
    fn an_own_thread_message_offers_edit_and_delete() {
        let mut own = item(TimelineItemState::Ok, "mine");
        own.own = true;
        assert_eq!(
            view::row_actions(&own, None, None),
            ["edit", "delete", "mark-unread", "react"]
        );
        // Mark unread is on every stored message, another's included.
        assert_eq!(
            view::row_actions(&item(TimelineItemState::Ok, "theirs"), None, None),
            ["mark-unread", "react"]
        );
        let mut pending = own.clone();
        pending.state = TimelineItemState::Pending;
        pending.seq = None;
        assert!(view::row_actions(&pending, None, None).is_empty());
    }

    /// Review A M4 (ThreadView.tsx offers MessageItem's `moderateRemove`): another person's stored thread message offers
    /// Remove for everyone to a reader whose known channel bits hold manage_messages; unknown bits, or bits without it,
    /// offer nothing, and an own message is edited and deleted instead.
    #[test]
    fn another_s_thread_message_offers_remove_for_everyone_to_a_moderator() {
        let manage = u64::from(dilla_client::features::roles::perm::MANAGE_MESSAGES);
        let theirs = item(TimelineItemState::Ok, "theirs");
        assert_eq!(
            view::row_actions(&theirs, None, Some(manage)),
            ["moderateRemove", "mark-unread", "react"]
        );
        assert_eq!(
            view::row_actions(&theirs, None, None),
            ["mark-unread", "react"],
            "unknown bits"
        );
        assert_eq!(
            view::row_actions(&theirs, None, Some(0)),
            ["mark-unread", "react"]
        );
        let mut own = theirs.clone();
        own.own = true;
        assert_eq!(
            view::row_actions(&own, None, Some(manage)),
            ["edit", "delete", "mark-unread", "react"]
        );
    }

    /// Who looks at the pane of [`open_pane`]: the server's owner.
    const PANE_ME: UserId = UserId([5; 16]);

    /// A reply for [`open_pane`]: [`PANE_ME`]'s own, or another person's.
    fn pane_reply(key: &str, msg: u8, seq: u64, own: bool) -> TimelineItem {
        let mut i = item(TimelineItemState::Ok, "a reply");
        i.key = key.into();
        i.msg_id = Some(MessageId([msg; 16]));
        i.seq = Some(seq);
        i.own = own;
        i.sender_user = Some(if own { PANE_ME } else { UserId([6; 16]) });
        i
    }

    /// The drawn shell with a thread of `replies` open in its pane.
    fn open_pane(
        cx: &mut TestAppContext,
        replies: Vec<TimelineItem>,
    ) -> &mut gpui::VisualTestContext {
        use crate::screens::shell::{Clock, ShellView};
        cx.update(crate::install);
        let me = PANE_ME;
        let channel = ChannelId([2; 16]);
        let root = MessageId([7; 16]);
        let mut s = dilla_client::state::AppState::default();
        // The owner: the viewer's bits are known and hold manage_messages.
        s.communities.push(dilla_client::state::Community {
            id: CommunityId([1; 16]),
            name: "Midgard".into(),
            owner: me,
            policy_version: 0,
        });
        s.channels = vec![Channel {
            id: channel,
            community_id: CommunityId([1; 16]),
            kind: 0,
            mode: 0,
            name: "general".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: ChannelGroupState::Active,
            private: false,
        }];
        s.account.user_id = Some(me);
        s.threads.threads.insert(
            root,
            dilla_client::state::threads::ThreadData {
                channel,
                root: None,
                count: replies.len() as u32,
                replies,
                has_earlier: false,
            },
        );
        let state = Arc::new(s);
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
        let here = vcx.update(|window, _| wid(window));
        let ctx = vcx
            .update(|_, cx| current(here, cx))
            .expect("the shell gave the threads area its context");
        vcx.update(|_, cx| open_thread(channel, root, &ctx, cx));
        vcx.run_until_parked();
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        assert!(
            vcx.debug_bounds("thread-close").is_some(),
            "the pane is drawn"
        );
        vcx
    }

    /// A reply that came back from the backup says so in its name, as in the log; for the eye one line stands where that
    /// ends, or over the thread when all that the pane holds came back.
    #[gpui::test]
    fn the_thread_pane_marks_what_was_restored(cx: &mut TestAppContext) {
        use crate::screens::messages::removal::tests::says;
        let title = crate::strings::t("archive.restored.title");
        let up_to = crate::strings::t("archive.restored.upTo");
        for (live, line, not) in [(true, up_to, title), (false, title, up_to)] {
            let mut replies = vec![
                pane_reply("s2", 8, 2, true),
                pane_reply("s3", 9, 3, false),
                pane_reply("s4", 10, 4, false),
            ];
            for (n, reply) in replies.iter_mut().enumerate() {
                if n < 2 || !live {
                    reply.provenance = dilla_client::state::Provenance::Archive;
                }
            }
            let vcx = open_pane(cx, replies);
            let said = says(vcx);
            let named = said.iter().filter(|s| s.ends_with(": a reply (restored)"));
            assert_eq!(named.count(), if live { 2 } else { 3 }, "{said:?}");
            assert_eq!(said.iter().filter(|s| *s == line).count(), 1, "{said:?}");
            assert!(!said.iter().any(|s| s == not));
            let row = if live {
                "thread-row-s4"
            } else {
                "thread-row-s2"
            };
            let line = vcx.debug_bounds("thread-restored").expect("the line");
            let row = vcx.debug_bounds(row).expect("the row under it");
            let gap = row.top() - line.bottom();
            assert!(
                gap >= gpui::Pixels::from(0.0) && gap <= gpui::Pixels::from(12.0),
                "{gap:?}"
            );
        }
    }

    /// Replies that another member shared have one line over them and one where they end. Each reply says so in its name, so
    /// the lines are for the eye only.
    #[gpui::test]
    fn the_thread_pane_marks_what_was_shared(cx: &mut TestAppContext) {
        use crate::screens::messages::removal::tests::says;
        let mut replies: Vec<_> = (2..7)
            .map(|n| pane_reply(&format!("s{n}"), n + 6, u64::from(n), false))
            .collect();
        for reply in &mut replies[1..3] {
            reply.provenance = dilla_client::state::Provenance::Shared { by: None };
        }
        let vcx = open_pane(cx, replies);
        let said = says(vcx);
        let by = "hared by a former member";
        let named = said
            .iter()
            .filter(|s| s.ends_with(&format!(": a reply (S{by})")));
        assert_eq!(named.count(), 2, "{said:?}");
        let lines = said
            .iter()
            .filter(|s| s.contains(by) && !s.contains("a reply"));
        assert_eq!(lines.count(), 0, "{said:?}");
        for (line, row) in [
            ("thread-shared", "thread-row-s3"),
            ("thread-shared-end", "thread-row-s5"),
        ] {
            let line = vcx.debug_bounds(line).expect("the line");
            let row = vcx.debug_bounds(row).expect("the row under it");
            let gap = row.top() - line.bottom();
            assert!(
                gap >= gpui::Pixels::from(0.0) && gap <= gpui::Pixels::from(12.0),
                "{gap:?}"
            );
        }
    }

    /// Review HL item 12 (weak test) and A M4, driven through the drawn pane as a person does: hovering a row shows its
    /// toolbar; the own reply's Edit opens the messages area's editor on it and its Delete asks through the delete dialog;
    /// another person's reply offers a moderator Remove for everyone, which opens the moderation dialog on it.
    #[gpui::test]
    fn the_thread_pane_s_toolbar_acts_through_the_drawn_rows(cx: &mut TestAppContext) {
        let replies = vec![pane_reply("s2", 8, 2, true), pane_reply("s3", 9, 3, false)];
        let vcx = open_pane(cx, replies);
        let press =
            |vcx: &mut gpui::VisualTestContext, row: &'static str, selector: &'static str| {
                // The toolbar shows on hover only: the row is hovered first, then the button is clicked.
                assert!(
                    vcx.debug_bounds(selector).is_none(),
                    "{selector} is hidden until its row is hovered"
                );
                let row = vcx
                    .debug_bounds(row)
                    .unwrap_or_else(|| panic!("{row} is drawn"));
                vcx.simulate_mouse_move(row.center(), None, gpui::Modifiers::none());
                vcx.run_until_parked();
                vcx.update(|window, _| window.refresh());
                vcx.run_until_parked();
                let at = vcx
                    .debug_bounds(selector)
                    .unwrap_or_else(|| panic!("{selector} shows on hover"))
                    .center();
                vcx.simulate_click(at, gpui::Modifiers::none());
                vcx.run_until_parked();
                // The pointer leaves for the window's corner, so the next row's toolbar starts hidden.
                vcx.simulate_mouse_move(
                    gpui::point(gpui::Pixels::from(1.0f32), gpui::Pixels::from(1.0f32)),
                    None,
                    gpui::Modifiers::none(),
                );
                vcx.run_until_parked();
                vcx.update(|window, _| window.refresh());
                vcx.run_until_parked();
            };
        let ui = vcx
            .update(|window, cx| crate::screens::messages::ui::handle(window, cx))
            .expect("the messages area's ui");
        press(vcx, "thread-row-s2", "thread-edit-s2");
        assert_eq!(
            ui.read_with(vcx, |u, _| u.editing.keys().next().cloned()),
            Some("s2".to_owned()),
            "Edit opens the editor on the own reply"
        );
        vcx.update(|_, cx| ui.update(cx, |u, cx| u.cancel_edit("s2", cx)));
        vcx.run_until_parked();
        press(vcx, "thread-row-s2", "thread-delete-s2");
        assert!(
            ui.read_with(vcx, |u, _| u
                .deleting
                .is_some_and(|d| d.msg == MessageId([8; 16]))),
            "Delete asks through the delete dialog"
        );
        assert!(
            vcx.debug_bounds("thread-edit-s3").is_none(),
            "another's reply has no Edit"
        );
        vcx.update(|_, cx| ui.update(cx, |u, cx| u.cancel_delete(cx)));
        vcx.run_until_parked();
        press(vcx, "thread-row-s3", "thread-moderate-s3");
        assert!(
            ui.read_with(vcx, |u, _| u.moderating.is_some()),
            "Remove for everyone opens the moderation dialog"
        );
    }

    /// Moderation Task 5 fix round 1, I2: a reply shows the change that waits for it ("saving…") or was refused ("not
    /// saved", with retry and discard) on the log's own line, inside its row; a reply that was not sent offers both too.
    #[gpui::test]
    fn the_thread_pane_says_what_waits_and_what_was_refused(cx: &mut TestAppContext) {
        let with = |key: &str, msg: u8, kind: u8, failed: bool| {
            let mut i = pane_reply(key, msg, u64::from(msg), true);
            i.actions = vec![dilla_client::state::PendingAction {
                msg_id: MessageId([msg + 100; 16]),
                kind,
                failed,
                reason: if failed { "E_FORBIDDEN" } else { "" }.into(),
            }];
            i
        };
        let mut unsent = pane_reply("o6", 6, 6, true);
        unsent.state = TimelineItemState::Failed;
        unsent.reason = "E_FORBIDDEN".into();
        unsent.seq = None;
        let vcx = open_pane(
            cx,
            vec![
                pane_reply("s1", 1, 1, true),
                with("s2", 2, 1, true),
                with("s3", 3, 1, false),
                with("s4", 4, 2, false),
                with("s5", 5, 3, false),
                unsent,
            ],
        );
        assert!(vcx.debug_bounds("msg-pending-s1").is_none());
        for (row, line) in [
            ("thread-row-s2", "msg-pending-s2"),
            ("thread-row-s3", "msg-pending-s3"),
            ("thread-row-s4", "msg-pending-s4"),
            ("thread-row-s5", "msg-pending-s5"),
            ("thread-row-s2", "msg-pending-retry-s2"),
            ("thread-row-s2", "msg-pending-discard-s2"),
            ("thread-row-o6", "msg-retry-o6"),
            ("thread-row-o6", "msg-discard-o6"),
        ] {
            let drawn = vcx.debug_bounds(line);
            let drawn = drawn.unwrap_or_else(|| panic!("{line} is drawn"));
            let row = vcx.debug_bounds(row).expect("its row");
            assert!(
                row.top() < drawn.top() && drawn.bottom() <= row.bottom(),
                "{line} is inside its row: {drawn:?} {row:?}"
            );
            assert!(drawn.right() <= row.right(), "{line} fits the pane");
        }
        for waiting in [
            "msg-pending-retry-s3",
            "msg-pending-discard-s4",
            "msg-pending-discard-s5",
        ] {
            assert!(vcx.debug_bounds(waiting).is_none(), "{waiting}");
        }
    }

    /// The pane's divider goes by the person: their reply from another device is not new to them.
    #[test]
    fn my_reply_from_another_device_is_not_unread_in_the_pane() {
        use dilla_client::state::{AppState, DividerKey, threads::OpenThread};
        let (channel, root) = (ChannelId([2; 16]), MessageId([7; 16]));
        let mut mine = pane_reply("s2", 8, 2, true);
        mine.own = false;
        let mut s = AppState::default();
        s.account.user_id = Some(PANE_ME);
        let thread = Some(root);
        s.dividers.insert(DividerKey { channel, thread }, 1);
        s.threads.threads.insert(
            root,
            dilla_client::state::threads::ThreadData {
                channel,
                root: None,
                replies: vec![mine, pane_reply("s3", 9, 3, false)],
                has_earlier: false,
                count: 2,
            },
        );
        let at = view::unread_of(&s, OpenThread { channel, root });
        assert_eq!(at, crate::screens::timeline::UnreadAt::Row(1));
    }

    /// Task 28 item 12: the thread pane's Edit opens the messages area's editor on that message, and its Delete asks
    /// first, through the messages area's dialog (one delete dialog per window, as the web's).
    #[gpui::test]
    fn the_thread_pane_edits_and_deletes_through_the_messages_area(cx: &mut TestAppContext) {
        let channel = ChannelId([3; 16]);
        let mut own = item(TimelineItemState::Ok, "mine");
        own.own = true;
        let w = cx.add_window(|_, _| Blank);
        let ui = w
            .update(cx, |_, window, cx| {
                crate::screens::messages::ui::ui_for_test(window.window_handle().window_id(), cx)
            })
            .unwrap();
        let ctx = SlotCx {
            channel: Some(channel),
            ..SlotCx::default()
        };
        w.update(cx, |_, window, cx| view::edit_row(&ctx, &own, window, cx))
            .unwrap();
        assert_eq!(
            ui.read_with(cx, |u, _| u.editing.keys().next().cloned()),
            Some(own.key.clone())
        );
        w.update(cx, |_, window, cx| {
            view::delete_row(channel, &own, window, cx)
        })
        .unwrap();
        assert!(ui.read_with(cx, |u, _| {
            u.deleting
                .is_some_and(|d| d.channel == channel && Some(d.msg) == own.msg_id)
        }));
    }

    /// Task 36c fix round 2: the entrances' wiring, driven through the drawn shell. The channel's log mounts and enters its
    /// rows (the private result among them, as a `.d-message-row`); a voice stage that takes its place unmounts it, so it
    /// enters again when the stage goes; an open thread's pane enters its replies with the log's fade and rise on top (the
    /// first reply is 8px down for its own entrance and 6px for the log's), and its closing unmounts the pane's log.
    #[gpui::test]
    fn the_logs_enter_and_unmount_through_the_drawn_shell(cx: &mut TestAppContext) {
        use crate::screens::shell::{Clock, ShellView};
        use dilla_client::state::bot::{Conversation, PrivateResult, ResultProvider, ResultStatus};
        cx.update(crate::install);
        cx.update(|cx| cx.set_reduce_motion(false));
        let me = UserId([5; 16]);
        let (text, voice) = (ChannelId([2; 16]), ChannelId([3; 16]));
        let root = MessageId([7; 16]);
        let community = CommunityId([1; 16]);
        let mut s = dilla_client::state::AppState::default();
        s.communities.push(dilla_client::state::Community {
            id: community,
            name: "Midgard".into(),
            owner: me,
            policy_version: 0,
        });
        let channel = |id: ChannelId, kind: u8, name: &str| Channel {
            id,
            community_id: community,
            kind,
            mode: 0,
            name: name.into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: ChannelGroupState::Active,
            private: false,
        };
        s.channels = vec![channel(text, 0, "general"), channel(voice, 1, "lounge")];
        s.account.user_id = Some(me);
        let post = |key: &str, msg: u8, seq: u64| {
            let mut i = item(TimelineItemState::Ok, "hello");
            i.key = key.into();
            i.msg_id = Some(MessageId([msg; 16]));
            i.seq = Some(seq);
            i
        };
        s.timelines.insert(
            text,
            dilla_client::state::Timeline {
                channel_id: text,
                group: ChannelGroupState::Active,
                items: vec![post("s1", 1, 1), post("s2", 2, 2)],
                has_earlier: false,
            },
        );
        s.threads.threads.insert(
            root,
            dilla_client::state::threads::ThreadData {
                channel: text,
                root: None,
                replies: vec![post("t1", 11, 3), post("t2", 12, 4)],
                has_earlier: false,
                count: 2,
            },
        );
        let result = |id: u64| PrivateResult {
            id,
            at: id,
            status: ResultStatus::Success,
            text: "rolled".into(),
            provider: ResultProvider::Builtin,
            hold: false,
            settled_at: None,
        };
        s.bot.private_results.insert(
            Conversation {
                channel: text,
                thread: None,
            },
            vec![result(1)],
        );
        s.bot.private_results.insert(
            Conversation {
                channel: text,
                thread: Some(root),
            },
            vec![result(2)],
        );
        let state = Arc::new(s);
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
            ShellView::new(
                state,
                None,
                Some(text),
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        let frame = |vcx: &mut gpui::VisualTestContext| {
            vcx.run_until_parked();
            vcx.update(|window, _| window.refresh());
            vcx.run_until_parked();
        };
        let wait = |vcx: &mut gpui::VisualTestContext, ms: u64| {
            vcx.executor()
                .advance_clock(std::time::Duration::from_millis(ms));
            frame(vcx);
        };
        frame(vcx);
        let ui = vcx
            .update(|window, cx| crate::screens::messages::ui::handle(window, cx))
            .expect("the messages area's ui");
        let now =
            |vcx: &mut gpui::VisualTestContext| vcx.update(|_, cx| cx.background_executor().now());
        // The channel's log entered its rows, and the private result is one of them (it counts in the stagger).
        let t = now(vcx);
        assert!(ui.read_with(vcx, |u, _| u.log.of("s1", t).is_some()));
        assert!(
            ui.read_with(vcx, |u, _| u.log.of("private-0", t).is_some()),
            "a private result is a row of the log's entrances"
        );
        // A stage takes the log's place: the log is unmounted, and enters afresh when the channel is shown again.
        wait(vcx, 5000);
        shell.update(vcx, |s, cx| s.select(voice, cx));
        frame(vcx);
        assert!(
            ui.read_with(vcx, |u, _| u.log.remounts((text, true))),
            "the takeover unmounts the log"
        );
        shell.update(vcx, |s, cx| s.select(text, cx));
        frame(vcx);
        let t = now(vcx);
        let age = ui.read_with(vcx, |u, _| u.log.of("s1", t)).unwrap().0;
        assert!(
            age < std::time::Duration::from_secs(1),
            "{age:?}: the rows enter again"
        );
        // A thread opens: its replies and its private result enter, the first reply 8px (its own rise) plus 6px (the log's)
        // down on the first frame, and in place once they are over.
        let here = vcx.update(|window, _| wid(window));
        let ctx = vcx
            .update(|_, cx| current(here, cx))
            .expect("the shell gave the threads area its context");
        vcx.update(|_, cx| open_thread(text, root, &ctx, cx));
        frame(vcx);
        let first = vcx
            .debug_bounds("thread-row-t1")
            .expect("the reply is drawn");
        wait(vcx, 3000);
        let settled = vcx
            .debug_bounds("thread-row-t1")
            .expect("the reply is drawn");
        let lag = f32::from(first.origin.y - settled.origin.y);
        assert!(
            (lag - 14.0).abs() < 1.5,
            "the first reply starts 14px down (rise 8, log 6) and rests in place: {lag}"
        );
        let pane = vcx
            .update(|_, cx| per_window(here, cx).pane.clone())
            .expect("the pane");
        let t = now(vcx);
        assert!(pane.read_with(vcx, |p, _| p.log_of("private-0", t).is_some()));
        // Closing the pane unmounts its log.
        assert!(!pane.read_with(vcx, |p, _| p.log_remounts(root)));
        vcx.update(close_thread);
        frame(vcx);
        assert!(
            pane.read_with(vcx, |p, _| p.log_remounts(root)),
            "closing the pane unmounts its log"
        );
    }

    /// A reply with reactions `👍 x2 (mine)` in the open thread `root` of `channel`, as `read_thread` fills it.
    fn thread_with_reaction(channel: ChannelId, root: MessageId) -> (AppState, TimelineItem) {
        let mut reply = item(TimelineItemState::Ok, "a reply");
        reply.key = "s2".into();
        reply.msg_id = Some(MessageId([8; 16]));
        reply.seq = Some(2);
        reply.reactions = vec![dilla_client::state::messages::Reaction {
            emoji: "\u{1F44D}".into(),
            count: 2,
            mine: true,
            reactors: Vec::new(),
        }];
        let mut s = AppState::default();
        s.threads.open = Some(OpenThread { channel, root });
        s.threads.threads.insert(
            root,
            dilla_client::state::threads::ThreadData {
                channel,
                root: None,
                replies: vec![reply.clone()],
                has_earlier: false,
                count: 1,
            },
        );
        (s, reply)
    }

    /// Task 8: a reply with a reaction has a bar in the pane: its chips are named as the log names them, and the bar's
    /// height is counted in the row's extra height, in the pane's narrower column.
    #[gpui::test]
    fn a_reply_with_reactions_has_a_bar_counted_in_its_row(cx: &mut gpui::TestAppContext) {
        let (_, reply) = thread_with_reaction(ChannelId([3; 16]), MessageId([9; 16]));
        let (ctx, _) = channel_ctx(None);
        let window = cx.add_empty_window();
        let chips = window
            .update(|window, cx| crate::screens::reactions::chips_of(&reply, &ctx, window, cx));
        assert_eq!(chips.len(), 1);
        assert_eq!(chips[0].count, 2);
        assert!(chips[0].mine);
        assert_eq!(
            chips[0].name.to_string(),
            tf(
                "shell.message.reaction",
                &[
                    (
                        "name",
                        crate::screens::reactions::emoji::reaction_name("\u{1F44D}").as_str()
                    ),
                    ("count", "2")
                ]
            )
        );
        let one_line = crate::screens::reactions::extent(&[40.0], 276.0);
        assert!(one_line > 0.0);
        assert_eq!(
            crate::screens::reactions::extent(&[], 276.0),
            0.0,
            "no chips, no bar"
        );
        // Narrower than its chips: they wrap, so the bar is taller, and the row counts it with the 1px gap above.
        let wrapped = crate::screens::reactions::extent(&[100.0, 100.0, 100.0], 150.0);
        assert!(wrapped > one_line);
        assert_eq!(
            dilla_desktop_ui::components::threads::ThreadRow::extra_height(wrapped),
            wrapped + 1.0
        );
    }

    /// Task 8: a key held only by the open thread is found, and a chip the viewer already has turns off.
    #[test]
    fn a_reaction_on_a_reply_is_found_in_the_open_thread() {
        let (channel, root) = (ChannelId([3; 16]), MessageId([9; 16]));
        let (state, _) = thread_with_reaction(channel, root);
        let change = crate::screens::reactions::picker::reaction_change;
        assert_eq!(
            change(&state, channel, "s2", "\u{1F44D}"),
            Some((MessageId([8; 16]), false)),
            "mine: turned off"
        );
        assert_eq!(
            change(&state, channel, "s2", "\u{1F389}"),
            Some((MessageId([8; 16]), true))
        );
        assert_eq!(change(&state, channel, "nope", "\u{1F44D}"), None);
        assert_eq!(
            change(&state, ChannelId([4; 16]), "s2", "\u{1F44D}"),
            None,
            "another channel's key"
        );
    }

    /// Task 8: React is on a stored reply, not on a pending one.
    #[test]
    fn react_is_offered_on_a_stored_reply_only() {
        let stored = item(TimelineItemState::Ok, "hi");
        assert!(view::row_actions(&stored, None, None).contains(&"react"));
        let mut pending = stored.clone();
        pending.state = TimelineItemState::Pending;
        pending.seq = None;
        assert!(!view::row_actions(&pending, None, None).contains(&"react"));
    }
}
